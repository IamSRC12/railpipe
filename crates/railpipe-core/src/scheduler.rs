use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::{mpsc, Notify, Semaphore};

use railpipe_proto::{
    ChunkAckMsg, ChunkRejectMsg, Frame, FrameFlags, MsgType, PipeKind, PipeTelemetry,
    DEFAULT_RING_BUFFER_BYTES, FRAME_HEADER_LEN, WATCHDOG_TIMEOUT_MS,
};

use crate::crypto::SessionCrypto;
use crate::error::{RailPipeError, Result};
use crate::storage::RandomAccessFile;
use crate::transport::Transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkKey {
    pub file_id: u32,
    pub chunk_idx: u32,
    pub is_superblock: bool,
}

/// Chunk payload backing: keeps Lane B files completely lazy (zero upfront RAM load for 5–10+ GB videos).
#[derive(Clone)]
pub enum WorkPayload {
    /// Pre-encoded bytes already in memory (Lane A 4 MiB super-blocks).
    InMemory(Arc<Vec<u8>>),
    /// Positional read on demand from disk or detached Android RawFd.
    LazyFile {
        raf: RandomAccessFile,
        offset: u64,
        len: usize,
    },
}

impl WorkPayload {
    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Self::InMemory(b) => b.len(),
            Self::LazyFile { len, .. } => *len,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Materialize chunk bytes only when a pipe is actually ready to send them.
    pub async fn materialize(&self) -> Result<Vec<u8>> {
        match self {
            Self::InMemory(b) => Ok((**b).clone()),
            Self::LazyFile { raf, offset, len } => {
                let raf = raf.clone();
                let off = *offset;
                let want = *len;
                let data = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
                    let mut buf = vec![0u8; want];
                    if want > 0 {
                        raf.read_exact_at(off, &mut buf)?;
                    }
                    Ok(buf)
                })
                .await
                .map_err(|e| RailPipeError::Io(std::io::Error::other(e.to_string())))??;
                Ok(data)
            }
        }
    }
}

/// Prepared unit of work placed in the Plexo scheduler's single shared queue.
#[derive(Clone)]
pub struct WorkItem {
    pub key: ChunkKey,
    pub msg_type: MsgType,
    pub flags: FrameFlags,
    /// Original uncompressed byte count this chunk represents (for effective throughput accounting).
    pub raw_bytes: u64,
    /// Payload backing (in-memory for Lane A super-blocks; lazy positional handle for Lane B).
    pub payload: WorkPayload,
}

#[derive(Clone)]
struct InFlightAttempt {
    pipe_id: u64,
    sent_at: Instant,
    is_tail_race: bool,
    wire_bytes: usize,
}

struct PipeSlot {
    transport: Arc<dyn Transport>,
    pipe_id: u64,
    pipe_kind: PipeKind,
    label: String,
    window: usize,
    min_window: usize,
    max_window: usize,
    inflight_count: usize,
    chunks_completed: u64,
    bytes_sent: u64,
    active: bool,
}

struct SchedulerState {
    queue: VecDeque<WorkItem>,
    items_by_key: HashMap<ChunkKey, WorkItem>,
    /// Map from ChunkKey -> active in-flight attempts (can hold >1 entry during tail racing).
    inflight: HashMap<ChunkKey, Vec<InFlightAttempt>>,
    confirmed: HashSet<ChunkKey>,
    pipes: HashMap<u64, PipeSlot>,
    total_items: usize,
    wire_bytes_sent: u64,
    effective_bytes_confirmed: u64,
    tail_race_wins: u64,
    duplicates_discarded: u64,
    failover_requeues: u64,
    error: Option<String>,
}

/// Plexo-Style Multi-Path Chunk Scheduler.
/// - Single shared work queue feeding all active `Transport` pipes
/// - Adaptive in-flight chunk window per pipe driven by EWMA throughput/RTT
/// - Tail racing: idle fast pipes speculatively duplicate slow unconfirmed chunks
/// - 3-second watchdog & automatic pipe failover with zero restart
/// - Live mid-transfer hot-plug via `attach_pipe()`
pub struct PlexoScheduler {
    state: Arc<Mutex<SchedulerState>>,
    notify: Arc<Notify>,
    done: Arc<Notify>,
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    crypto: Arc<SessionCrypto>,
    watchdog_timeout: Duration,
    tail_race_enabled: bool,
    /// Bounded sender in-flight byte budget (24 MiB default) so multi-GB files never spike RAM.
    inflight_budget: Arc<Semaphore>,
    next_pipe_seq: AtomicU64,
    /// Optional hook invoked whenever a chunk is confirmed: `(key, raw_bytes, wire_bytes)`.
    #[allow(clippy::type_complexity)]
    on_chunk_confirmed: Option<Arc<dyn Fn(ChunkKey, u64, u64) + Send + Sync>>,
}

pub struct SchedulerStats {
    pub total_items: usize,
    pub confirmed_items: usize,
    pub wire_bytes_sent: u64,
    pub effective_bytes_confirmed: u64,
    pub tail_race_wins: u64,
    pub duplicates_discarded: u64,
    pub failover_requeues: u64,
    pub pipes: Vec<PipeTelemetry>,
}

impl PlexoScheduler {
    #[allow(clippy::type_complexity)]
    pub fn new(
        items: Vec<WorkItem>,
        crypto: Arc<SessionCrypto>,
        watchdog_timeout_ms: Option<u64>,
        tail_race_enabled: bool,
        #[allow(clippy::type_complexity)] on_chunk_confirmed: Option<
            Arc<dyn Fn(ChunkKey, u64, u64) + Send + Sync>,
        >,
    ) -> Arc<Self> {
        let total_items = items.len();
        let mut items_by_key = HashMap::with_capacity(total_items);
        let mut queue = VecDeque::with_capacity(total_items);
        for item in items {
            items_by_key.insert(item.key, item.clone());
            queue.push_back(item);
        }

        Arc::new(Self {
            state: Arc::new(Mutex::new(SchedulerState {
                queue,
                items_by_key,
                inflight: HashMap::new(),
                confirmed: HashSet::with_capacity(total_items),
                pipes: HashMap::new(),
                total_items,
                wire_bytes_sent: 0,
                effective_bytes_confirmed: 0,
                tail_race_wins: 0,
                duplicates_discarded: 0,
                failover_requeues: 0,
                error: None,
            })),
            notify: Arc::new(Notify::new()),
            done: Arc::new(Notify::new()),
            paused: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            crypto,
            watchdog_timeout: Duration::from_millis(
                watchdog_timeout_ms.unwrap_or(WATCHDOG_TIMEOUT_MS),
            ),
            tail_race_enabled,
            inflight_budget: Arc::new(Semaphore::new(DEFAULT_RING_BUFFER_BYTES)),
            next_pipe_seq: AtomicU64::new(100),
            on_chunk_confirmed,
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
        if !paused {
            self.notify.notify_waiters();
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
        self.done.notify_waiters();
    }

    pub fn is_complete(&self) -> bool {
        let st = self.state.lock();
        st.confirmed.len() >= st.total_items
    }

    pub fn stats(&self) -> SchedulerStats {
        let st = self.state.lock();
        let pipes = st
            .pipes
            .values()
            .map(|p| {
                let m = p.transport.pipe_metrics();
                PipeTelemetry {
                    pipe_id: p.pipe_id,
                    pipe_kind: p.pipe_kind,
                    label: p.label.clone(),
                    wire_bps: m.wire_bps,
                    rtt_ms: m.rtt_ms,
                    inflight_chunks: p.inflight_count,
                    window_size: p.window,
                    bytes_sent: p.bytes_sent,
                    chunks_completed: p.chunks_completed,
                    active: p.active && m.connected,
                }
            })
            .collect();
        SchedulerStats {
            total_items: st.total_items,
            confirmed_items: st.confirmed.len(),
            wire_bytes_sent: st.wire_bytes_sent,
            effective_bytes_confirmed: st.effective_bytes_confirmed,
            tail_race_wins: st.tail_race_wins,
            duplicates_discarded: st.duplicates_discarded,
            failover_requeues: st.failover_requeues,
            pipes,
        }
    }

    /// Attach a transport pipe to the live scheduler (initial pipes or mid-transfer hot-plug).
    pub fn attach_pipe(self: &Arc<Self>, transport: Arc<dyn Transport>) -> u64 {
        let pipe_id = transport.pipe_id();
        let pipe_kind = transport.pipe_kind();
        let label = transport.pipe_label().to_string();
        let (min_w, init_w, max_w) = pipe_kind.window_bounds();
        let _ = self.next_pipe_seq.fetch_add(1, Ordering::Relaxed);

        {
            let mut st = self.state.lock();
            st.pipes.insert(
                pipe_id,
                PipeSlot {
                    transport: transport.clone(),
                    pipe_id,
                    pipe_kind,
                    label,
                    window: init_w,
                    min_window: min_w,
                    max_window: max_w,
                    inflight_count: 0,
                    chunks_completed: 0,
                    bytes_sent: 0,
                    active: true,
                },
            );
        }

        let (pipe_dead_tx, mut pipe_dead_rx) = mpsc::channel::<()>(1);
        let sched_w = self.clone();
        let trans_w = transport.clone();
        let dead_tx_w = pipe_dead_tx.clone();

        // Writer loop for this pipe
        tokio::spawn(async move {
            loop {
                if sched_w.cancelled.load(Ordering::SeqCst) || sched_w.is_complete() {
                    break;
                }
                if sched_w.paused.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }

                let next_job = sched_w.acquire_next_job(pipe_id);
                let Some((item, is_tail_race)) = next_job else {
                    if sched_w.is_complete() || !sched_w.is_pipe_active(pipe_id) {
                        break;
                    }
                    let notified = sched_w.notify.notified();
                    tokio::select! {
                        _ = notified => {}
                        _ = tokio::time::sleep(Duration::from_millis(40)) => {}
                        _ = pipe_dead_rx.recv() => break,
                    }
                    continue;
                };

                let mut flags = item.flags;
                if is_tail_race {
                    flags = flags.with(FrameFlags::TAIL_RACE_DUP);
                }

                // Bounded sender memory budget: materialize one chunk at a time from disk/RawFd
                let need_permits = item.payload.len().clamp(1, DEFAULT_RING_BUFFER_BYTES) as u32;
                let _budget_permit = match sched_w
                    .inflight_budget
                    .clone()
                    .acquire_many_owned(need_permits)
                    .await
                {
                    Ok(p) => p,
                    Err(_) => break,
                };
                let raw_chunk = match item.payload.materialize().await {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        sched_w.set_error(format!("chunk read failed: {e}"));
                        break;
                    }
                };

                let mut frame = if sched_w.crypto.is_encrypting() {
                    flags = flags.with(FrameFlags::ENCRYPTED);
                    let mut header = [0u8; FRAME_HEADER_LEN];
                    let temp =
                        Frame::new(item.msg_type, item.key.file_id, item.key.chunk_idx, vec![])
                            .with_flags(flags);
                    temp.encode_header(&mut header);
                    // Put encrypted payload len into header before AAD binding
                    let enc_len = raw_chunk.len()
                        + railpipe_proto::AEAD_NONCE_LEN
                        + railpipe_proto::AEAD_TAG_LEN;
                    header[14..18].copy_from_slice(&(enc_len as u32).to_le_bytes());
                    match sched_w.crypto.encrypt(pipe_id, &header, &raw_chunk) {
                        Ok(ct) => {
                            Frame::new(item.msg_type, item.key.file_id, item.key.chunk_idx, ct)
                                .with_flags(flags)
                        }
                        Err(e) => {
                            sched_w.set_error(e.to_string());
                            break;
                        }
                    }
                } else {
                    Frame::new(
                        item.msg_type,
                        item.key.file_id,
                        item.key.chunk_idx,
                        raw_chunk,
                    )
                    .with_flags(flags)
                };

                let wire_len = frame.wire_len();
                let sent_at = Instant::now();
                if let Err(e) = trans_w.send_frame(&frame).await {
                    tracing::warn!(pipe_id, error = %e, "pipe send failed; failing over chunks");
                    sched_w.mark_pipe_dead_and_requeue(pipe_id);
                    let _ = dead_tx_w.try_send(());
                    break;
                }
                // Update tracked wire bytes after successful send
                {
                    let mut st = sched_w.state.lock();
                    st.wire_bytes_sent += wire_len as u64;
                    if let Some(p) = st.pipes.get_mut(&pipe_id) {
                        p.bytes_sent += wire_len as u64;
                    }
                    if let Some(attempts) = st.inflight.get_mut(&item.key) {
                        if let Some(att) = attempts.iter_mut().rev().find(|a| a.pipe_id == pipe_id)
                        {
                            att.sent_at = sent_at;
                            att.wire_bytes = wire_len;
                        }
                    }
                }
                // Explicitly drop frame payload & budget permit promptly
                frame.payload.clear();
                drop(frame);
                drop(_budget_permit);
            }
        });

        // Reader loop for ACKs / Rejects on this pipe
        let sched_r = self.clone();
        let trans_r = transport;
        tokio::spawn(async move {
            loop {
                if sched_r.cancelled.load(Ordering::SeqCst) || sched_r.is_complete() {
                    break;
                }
                let frame = match trans_r.recv_frame().await {
                    Ok(f) => f,
                    Err(e) => {
                        if !sched_r.is_complete() && !sched_r.cancelled.load(Ordering::SeqCst) {
                            tracing::warn!(pipe_id, error = %e, "pipe recv closed; failing over chunks");
                            sched_r.mark_pipe_dead_and_requeue(pipe_id);
                            let _ = pipe_dead_tx.try_send(());
                        }
                        break;
                    }
                };

                match frame.msg_type {
                    MsgType::ChunkAck => {
                        if let Ok(ack) = serde_json::from_slice::<ChunkAckMsg>(&frame.payload) {
                            let is_sb = frame.flags.contains(FrameFlags::SUPERBLOCK);
                            let key = ChunkKey {
                                file_id: ack.file_id,
                                chunk_idx: ack.chunk_idx,
                                is_superblock: is_sb,
                            };
                            sched_r.handle_chunk_ack(pipe_id, key, &ack);
                        }
                    }
                    MsgType::ChunkReject => {
                        if let Ok(rej) = serde_json::from_slice::<ChunkRejectMsg>(&frame.payload) {
                            let is_sb = frame.flags.contains(FrameFlags::SUPERBLOCK);
                            let key = ChunkKey {
                                file_id: rej.file_id,
                                chunk_idx: rej.chunk_idx,
                                is_superblock: is_sb,
                            };
                            sched_r.handle_chunk_reject(pipe_id, key);
                        }
                    }
                    MsgType::Pause => sched_r.set_paused(true),
                    MsgType::Resume => sched_r.set_paused(false),
                    MsgType::Cancel => {
                        sched_r.cancel();
                        break;
                    }
                    MsgType::Pong => {
                        // Keepalive/RTT ack
                    }
                    _ => {}
                }
            }
        });

        self.notify.notify_waiters();
        pipe_id
    }

    /// Run the 3-second watchdog and wait until every chunk is confirmed, cancelled, or all pipes die.
    pub async fn wait_until_done(self: &Arc<Self>) -> Result<SchedulerStats> {
        if self.is_complete() {
            return Ok(self.stats());
        }

        loop {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(RailPipeError::Cancelled);
            }
            if let Some(err) = self.state.lock().error.clone() {
                return Err(RailPipeError::Protocol(err));
            }
            if self.is_complete() {
                self.notify.notify_waiters();
                return Ok(self.stats());
            }

            // Watchdog check: requeue chunks unconfirmed longer than watchdog_timeout
            if !self.paused.load(Ordering::SeqCst) {
                self.run_watchdog_sweep();
            }

            // Check if all pipes died while work remains
            {
                let st = self.state.lock();
                if !st.pipes.is_empty()
                    && st.pipes.values().all(|p| !p.active)
                    && st.confirmed.len() < st.total_items
                {
                    return Err(RailPipeError::PipeClosed(
                        "all transport pipes disconnected before transfer completed".into(),
                    ));
                }
            }

            let done_notified = self.done.notified();
            tokio::select! {
                _ = done_notified => {}
                _ = tokio::time::sleep(Duration::from_millis(150)) => {}
            }
        }
    }

    fn is_pipe_active(&self, pipe_id: u64) -> bool {
        self.state
            .lock()
            .pipes
            .get(&pipe_id)
            .map(|p| p.active)
            .unwrap_or(false)
    }

    fn set_error(&self, msg: String) {
        self.state.lock().error = Some(msg);
        self.done.notify_waiters();
        self.notify.notify_waiters();
    }

    fn acquire_next_job(&self, pipe_id: u64) -> Option<(WorkItem, bool)> {
        let mut st = self.state.lock();
        let (window, inflight_count, active) = {
            let p = st.pipes.get(&pipe_id)?;
            (p.window, p.inflight_count, p.active)
        };
        if !active || inflight_count >= window {
            return None;
        }

        // Priority 1: pull fresh chunk from the shared work queue
        while let Some(item) = st.queue.pop_front() {
            if st.confirmed.contains(&item.key) {
                continue;
            }
            let wire_est = item.payload.len() + railpipe_proto::FRAME_OVERHEAD;
            st.inflight
                .entry(item.key)
                .or_default()
                .push(InFlightAttempt {
                    pipe_id,
                    sent_at: Instant::now(),
                    is_tail_race: false,
                    wire_bytes: wire_est,
                });
            if let Some(p) = st.pipes.get_mut(&pipe_id) {
                p.inflight_count += 1;
            }
            return Some((item, false));
        }

        // Priority 2: Tail racing — queue is empty, idle fast pipe duplicates oldest slow chunk
        if self.tail_race_enabled && inflight_count < window {
            let mut best_key: Option<ChunkKey> = None;
            let mut oldest_sent = Instant::now();
            for (key, attempts) in &st.inflight {
                if st.confirmed.contains(key) {
                    continue;
                }
                // Only duplicate if not already in-flight on this pipe and at most 2 total copies
                if attempts.len() >= 2 || attempts.iter().any(|a| a.pipe_id == pipe_id) {
                    continue;
                }
                if let Some(first) = attempts.first() {
                    if first.sent_at < oldest_sent {
                        oldest_sent = first.sent_at;
                        best_key = Some(*key);
                    }
                }
            }
            if let Some(key) = best_key {
                // Only trigger tail race if chunk has been in flight >= 10ms so fast completions don't double-send
                if oldest_sent.elapsed() >= Duration::from_millis(10) {
                    if let Some(item) = st.items_by_key.get(&key).cloned() {
                        let wire_est = item.payload.len() + railpipe_proto::FRAME_OVERHEAD;
                        st.inflight.entry(key).or_default().push(InFlightAttempt {
                            pipe_id,
                            sent_at: Instant::now(),
                            is_tail_race: true,
                            wire_bytes: wire_est,
                        });
                        if let Some(p) = st.pipes.get_mut(&pipe_id) {
                            p.inflight_count += 1;
                        }
                        return Some((item, true));
                    }
                }
            }
        }

        None
    }

    fn handle_chunk_ack(&self, pipe_id: u64, key: ChunkKey, ack: &ChunkAckMsg) {
        let mut newly_confirmed_raw: Option<(u64, u64)> = None;
        let mut all_done = false;
        {
            let mut st = self.state.lock();
            if let Some(mut attempts) = st.inflight.remove(&key) {
                let mut won_via_tail_race = false;
                if let Some(pos) = attempts.iter().position(|a| a.pipe_id == pipe_id) {
                    let att = attempts.remove(pos);
                    won_via_tail_race = att.is_tail_race;
                    if let Some(p) = st.pipes.get_mut(&pipe_id) {
                        p.inflight_count = p.inflight_count.saturating_sub(1);
                        p.chunks_completed += 1;
                        // Adaptive window growth (AIMD +1 up to max_window on healthy ACK)
                        if p.window < p.max_window {
                            p.window += 1;
                        }
                    }
                }
                if ack.dup_discarded {
                    st.duplicates_discarded += 1;
                }
                if !st.confirmed.contains(&key) {
                    // Clean up any sibling tail-race attempt counters cleanly when chunk confirms
                    for sib in attempts.drain(..) {
                        if let Some(p) = st.pipes.get_mut(&sib.pipe_id) {
                            p.inflight_count = p.inflight_count.saturating_sub(1);
                        }
                    }
                    st.confirmed.insert(key);
                    if won_via_tail_race {
                        st.tail_race_wins += 1;
                    }
                    if let Some(raw_bytes) = st.items_by_key.get(&key).map(|i| i.raw_bytes) {
                        st.effective_bytes_confirmed += raw_bytes;
                        newly_confirmed_raw = Some((raw_bytes, ack.wire_bytes as u64));
                    }
                    all_done = st.confirmed.len() >= st.total_items;
                } else if !attempts.is_empty() {
                    st.inflight.insert(key, attempts);
                }
            } else if ack.dup_discarded {
                st.duplicates_discarded += 1;
                if let Some(p) = st.pipes.get_mut(&pipe_id) {
                    p.inflight_count = p.inflight_count.saturating_sub(1);
                }
            }
        }

        if let Some((raw, wire)) = newly_confirmed_raw {
            if let Some(cb) = &self.on_chunk_confirmed {
                cb(key, raw, wire);
            }
        }

        if all_done {
            self.done.notify_waiters();
        }
        self.notify.notify_waiters();
    }

    fn handle_chunk_reject(&self, pipe_id: u64, key: ChunkKey) {
        let mut st = self.state.lock();
        if let Some(mut attempts) = st.inflight.remove(&key) {
            if let Some(pos) = attempts.iter().position(|a| a.pipe_id == pipe_id) {
                attempts.remove(pos);
                if let Some(p) = st.pipes.get_mut(&pipe_id) {
                    p.inflight_count = p.inflight_count.saturating_sub(1);
                    if p.window > p.min_window {
                        p.window -= 1;
                    }
                }
            }
            if attempts.is_empty() {
                if !st.confirmed.contains(&key) {
                    if let Some(item) = st.items_by_key.get(&key).cloned() {
                        st.queue.push_front(item);
                        st.failover_requeues += 1;
                    }
                }
            } else {
                st.inflight.insert(key, attempts);
            }
        }
        drop(st);
        self.notify.notify_waiters();
    }

    fn mark_pipe_dead_and_requeue(&self, pipe_id: u64) {
        let mut st = self.state.lock();
        if let Some(p) = st.pipes.get_mut(&pipe_id) {
            if !p.active {
                return;
            }
            p.active = false;
            p.inflight_count = 0;
        }
        let mut to_requeue = Vec::new();
        let keys: Vec<ChunkKey> = st.inflight.keys().copied().collect();
        for key in keys {
            if let Some(attempts) = st.inflight.get_mut(&key) {
                attempts.retain(|a| a.pipe_id != pipe_id);
                if attempts.is_empty() && !st.confirmed.contains(&key) {
                    to_requeue.push(key);
                }
            }
        }
        for key in to_requeue {
            st.inflight.remove(&key);
            if let Some(item) = st.items_by_key.get(&key).cloned() {
                st.queue.push_front(item);
                st.failover_requeues += 1;
            }
        }
        drop(st);
        self.notify.notify_waiters();
        self.done.notify_waiters();
    }

    fn run_watchdog_sweep(&self) {
        let now = Instant::now();
        let mut requeued = false;
        {
            let mut st = self.state.lock();
            let keys: Vec<ChunkKey> = st.inflight.keys().copied().collect();
            for key in keys {
                if st.confirmed.contains(&key) {
                    st.inflight.remove(&key);
                    continue;
                }
                let mut expired_pipes = Vec::new();
                if let Some(mut attempts) = st.inflight.remove(&key) {
                    attempts.retain(|a| {
                        let timed_out = now.duration_since(a.sent_at) >= self.watchdog_timeout;
                        if timed_out {
                            expired_pipes.push(a.pipe_id);
                        }
                        !timed_out
                    });
                    for pid in expired_pipes {
                        if let Some(p) = st.pipes.get_mut(&pid) {
                            p.inflight_count = p.inflight_count.saturating_sub(1);
                            if p.window > p.min_window {
                                p.window -= 1;
                            }
                        }
                    }
                    if attempts.is_empty() {
                        if let Some(item) = st.items_by_key.get(&key).cloned() {
                            st.queue.push_front(item);
                            st.failover_requeues += 1;
                            requeued = true;
                        }
                    } else {
                        st.inflight.insert(key, attempts);
                    }
                }
            }
        }
        if requeued {
            self.notify.notify_waiters();
        }
    }
}

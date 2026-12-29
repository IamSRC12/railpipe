use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use parking_lot::Mutex;

use railpipe_proto::{
    AttachPipeAck, AttachPipeMsg, ChunkAckMsg, ChunkRejectMsg, FileEntry, FileProgress,
    FileResumeState, Frame, FrameFlags, HandshakeAck, HandshakeHello, LaneKind, ManifestAck,
    MsgType, PipeKind, SecurityMode, SpeedTestResultMsg, SpeedTestStartMsg, TelemetrySnapshot,
    TransferManifest, TransferState, CHUNK_SIZE_LARGE, DEFAULT_RING_BUFFER_BYTES, FRAME_HEADER_LEN,
    PROTOCOL_VERSION, TELEMETRY_INTERVAL_MS,
};

use crate::compression::{codec_to_flag, compress_batch, decompress, select_codec};
use crate::crypto::{random_bytes, EphemeralKeyPair, SessionCrypto};
use crate::entropy::{classify_lane, sample_file_entropy};
use crate::error::{RailPipeError, Result};
use crate::scheduler::{ChunkKey, PlexoScheduler, WorkItem, WorkPayload};
use crate::storage::meta::MetaSidecar;
use crate::storage::ring_buffer::bounded_ring_buffer;
use crate::storage::{hash_file_blake3, RandomAccessFile};
use crate::superblock::{
    pack_superblocks, prepare_lane_a_payload, sanitize_rel_path, unpack_superblock, PackInput,
};
use crate::transport::Transport;

/// Description of an input file to send (supports OS file path or detached Android RawFd).
#[derive(Debug, Clone)]
pub struct InputFileSpec {
    pub rel_path: String,
    pub path: Option<PathBuf>,
    pub raw_fd: Option<i32>,
    pub size: u64,
    pub modified_ms: i64,
}

impl InputFileSpec {
    pub fn from_path(path: impl Into<PathBuf>, rel_path: impl Into<String>) -> Result<Self> {
        let p = path.into();
        let meta = fs::metadata(&p)?;
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Ok(Self {
            rel_path: rel_path.into().replace('\\', "/"),
            path: Some(p),
            raw_fd: None,
            size: meta.len(),
            modified_ms,
        })
    }
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub device_name: String,
    pub security_mode: SecurityMode,
    pub qr_secret: Option<[u8; 32]>,
    pub ring_buffer_bytes: usize,
    pub watchdog_timeout_ms: u64,
    pub tail_race_enabled: bool,
    /// Optional explicit link throughput estimate (bytes/sec) from a recent Speed Test.
    /// When `None`, automatically derived from the actual active pipe kinds (e.g. `Wifi24` -> 12 MB/s -> Zstd;
    /// `Wifi5`/`UsbAdb`/`Usb3` -> >= 28 MB/s -> LZ4).
    pub estimated_link_bps: Option<f64>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            device_name: "RailPipe Node".into(),
            security_mode: SecurityMode::SharedLanEncrypted,
            qr_secret: None,
            ring_buffer_bytes: DEFAULT_RING_BUFFER_BYTES,
            watchdog_timeout_ms: railpipe_proto::WATCHDOG_TIMEOUT_MS,
            tail_race_enabled: true,
            estimated_link_bps: None,
        }
    }
}

/// Derive a realistic aggregate link speed estimate (bytes/sec) from actual active pipe kinds.
/// Used to choose Zstd level 1–3 on slower 2.4 GHz links vs LZ4 on faster Wi-Fi 5 / USB links.
pub fn estimate_link_bps_for_pipes(primary: &dyn Transport, extras: &[Arc<dyn Transport>]) -> f64 {
    let single = |kind: PipeKind| -> f64 {
        match kind {
            PipeKind::Wifi24 => 12.0 * 1024.0 * 1024.0,
            PipeKind::Wifi5 => 45.0 * 1024.0 * 1024.0,
            PipeKind::UsbAdb => 32.0 * 1024.0 * 1024.0,
            PipeKind::Usb3 => 180.0 * 1024.0 * 1024.0,
            PipeKind::Ethernet => 110.0 * 1024.0 * 1024.0,
            PipeKind::LoopbackSim => 25.0 * 1024.0 * 1024.0,
        }
    };
    let mut total = single(primary.pipe_kind());
    for p in extras {
        total += single(p.pipe_kind());
    }
    total
}

/// Summary outcome returned when a session finishes.
#[derive(Debug, Clone)]
pub struct SessionOutcome {
    pub session_id: [u8; 16],
    pub total_files: usize,
    pub total_bytes: u64,
    pub wire_bytes_sent: u64,
    pub effective_bytes_transferred: u64,
    pub bytes_saved_compression: u64,
    pub bytes_saved_delta: u64,
    pub bytes_saved_dedup: u64,
    pub dedup_skipped_files: usize,
    pub elapsed_ms: u64,
    pub combined_wire_bps: f64,
    pub effective_bps: f64,
    pub tail_race_wins: u64,
    pub duplicates_discarded: u64,
    pub failover_requeues: u64,
}

/// Handle allowing UI/caller to pause, resume, cancel, hot-plug a pipe, or inspect telemetry.
#[derive(Clone)]
pub struct SessionController {
    scheduler: Arc<Mutex<Option<Arc<PlexoScheduler>>>>,
    crypto: Arc<Mutex<Option<Arc<SessionCrypto>>>>,
    session_id: Arc<Mutex<Option<[u8; 16]>>>,
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    telemetry: Arc<Mutex<TelemetrySnapshot>>,
}

impl Default for SessionController {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionController {
    pub fn new() -> Self {
        Self {
            scheduler: Arc::new(Mutex::new(None)),
            crypto: Arc::new(Mutex::new(None)),
            session_id: Arc::new(Mutex::new(None)),
            paused: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            telemetry: Arc::new(Mutex::new(TelemetrySnapshot {
                session_id_hex: String::new(),
                state: TransferState::Idle,
                total_bytes: 0,
                effective_bytes_transferred: 0,
                wire_bytes_sent: 0,
                bytes_saved_compression: 0,
                bytes_saved_delta: 0,
                bytes_saved_dedup: 0,
                combined_wire_bps: 0.0,
                effective_bps: 0.0,
                elapsed_ms: 0,
                eta_ms: None,
                tail_race_wins: 0,
                duplicates_discarded: 0,
                failover_requeues: 0,
                pipes: Vec::new(),
                files: Vec::new(),
                error_message: None,
            })),
        }
    }

    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
        if let Some(s) = self.scheduler.lock().as_ref() {
            s.set_paused(true);
        }
        self.telemetry.lock().state = TransferState::Paused;
    }

    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
        if let Some(s) = self.scheduler.lock().as_ref() {
            s.set_paused(false);
        }
        self.telemetry.lock().state = TransferState::Transferring;
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(s) = self.scheduler.lock().as_ref() {
            s.cancel();
        }
        self.telemetry.lock().state = TransferState::Cancelled;
    }

    pub fn snapshot(&self) -> TelemetrySnapshot {
        self.telemetry.lock().clone()
    }

    /// Hot-plug an additional pipe into an active sending session using `ATTACH_PIPE` + HMAC proof.
    pub async fn attach_sender_pipe(&self, transport: Arc<dyn Transport>) -> Result<u64> {
        let crypto = self
            .crypto
            .lock()
            .clone()
            .ok_or_else(|| RailPipeError::Protocol("no active session crypto".into()))?;
        let session_id = self
            .session_id
            .lock()
            .ok_or_else(|| RailPipeError::Protocol("no active session_id".into()))?;
        let sched = self
            .scheduler
            .lock()
            .clone()
            .ok_or_else(|| RailPipeError::Protocol("no active scheduler".into()))?;

        let msg = AttachPipeMsg {
            session_id,
            pipe_kind: transport.pipe_kind(),
            pipe_label: transport.pipe_label().to_string(),
            hmac_proof: crypto.attach_proof(&session_id, transport.pipe_kind()),
        };
        let frame = Frame::new(MsgType::AttachPipe, 0, 0, serde_json::to_vec(&msg)?);
        transport.send_frame(&frame).await?;
        let ack_frame = transport.recv_frame().await?;
        if ack_frame.msg_type != MsgType::AttachPipeAck {
            return Err(RailPipeError::Protocol("expected AttachPipeAck".into()));
        }
        let ack: AttachPipeAck = serde_json::from_slice(&ack_frame.payload)?;
        if !ack.accepted {
            return Err(RailPipeError::AuthFailed(
                ack.reason.unwrap_or_else(|| "attach rejected".into()),
            ));
        }
        Ok(sched.attach_pipe(transport))
    }
}

/// High-level RailPipe Sender.
pub struct RailPipeSender;

impl RailPipeSender {
    /// Perform client handshake on the primary pipe, classify files into Lane A / Lane B,
    /// run zero-byte dedup + FastCDC delta pre-pass + 4 MiB super-block packing + parallel compression,
    /// and execute the Plexo multi-path transfer across all provided (and hot-plugged) pipes.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_files(
        primary_pipe: Arc<dyn Transport>,
        extra_pipes: Vec<Arc<dyn Transport>>,
        files: Vec<InputFileSpec>,
        config: SessionConfig,
        controller: SessionController,
        on_telemetry: Option<Arc<dyn Fn(TelemetrySnapshot) + Send + Sync>>,
    ) -> Result<SessionOutcome> {
        let start = Instant::now();
        controller.telemetry.lock().state = TransferState::Connecting;

        // Immediately wrap any detached Android RawFds into RAII handles so an early
        // handshake or network failure never leaks OS file descriptors.
        let mut fd_handles: HashMap<u32, RandomAccessFile> = HashMap::new();
        for (idx, spec) in files.iter().enumerate() {
            if spec.path.is_none() {
                if let Some(fd) = spec.raw_fd {
                    let file_id = (idx + 1) as u32;
                    let raf = unsafe { RandomAccessFile::from_detached_raw_fd(fd, None)? };
                    fd_handles.insert(file_id, raf);
                }
            }
        }

        // 1. Handshake (X25519 + security negotiation)
        let client_kp = EphemeralKeyPair::generate();
        let client_nonce = random_bytes::<16>();
        let hello = HandshakeHello {
            protocol_version: PROTOCOL_VERSION,
            device_name: config.device_name.clone(),
            requested_security: config.security_mode,
            pipe_kind: primary_pipe.pipe_kind(),
            x25519_pubkey: client_kp.public_bytes(),
            nonce: client_nonce,
            session_id: None,
        };
        primary_pipe
            .send_frame(&Frame::new(
                MsgType::Hello,
                0,
                0,
                serde_json::to_vec(&hello)?,
            ))
            .await?;
        let ack_frame = primary_pipe.recv_frame().await?;
        if ack_frame.msg_type != MsgType::HelloAck {
            return Err(RailPipeError::Protocol("expected HelloAck".into()));
        }
        let ack: HandshakeAck = serde_json::from_slice(&ack_frame.payload)?;
        let shared = client_kp.diffie_hellman(ack.x25519_pubkey);
        let crypto = Arc::new(SessionCrypto::derive(
            ack.negotiated_security,
            shared,
            client_nonce,
            ack.nonce,
            config.qr_secret,
            false,
        ));
        let session_id = ack.session_id;
        *controller.crypto.lock() = Some(crypto.clone());
        *controller.session_id.lock() = Some(session_id);
        controller.telemetry.lock().session_id_hex = hex::encode(session_id);

        // 2. Scan files, compute 3-point entropy & BLAKE3 hashes, classify Lane A vs Lane B
        let mut entries = Vec::with_capacity(files.len());
        let mut file_sources: HashMap<u32, InputFileSpec> = HashMap::with_capacity(files.len());
        let mut total_bytes = 0u64;

        for (idx, spec) in files.into_iter().enumerate() {
            let file_id = (idx + 1) as u32;
            let (size, hash, entropy_bits) = if let Some(ref p) = spec.path {
                let sz = spec.size;
                if sz < railpipe_proto::LANE_A_MAX_FILE_BYTES {
                    let bytes = fs::read(p)?;
                    let h = *blake3::hash(&bytes).as_bytes();
                    let ent = crate::entropy::shannon_entropy(&bytes);
                    (bytes.len() as u64, h, ent)
                } else {
                    let (sz, h) = hash_file_blake3(p)?;
                    let ent = sample_file_entropy(p, sz)?;
                    (sz, h, ent)
                }
            } else if spec.raw_fd.is_some() {
                let raf = fd_handles.get(&file_id).ok_or_else(|| {
                    RailPipeError::Protocol("missing adopted raw_fd handle".into())
                })?;
                let sz = raf.len()?;
                let h = raf.compute_blake3(sz)?;
                let ent = if sz >= railpipe_proto::LANE_A_MAX_FILE_BYTES {
                    let s = railpipe_proto::ENTROPY_SAMPLE_BYTES;
                    let mut sample = Vec::with_capacity(s * 3);
                    let mut tmp = vec![0u8; s];
                    let offsets = [
                        0u64,
                        (sz / 2).saturating_sub((s / 2) as u64),
                        sz.saturating_sub(s as u64),
                    ];
                    for off in offsets {
                        let want = (sz - off).min(s as u64) as usize;
                        if want > 0 {
                            raf.read_exact_at(off, &mut tmp[..want])?;
                            sample.extend_from_slice(&tmp[..want]);
                        }
                    }
                    crate::entropy::shannon_entropy(&sample)
                } else {
                    0.0
                };
                (sz, h, ent)
            } else {
                return Err(RailPipeError::Protocol(
                    "InputFileSpec missing path and raw_fd".into(),
                ));
            };
            let lane = classify_lane(size, entropy_bits);
            let chunk_size = CHUNK_SIZE_LARGE as u32;
            let chunk_count = if lane == LaneKind::LaneB {
                size.div_ceil(chunk_size as u64).max(1) as u32
            } else {
                1
            };
            let lower = spec.rel_path.to_lowercase();
            let is_apk_bundle =
                lower.ends_with(".apk") || lower.ends_with(".apks") || lower.ends_with(".xapk");
            total_bytes += size;

            entries.push(FileEntry {
                file_id,
                rel_path: spec.rel_path.clone(),
                size,
                modified_ms: spec.modified_ms,
                blake3_hash: hash,
                lane,
                chunk_size,
                chunk_count,
                entropy_bits_per_byte: entropy_bits as f32,
                is_apk_bundle,
                superblock_id: None,
            });
            file_sources.insert(file_id, spec);
        }

        // 3. Send manifest and receive dedup / resume / delta directives
        let manifest = TransferManifest {
            session_id,
            files: entries.clone(),
            superblocks: Vec::new(),
            total_bytes,
            total_chunks: entries
                .iter()
                .filter(|e| e.lane == LaneKind::LaneB)
                .map(|e| e.chunk_count)
                .sum(),
            security_mode: ack.negotiated_security,
        };
        primary_pipe
            .send_frame(&Frame::new(
                MsgType::SessionManifest,
                0,
                0,
                serde_json::to_vec(&manifest)?,
            ))
            .await?;
        let mack_frame = primary_pipe.recv_frame().await?;
        if mack_frame.msg_type != MsgType::ManifestAck {
            return Err(RailPipeError::Protocol("expected ManifestAck".into()));
        }
        let mack: ManifestAck = serde_json::from_slice(&mack_frame.payload)?;

        let dedup_set: HashSet<u32> = mack.skipped_dedup_file_ids.iter().copied().collect();
        let mut bytes_saved_dedup = 0u64;
        for e in &entries {
            if dedup_set.contains(&e.file_id) {
                bytes_saved_dedup += e.size;
            }
        }

        let resume_map: HashMap<u32, HashSet<u32>> = mack
            .resume_states
            .into_iter()
            .map(|r| (r.file_id, r.completed_chunks.into_iter().collect()))
            .collect();

        // 4. Build WorkItems for Lane A (4 MiB super-blocks + parallel compression) and Lane B (lazy 1 MiB handles).
        // NOTE: FastCDC over-the-wire DeltaRequest/DeltaResponse is scheduled for v0.2; v0.1.0 sends compressed
        // Lane A super-blocks and skips exact BLAKE3 matches with zero wire bytes.
        let mut work_items: Vec<WorkItem> = Vec::new();
        let mut bytes_saved_compression = 0u64;
        let bytes_saved_delta = 0u64;
        let mut lane_a_inputs: Vec<PackInput> = Vec::new();

        for entry in &entries {
            if dedup_set.contains(&entry.file_id) {
                continue;
            }
            let src = &file_sources[&entry.file_id];
            match entry.lane {
                LaneKind::LaneA => {
                    let raw = if let Some(ref p) = src.path {
                        fs::read(p)?
                    } else if let Some(raf) = fd_handles.get(&entry.file_id) {
                        let mut buf = vec![0u8; entry.size as usize];
                        if !buf.is_empty() {
                            raf.read_exact_at(0, &mut buf)?;
                        }
                        buf
                    } else {
                        Vec::new()
                    };
                    lane_a_inputs.push(PackInput {
                        file_id: entry.file_id,
                        rel_path: entry.rel_path.clone(),
                        original_size: entry.size,
                        modified_ms: entry.modified_ms,
                        blake3_hash: entry.blake3_hash,
                        payload: raw,
                        is_delta_patch: false,
                    });
                }
                LaneKind::LaneB => {
                    let completed = resume_map.get(&entry.file_id);
                    let raf = if let Some(ref path) = src.path {
                        RandomAccessFile::open_readonly(path)?
                    } else if let Some(existing) = fd_handles.get(&entry.file_id) {
                        existing.clone()
                    } else {
                        return Err(RailPipeError::Protocol("Lane B missing file source".into()));
                    };
                    for chunk_idx in 0..entry.chunk_count {
                        if let Some(done_set) = completed {
                            if done_set.contains(&chunk_idx) {
                                continue;
                            }
                        }
                        let offset = chunk_idx as u64 * entry.chunk_size as u64;
                        let len = (entry.size - offset).min(entry.chunk_size as u64) as usize;
                        let mut flags = FrameFlags::NONE;
                        if chunk_idx + 1 == entry.chunk_count {
                            flags = flags.with(FrameFlags::LAST_CHUNK);
                        }
                        work_items.push(WorkItem {
                            key: ChunkKey {
                                file_id: entry.file_id,
                                chunk_idx,
                                is_superblock: false,
                            },
                            msg_type: MsgType::ChunkData,
                            flags,
                            raw_bytes: len as u64,
                            payload: WorkPayload::LazyFile {
                                raf: raf.clone(),
                                offset,
                                len,
                            },
                        });
                    }
                }
            }
        }

        // 5. Attach extra pipes via ATTACH_PIPE + HMAC proof BEFORE selecting Lane A codec
        // so compression adapts to the real bonded pipe set (e.g. Wifi24 alone -> Zstd; Wifi5/USB -> LZ4).
        let mut verified_extra = Vec::new();
        for pipe in extra_pipes {
            let msg = AttachPipeMsg {
                session_id,
                pipe_kind: pipe.pipe_kind(),
                pipe_label: pipe.pipe_label().to_string(),
                hmac_proof: crypto.attach_proof(&session_id, pipe.pipe_kind()),
            };
            pipe.send_frame(&Frame::new(
                MsgType::AttachPipe,
                0,
                0,
                serde_json::to_vec(&msg)?,
            ))
            .await?;
            let resp = pipe.recv_frame().await?;
            if resp.msg_type == MsgType::AttachPipeAck {
                let a: AttachPipeAck = serde_json::from_slice(&resp.payload)?;
                if a.accepted {
                    verified_extra.push(pipe);
                }
            }
        }

        // Pack & compress Lane A super-blocks in parallel across up to 4 CPU threads
        if !lane_a_inputs.is_empty() {
            let packed = pack_superblocks(lane_a_inputs, 0)?;
            let raw_blocks: Vec<Vec<u8>> =
                packed.superblocks.iter().map(|(_, b)| b.clone()).collect();
            let sb_ids: Vec<u32> = packed.superblocks.iter().map(|(id, _)| *id).collect();
            let effective_link_bps = config.estimated_link_bps.unwrap_or_else(|| {
                estimate_link_bps_for_pipes(primary_pipe.as_ref(), &verified_extra)
            });
            let codec = select_codec(effective_link_bps);
            let compressed = compress_batch(&raw_blocks, codec)?;

            for ((sb_id, raw_block), (cmp_bytes, used_codec)) in
                sb_ids.into_iter().zip(raw_blocks).zip(compressed)
            {
                let saved = raw_block.len().saturating_sub(cmp_bytes.len()) as u64;
                bytes_saved_compression += saved;
                let flags = FrameFlags::SUPERBLOCK.with(codec_to_flag(used_codec));
                work_items.push(WorkItem {
                    key: ChunkKey {
                        file_id: 0,
                        chunk_idx: sb_id,
                        is_superblock: true,
                    },
                    msg_type: MsgType::SuperBlockData,
                    flags,
                    raw_bytes: raw_block.len() as u64,
                    payload: WorkPayload::InMemory(Arc::new(cmp_bytes)),
                });
            }
        }

        // Initialize telemetry snapshot
        let file_progress: Vec<FileProgress> = entries
            .iter()
            .map(|e| {
                let skipped = dedup_set.contains(&e.file_id);
                FileProgress {
                    file_id: e.file_id,
                    rel_path: e.rel_path.clone(),
                    total_bytes: e.size,
                    transferred_bytes: if skipped { e.size } else { 0 },
                    lane: e.lane,
                    completed: skipped,
                    dedup_skipped: skipped,
                    verified: skipped,
                }
            })
            .collect();
        {
            let mut t = controller.telemetry.lock();
            t.state = TransferState::Transferring;
            t.total_bytes = total_bytes;
            t.bytes_saved_compression = bytes_saved_compression;
            t.bytes_saved_delta = bytes_saved_delta;
            t.bytes_saved_dedup = bytes_saved_dedup;
            t.files = file_progress;
        }

        let file_done_bytes = Arc::new(Mutex::new(HashMap::<u32, u64>::new()));
        let fdb = file_done_bytes.clone();
        let sched = PlexoScheduler::new(
            work_items,
            crypto.clone(),
            Some(config.watchdog_timeout_ms),
            config.tail_race_enabled,
            Some(Arc::new(move |key, raw_bytes, _| {
                if !key.is_superblock {
                    *fdb.lock().entry(key.file_id).or_default() += raw_bytes;
                }
            })),
        );
        *controller.scheduler.lock() = Some(sched.clone());

        sched.attach_pipe(primary_pipe.clone());
        for pipe in verified_extra {
            sched.attach_pipe(pipe);
        }

        // 10 Hz throttled telemetry reporter
        let stop_tel = Arc::new(AtomicBool::new(false));
        let stop_tel_c = stop_tel.clone();
        let ctrl_tel = controller.clone();
        let sched_tel = sched.clone();
        let tel_cb = on_telemetry.clone();
        let tel_handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(TELEMETRY_INTERVAL_MS));
            while !stop_tel_c.load(Ordering::Relaxed) {
                ticker.tick().await;
                let s = sched_tel.stats();
                let elapsed_ms = start.elapsed().as_millis() as u64;
                let secs = (elapsed_ms as f64 / 1000.0).max(0.05);
                let combined_wire_bps = s.wire_bytes_sent as f64 / secs;
                let effective_bps = (s.effective_bytes_confirmed + bytes_saved_dedup) as f64 / secs;
                let remaining =
                    total_bytes.saturating_sub(s.effective_bytes_confirmed + bytes_saved_dedup);
                let eta_ms = if effective_bps > 1.0 {
                    Some(((remaining as f64 / effective_bps) * 1000.0) as u64)
                } else {
                    None
                };

                let snap = {
                    let mut t = ctrl_tel.telemetry.lock();
                    t.effective_bytes_transferred = s.effective_bytes_confirmed + bytes_saved_dedup;
                    t.wire_bytes_sent = s.wire_bytes_sent;
                    t.combined_wire_bps = combined_wire_bps;
                    t.effective_bps = effective_bps;
                    t.elapsed_ms = elapsed_ms;
                    t.eta_ms = eta_ms;
                    t.tail_race_wins = s.tail_race_wins;
                    t.duplicates_discarded = s.duplicates_discarded;
                    t.failover_requeues = s.failover_requeues;
                    t.pipes = s.pipes;
                    let map = file_done_bytes.lock();
                    for fp in &mut t.files {
                        if let Some(&done) = map.get(&fp.file_id) {
                            fp.transferred_bytes = done.min(fp.total_bytes);
                            fp.completed = fp.transferred_bytes >= fp.total_bytes;
                        }
                    }
                    t.clone()
                };
                if let Some(cb) = &tel_cb {
                    cb(snap);
                }
            }
        });

        let final_stats = sched.wait_until_done().await?;
        stop_tel.store(true, Ordering::Relaxed);
        let _ = tel_handle.await;

        // Send SessionDone on primary pipe and release scheduler/pipe handles promptly
        let _ = primary_pipe
            .send_frame(&Frame::new(MsgType::SessionDone, 0, 0, Vec::new()))
            .await;
        *controller.scheduler.lock() = None;

        let elapsed_ms = start.elapsed().as_millis().max(1) as u64;
        let secs = elapsed_ms as f64 / 1000.0;
        let total_effective = final_stats.effective_bytes_confirmed + bytes_saved_dedup;
        let outcome = SessionOutcome {
            session_id,
            total_files: entries.len(),
            total_bytes,
            wire_bytes_sent: final_stats.wire_bytes_sent,
            effective_bytes_transferred: total_effective,
            bytes_saved_compression,
            bytes_saved_delta,
            bytes_saved_dedup,
            dedup_skipped_files: dedup_set.len(),
            elapsed_ms,
            combined_wire_bps: final_stats.wire_bytes_sent as f64 / secs,
            effective_bps: total_effective as f64 / secs,
            tail_race_wins: final_stats.tail_race_wins,
            duplicates_discarded: final_stats.duplicates_discarded,
            failover_requeues: final_stats.failover_requeues,
        };

        {
            let mut t = controller.telemetry.lock();
            t.state = TransferState::Completed;
            t.effective_bytes_transferred = total_bytes;
            t.wire_bytes_sent = final_stats.wire_bytes_sent;
            t.combined_wire_bps = outcome.combined_wire_bps;
            t.effective_bps = outcome.effective_bps;
            t.elapsed_ms = elapsed_ms;
            t.eta_ms = Some(0);
            t.tail_race_wins = outcome.tail_race_wins;
            t.duplicates_discarded = outcome.duplicates_discarded;
            t.failover_requeues = outcome.failover_requeues;
            for fp in &mut t.files {
                fp.transferred_bytes = fp.total_bytes;
                fp.completed = true;
                fp.verified = true;
            }
            if let Some(cb) = &on_telemetry {
                cb(t.clone());
            }
        }

        Ok(outcome)
    }

    /// Helper exposing delta preparation for small-file storm / benchmark callers.
    pub fn prepare_delta_for_file(new_bytes: &[u8], basis: Option<&[u8]>) -> (Vec<u8>, bool, u64) {
        prepare_lane_a_payload(new_bytes, basis)
    }
    /// Run a zero-disk RAM-to-socket speed probe over a single connected pipe.
    pub async fn run_pipe_speed_test(
        pipe: Arc<dyn Transport>,
        duration_ms: u64,
    ) -> Result<SpeedTestResultMsg> {
        let clamped_ms = duration_ms.clamp(500, 10_000);
        let chunk_size: u32 = 512 * 1024; // 512 KiB bursts for low syscall/framing overhead
        let start_msg = SpeedTestStartMsg {
            duration_ms: clamped_ms,
            chunk_size,
            pipe_kind: pipe.pipe_kind(),
        };
        pipe.send_frame(&Frame::new(
            MsgType::SpeedTestStart,
            0,
            0,
            serde_json::to_vec(&start_msg)?,
        ))
        .await?;

        // Reuse a single pre-allocated Frame to avoid per-chunk heap cloning
        let chunk_frame = Frame::new(
            MsgType::SpeedTestChunk,
            0,
            0,
            vec![0x5Au8; chunk_size as usize],
        );
        let deadline = Instant::now() + Duration::from_millis(clamped_ms);
        let mut seq = 0u32;
        while Instant::now() < deadline {
            pipe.send_frame(&chunk_frame).await?;
            seq = seq.wrapping_add(1);
        }
        // Signal end of burst
        pipe.send_frame(&Frame::new(MsgType::SpeedTestResult, 0, seq, Vec::new()))
            .await?;

        let reply = tokio::time::timeout(Duration::from_secs(5), pipe.recv_frame())
            .await
            .map_err(|_| RailPipeError::Protocol("speed test reply timed out".into()))??;
        if reply.msg_type != MsgType::SpeedTestResult {
            return Err(RailPipeError::Protocol(
                "expected SpeedTestResult reply".into(),
            ));
        }
        let result: SpeedTestResultMsg = serde_json::from_slice(&reply.payload)?;
        Ok(result)
    }
}

/// Shared state on the receiver side so multiple simultaneous pipes commit safely out-of-order.
struct ReceiverFileSlot {
    entry: FileEntry,
    final_path: PathBuf,
    part_path: PathBuf,
    raf: RandomAccessFile,
    meta: Mutex<MetaSidecar>,
}

struct DiskWriteTask {
    file_id: u32,
    chunk_idx: u32,
    is_superblock: bool,
    payload: Vec<u8>,
    flags: FrameFlags,
    wire_bytes: usize,
    reply_pipe: Arc<dyn Transport>,
}

pub struct ReceiverSessionState {
    pub session_id: [u8; 16],
    pub crypto: Arc<SessionCrypto>,
    pub dest_dir: PathBuf,
    files: Mutex<HashMap<u32, Arc<ReceiverFileSlot>>>,
    superblocks_done: Mutex<HashSet<u32>>,
    done: Arc<Notify>,
    finished: AtomicBool,
    flushed_on_timeout: AtomicBool,
}

use tokio::sync::Notify;

impl ReceiverSessionState {
    /// Flush every `.part.meta` sidecar atomically (called on pause, disconnect, or Android 15 `Service.onTimeout()`).
    pub fn flush_all_meta(&self) {
        let slots: Vec<Arc<ReceiverFileSlot>> = self.files.lock().values().cloned().collect();
        for slot in slots {
            let _ = slot.meta.lock().flush_now();
            let _ = slot.raf.sync_all();
        }
        self.flushed_on_timeout.store(true, Ordering::SeqCst);
    }

    /// Verify and rename completed `.part` files into their final destination paths.
    /// Drains and drops file handles before `fs::rename` so Windows never hits ERROR_SHARING_VIOLATION.
    pub fn finalize_completed_files(&self) -> Result<()> {
        let slots: Vec<Arc<ReceiverFileSlot>> = {
            let mut map = self.files.lock();
            map.drain().map(|(_, slot)| slot).collect()
        };
        let mut pending_renames: Vec<(PathBuf, PathBuf)> = Vec::new();
        for slot in slots {
            let all_done = slot.meta.lock().meta.all_complete();
            if all_done {
                slot.raf.sync_all()?;
                let actual = slot.raf.compute_blake3(slot.entry.size)?;
                if actual != slot.entry.blake3_hash {
                    return Err(RailPipeError::IntegrityFailed {
                        path: slot.entry.rel_path.clone(),
                        expected: hex::encode(slot.entry.blake3_hash),
                        actual: hex::encode(actual),
                    });
                }
                slot.meta.lock().remove_file();
                if slot.part_path != slot.final_path {
                    pending_renames.push((slot.part_path.clone(), slot.final_path.clone()));
                }
            }
            // `slot` drops at end of loop iteration, releasing the OS file handle cleanly.
        }
        for (part_path, final_path) in pending_renames {
            if let Some(parent) = final_path.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_path.exists() {
                let _ = fs::remove_file(&final_path);
            }
            fs::rename(&part_path, &final_path)?;
        }
        Ok(())
    }
}

/// High-level RailPipe Receiver (always hosted on Android, or loopback test server).
pub struct RailPipeReceiver;

impl RailPipeReceiver {
    /// Handle an incoming primary connection handshake + manifest + multi-pipe chunk reception.
    /// Returns the shared `Arc<ReceiverSessionState>` so additional listener accepts can attach via `serve_attached_pipe()`.
    /// Serve an incoming zero-disk RAM speed-test probe (works concurrently across multiple pipes).
    pub async fn serve_speed_test(
        pipe: Arc<dyn Transport>,
        start_frame: Frame,
    ) -> Result<SpeedTestResultMsg> {
        let start_msg: SpeedTestStartMsg = serde_json::from_slice(&start_frame.payload)?;
        let started = Instant::now();
        let mut bytes_received = 0u64;
        loop {
            let frame = match tokio::time::timeout(Duration::from_secs(6), pipe.recv_frame()).await
            {
                Ok(Ok(f)) => f,
                _ => break,
            };
            match frame.msg_type {
                MsgType::SpeedTestChunk => {
                    bytes_received += frame.wire_len() as u64;
                }
                MsgType::SpeedTestResult => break,
                _ => break,
            }
        }
        let elapsed_ms = started.elapsed().as_millis().max(1) as u64;
        let wire_bps = (bytes_received as f64) / (elapsed_ms as f64 / 1000.0);
        let result = SpeedTestResultMsg {
            bytes_received,
            elapsed_ms,
            wire_bps,
            pipe_kind: start_msg.pipe_kind,
        };
        let _ = pipe
            .send_frame(&Frame::new(
                MsgType::SpeedTestResult,
                0,
                0,
                serde_json::to_vec(&result)?,
            ))
            .await;
        Ok(result)
    }

    pub async fn accept_primary(
        primary_pipe: Arc<dyn Transport>,
        dest_dir: PathBuf,
        config: SessionConfig,
    ) -> Result<(
        Arc<ReceiverSessionState>,
        tokio::task::JoinHandle<Result<()>>,
    )> {
        let hello_frame = primary_pipe.recv_frame().await?;
        Self::accept_primary_with_first_frame(primary_pipe, hello_frame, dest_dir, config).await
    }

    pub async fn accept_primary_with_first_frame(
        primary_pipe: Arc<dyn Transport>,
        hello_frame: Frame,
        dest_dir: PathBuf,
        config: SessionConfig,
    ) -> Result<(
        Arc<ReceiverSessionState>,
        tokio::task::JoinHandle<Result<()>>,
    )> {
        fs::create_dir_all(&dest_dir)?;

        // 1. Handshake
        if hello_frame.msg_type != MsgType::Hello {
            return Err(RailPipeError::Protocol("expected Hello".into()));
        }
        let hello: HandshakeHello = serde_json::from_slice(&hello_frame.payload)?;
        let host_kp = EphemeralKeyPair::generate();
        let host_nonce = random_bytes::<16>();
        let session_id = hello.session_id.unwrap_or_else(random_bytes::<16>);
        let negotiated = hello.requested_security;
        let host_pub = host_kp.public_bytes();
        let shared = host_kp.diffie_hellman(hello.x25519_pubkey);
        let crypto = Arc::new(SessionCrypto::derive(
            negotiated,
            shared,
            hello.nonce,
            host_nonce,
            config.qr_secret,
            true,
        ));
        let ack = HandshakeAck {
            protocol_version: PROTOCOL_VERSION,
            device_name: config.device_name.clone(),
            session_id,
            negotiated_security: negotiated,
            x25519_pubkey: host_pub,
            nonce: host_nonce,
            assigned_pipe_id: primary_pipe.pipe_id(),
        };
        primary_pipe
            .send_frame(&Frame::new(
                MsgType::HelloAck,
                0,
                0,
                serde_json::to_vec(&ack)?,
            ))
            .await?;

        // 2. Receive manifest & compute zero-byte dedup + resume bitsets
        let m_frame = primary_pipe.recv_frame().await?;
        if m_frame.msg_type != MsgType::SessionManifest {
            return Err(RailPipeError::Protocol("expected SessionManifest".into()));
        }
        let manifest: TransferManifest = serde_json::from_slice(&m_frame.payload)?;

        let mut accepted = Vec::new();
        let mut skipped_dedup = Vec::new();
        let mut delta_candidates = Vec::new();
        let mut resume_states = Vec::new();
        let mut file_slots = HashMap::new();

        for entry in manifest.files {
            let safe_rel = sanitize_rel_path(&entry.rel_path)?;
            let final_path = dest_dir.join(&safe_rel);
            // Zero-byte dedup: identical BLAKE3 already on disk -> skip cleanly
            if final_path.exists() {
                if let Ok((sz, h)) = hash_file_blake3(&final_path) {
                    if sz == entry.size && h == entry.blake3_hash {
                        skipped_dedup.push(entry.file_id);
                        continue;
                    }
                    if entry.lane == LaneKind::LaneA {
                        delta_candidates.push(entry.file_id);
                    }
                }
            }
            accepted.push(entry.file_id);
            if entry.lane == LaneKind::LaneB {
                let part_path = PathBuf::from(format!("{}.part", final_path.display()));
                let meta_path = PathBuf::from(format!("{}.part.meta", final_path.display()));
                let raf = RandomAccessFile::open_preallocated(&part_path, entry.size)?;
                let sidecar = MetaSidecar::load_or_create(
                    &meta_path,
                    session_id,
                    entry.file_id,
                    entry.size,
                    entry.chunk_size,
                    entry.chunk_count,
                    entry.blake3_hash,
                );
                let completed = sidecar.meta.completed_indices();
                if !completed.is_empty() {
                    resume_states.push(FileResumeState {
                        file_id: entry.file_id,
                        completed_chunks: completed,
                        total_chunks: entry.chunk_count,
                    });
                }
                file_slots.insert(
                    entry.file_id,
                    Arc::new(ReceiverFileSlot {
                        entry,
                        final_path,
                        part_path,
                        raf,
                        meta: Mutex::new(sidecar),
                    }),
                );
            }
        }

        let mack = ManifestAck {
            accepted_file_ids: accepted,
            skipped_dedup_file_ids: skipped_dedup,
            delta_candidate_file_ids: delta_candidates,
            resume_states,
        };
        primary_pipe
            .send_frame(&Frame::new(
                MsgType::ManifestAck,
                0,
                0,
                serde_json::to_vec(&mack)?,
            ))
            .await?;

        let state = Arc::new(ReceiverSessionState {
            session_id,
            crypto,
            dest_dir,
            files: Mutex::new(file_slots),
            superblocks_done: Mutex::new(HashSet::new()),
            done: Arc::new(Notify::new()),
            finished: AtomicBool::new(false),
            flushed_on_timeout: AtomicBool::new(false),
        });

        let state_bg = state.clone();
        let ring_cap = config.ring_buffer_bytes;
        let handle =
            tokio::spawn(
                async move { Self::run_pipe_loop(primary_pipe, state_bg, ring_cap).await },
            );

        Ok((state, handle))
    }

    /// Authenticate and attach a secondary pipe (USB/ADB or Wi-Fi) to an active receiver session.
    pub async fn serve_attached_pipe(
        pipe: Arc<dyn Transport>,
        state: Arc<ReceiverSessionState>,
        ring_buffer_bytes: usize,
    ) -> Result<()> {
        let frame = pipe.recv_frame().await?;
        Self::serve_attached_pipe_with_first_frame(pipe, frame, state, ring_buffer_bytes).await
    }

    pub async fn serve_attached_pipe_with_first_frame(
        pipe: Arc<dyn Transport>,
        frame: Frame,
        state: Arc<ReceiverSessionState>,
        ring_buffer_bytes: usize,
    ) -> Result<()> {
        if frame.msg_type != MsgType::AttachPipe {
            return Err(RailPipeError::Protocol("expected AttachPipe".into()));
        }
        let msg: AttachPipeMsg = serde_json::from_slice(&frame.payload)?;
        let valid = msg.session_id == state.session_id
            && state
                .crypto
                .verify_attach_proof(&msg.session_id, msg.pipe_kind, &msg.hmac_proof);
        let ack = AttachPipeAck {
            accepted: valid,
            assigned_pipe_id: pipe.pipe_id(),
            reason: if valid {
                None
            } else {
                Some("HMAC proof verification failed".into())
            },
        };
        pipe.send_frame(&Frame::new(
            MsgType::AttachPipeAck,
            0,
            0,
            serde_json::to_vec(&ack)?,
        ))
        .await?;
        if !valid {
            return Err(RailPipeError::AuthFailed(
                "invalid ATTACH_PIPE HMAC proof".into(),
            ));
        }
        Self::run_pipe_loop(pipe, state, ring_buffer_bytes).await
    }

    async fn run_pipe_loop(
        pipe: Arc<dyn Transport>,
        state: Arc<ReceiverSessionState>,
        ring_buffer_bytes: usize,
    ) -> Result<()> {
        // Decoupled 16–32 MiB producer/consumer ring buffer feeding positional disk writes
        let (ring_tx, mut ring_rx) = bounded_ring_buffer::<DiskWriteTask>(ring_buffer_bytes);
        let writer_state = state.clone();
        let writer_task = tokio::spawn(async move {
            while let Some(item) = ring_rx.pop().await {
                let task = item.value;
                if task.is_superblock {
                    let already = {
                        let mut set = writer_state.superblocks_done.lock();
                        !set.insert(task.chunk_idx)
                    };
                    if already {
                        let ack = ChunkAckMsg {
                            file_id: 0,
                            chunk_idx: task.chunk_idx,
                            bytes_written: 0,
                            wire_bytes: task.wire_bytes as u32,
                            dup_discarded: true,
                        };
                        let _ = task
                            .reply_pipe
                            .send_frame(
                                &Frame::new(
                                    MsgType::ChunkAck,
                                    0,
                                    task.chunk_idx,
                                    serde_json::to_vec(&ack).unwrap_or_default(),
                                )
                                .with_flags(FrameFlags::SUPERBLOCK),
                            )
                            .await;
                        continue;
                    }
                    let decompressed = match decompress(&task.payload, task.flags) {
                        Ok(d) => d,
                        Err(e) => {
                            let rej = ChunkRejectMsg {
                                file_id: 0,
                                chunk_idx: task.chunk_idx,
                                reason: e.to_string(),
                            };
                            let _ = task
                                .reply_pipe
                                .send_frame(
                                    &Frame::new(
                                        MsgType::ChunkReject,
                                        0,
                                        task.chunk_idx,
                                        serde_json::to_vec(&rej).unwrap_or_default(),
                                    )
                                    .with_flags(FrameFlags::SUPERBLOCK),
                                )
                                .await;
                            continue;
                        }
                    };
                    let dest = writer_state.dest_dir.clone();
                    let raw_len = decompressed.len() as u32;
                    let res = tokio::task::spawn_blocking(move || {
                        unpack_superblock(&decompressed, &dest)
                    })
                    .await
                    .map_err(|e| RailPipeError::Io(std::io::Error::other(e.to_string())))
                    .and_then(|r| r);

                    match res {
                        Ok(_) => {
                            let ack = ChunkAckMsg {
                                file_id: 0,
                                chunk_idx: task.chunk_idx,
                                bytes_written: raw_len,
                                wire_bytes: task.wire_bytes as u32,
                                dup_discarded: false,
                            };
                            let _ = task
                                .reply_pipe
                                .send_frame(
                                    &Frame::new(
                                        MsgType::ChunkAck,
                                        0,
                                        task.chunk_idx,
                                        serde_json::to_vec(&ack).unwrap_or_default(),
                                    )
                                    .with_flags(FrameFlags::SUPERBLOCK),
                                )
                                .await;
                        }
                        Err(e) => {
                            let rej = ChunkRejectMsg {
                                file_id: 0,
                                chunk_idx: task.chunk_idx,
                                reason: e.to_string(),
                            };
                            let _ = task
                                .reply_pipe
                                .send_frame(
                                    &Frame::new(
                                        MsgType::ChunkReject,
                                        0,
                                        task.chunk_idx,
                                        serde_json::to_vec(&rej).unwrap_or_default(),
                                    )
                                    .with_flags(FrameFlags::SUPERBLOCK),
                                )
                                .await;
                        }
                    }
                    continue;
                }

                // Lane B positional out-of-order write into .part file
                let slot = writer_state.files.lock().get(&task.file_id).cloned();
                let Some(slot) = slot else {
                    let rej = ChunkRejectMsg {
                        file_id: task.file_id,
                        chunk_idx: task.chunk_idx,
                        reason: "unknown file_id".into(),
                    };
                    let _ = task
                        .reply_pipe
                        .send_frame(&Frame::new(
                            MsgType::ChunkReject,
                            task.file_id,
                            task.chunk_idx,
                            serde_json::to_vec(&rej).unwrap_or_default(),
                        ))
                        .await;
                    continue;
                };

                // Fast duplicate check for tail-race duplicates
                if slot.meta.lock().meta.is_complete(task.chunk_idx) {
                    let ack = ChunkAckMsg {
                        file_id: task.file_id,
                        chunk_idx: task.chunk_idx,
                        bytes_written: 0,
                        wire_bytes: task.wire_bytes as u32,
                        dup_discarded: true,
                    };
                    let _ = task
                        .reply_pipe
                        .send_frame(&Frame::new(
                            MsgType::ChunkAck,
                            task.file_id,
                            task.chunk_idx,
                            serde_json::to_vec(&ack).unwrap_or_default(),
                        ))
                        .await;
                    continue;
                }

                let offset = task.chunk_idx as u64 * slot.entry.chunk_size as u64;
                let data_len = task.payload.len();
                let raf = slot.raf.clone();
                let data = task.payload;
                let write_res =
                    tokio::task::spawn_blocking(move || raf.write_all_at(offset, &data))
                        .await
                        .map_err(|e| std::io::Error::other(e.to_string()))
                        .and_then(|r| r);

                match write_res {
                    Ok(()) => {
                        let newly = slot
                            .meta
                            .lock()
                            .mark_and_maybe_flush(task.chunk_idx, data_len as u64)
                            .unwrap_or(false);
                        let ack = ChunkAckMsg {
                            file_id: task.file_id,
                            chunk_idx: task.chunk_idx,
                            bytes_written: if newly { data_len as u32 } else { 0 },
                            wire_bytes: task.wire_bytes as u32,
                            dup_discarded: !newly,
                        };
                        let _ = task
                            .reply_pipe
                            .send_frame(&Frame::new(
                                MsgType::ChunkAck,
                                task.file_id,
                                task.chunk_idx,
                                serde_json::to_vec(&ack).unwrap_or_default(),
                            ))
                            .await;
                    }
                    Err(e) => {
                        let rej = ChunkRejectMsg {
                            file_id: task.file_id,
                            chunk_idx: task.chunk_idx,
                            reason: e.to_string(),
                        };
                        let _ = task
                            .reply_pipe
                            .send_frame(&Frame::new(
                                MsgType::ChunkReject,
                                task.file_id,
                                task.chunk_idx,
                                serde_json::to_vec(&rej).unwrap_or_default(),
                            ))
                            .await;
                    }
                }
            }
        });

        loop {
            if state.finished.load(Ordering::SeqCst) {
                break;
            }
            let frame = tokio::select! {
                _ = state.done.notified() => break,
                res = pipe.recv_frame() => match res {
                    Ok(f) => f,
                    Err(_) => {
                        state.flush_all_meta();
                        break;
                    }
                },
            };
            match frame.msg_type {
                MsgType::ChunkData | MsgType::SuperBlockData => {
                    let wire_bytes = frame.wire_len();
                    let payload = if frame.flags.contains(FrameFlags::ENCRYPTED) {
                        let mut header = [0u8; FRAME_HEADER_LEN];
                        frame.encode_header(&mut header);
                        match state.crypto.decrypt(&header, &frame.payload) {
                            Ok(pt) => pt,
                            Err(e) => {
                                let rej = ChunkRejectMsg {
                                    file_id: frame.file_id,
                                    chunk_idx: frame.chunk_idx,
                                    reason: e.to_string(),
                                };
                                let _ = pipe
                                    .send_frame(&Frame::new(
                                        MsgType::ChunkReject,
                                        frame.file_id,
                                        frame.chunk_idx,
                                        serde_json::to_vec(&rej)?,
                                    ))
                                    .await;
                                continue;
                            }
                        }
                    } else {
                        frame.payload
                    };
                    let byte_len = payload.len();
                    let _ = ring_tx
                        .push(
                            DiskWriteTask {
                                file_id: frame.file_id,
                                chunk_idx: frame.chunk_idx,
                                is_superblock: frame.msg_type == MsgType::SuperBlockData,
                                payload,
                                flags: frame.flags,
                                wire_bytes,
                                reply_pipe: pipe.clone(),
                            },
                            byte_len,
                        )
                        .await;
                }
                MsgType::Pause => {
                    state.flush_all_meta();
                }
                MsgType::Cancel => {
                    state.flush_all_meta();
                    break;
                }
                MsgType::Ping => {
                    let _ = pipe
                        .send_frame(&Frame::new(MsgType::Pong, 0, 0, frame.payload))
                        .await;
                }
                MsgType::SessionDone => {
                    drop(ring_tx);
                    let _ = writer_task.await;
                    state.flush_all_meta();
                    state.finalize_completed_files()?;
                    state.finished.store(true, Ordering::SeqCst);
                    state.done.notify_waiters();
                    return Ok(());
                }
                _ => {}
            }
        }

        drop(ring_tx);
        let _ = writer_task.await;
        Ok(())
    }
}

/// Helper to scan a folder recursively into `InputFileSpec` entries.
pub fn collect_folder_files(root: &Path) -> Result<Vec<InputFileSpec>> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
    {
        let rel = entry
            .path()
            .strip_prefix(root)
            .map_err(|_| RailPipeError::InvalidPath(entry.path().display().to_string()))?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        out.push(InputFileSpec::from_path(entry.path(), rel_str)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::tcp::{TcpListenerHost, TcpTransport};
    use railpipe_proto::PipeKind;

    #[tokio::test]
    async fn end_to_end_dual_pipe_encrypted_transfer_and_dedup() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();

        // Large incompressible file (Lane B, 6 MiB)
        let big_path = src_dir.path().join("video.bin");
        let big_data: Vec<u8> = (0..(6 * 1024 * 1024))
            .map(|i: usize| {
                let mut z = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                z ^= z >> 30;
                z = z.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                (z >> 24) as u8
            })
            .collect();
        fs::write(&big_path, &big_data).unwrap();

        // Small compressible files (Lane A)
        for i in 0..20 {
            let p = src_dir.path().join(format!("code/file_{i}.rs"));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(
                &p,
                format!("pub fn f_{i}() {{ /* {} */ }}\n", "railpipe ".repeat(120)),
            )
            .unwrap();
        }

        let listener = TcpListenerHost::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr();
        let dst_path = dst_dir.path().to_path_buf();

        let server_task = tokio::spawn(async move {
            let p1 = Arc::new(
                listener
                    .accept(1, PipeKind::Wifi5, "rx-wifi")
                    .await
                    .unwrap(),
            );
            let (state, h1) =
                RailPipeReceiver::accept_primary(p1, dst_path, SessionConfig::default())
                    .await
                    .unwrap();
            let p2 = Arc::new(
                listener
                    .accept(2, PipeKind::UsbAdb, "rx-usb")
                    .await
                    .unwrap(),
            );
            let st2 = state.clone();
            let h2 = tokio::spawn(async move {
                RailPipeReceiver::serve_attached_pipe(p2, st2, DEFAULT_RING_BUFFER_BYTES).await
            });
            h1.await.unwrap().unwrap();
            let _ = h2.await;
        });

        let c1 = Arc::new(
            TcpTransport::connect(addr, 1, PipeKind::Wifi5, "tx-wifi")
                .await
                .unwrap(),
        );
        let c2 = Arc::new(
            TcpTransport::connect(addr, 2, PipeKind::UsbAdb, "tx-usb")
                .await
                .unwrap(),
        );
        let files = collect_folder_files(src_dir.path()).unwrap();
        let outcome = RailPipeSender::send_files(
            c1,
            vec![c2],
            files,
            SessionConfig::default(),
            SessionController::new(),
            None,
        )
        .await
        .unwrap();
        server_task.await.unwrap();

        assert_eq!(outcome.total_files, 21);
        assert!(outcome.bytes_saved_compression > 0);
        assert_eq!(
            fs::read(dst_dir.path().join("video.bin")).unwrap(),
            big_data
        );

        // Second run -> 100% zero-byte dedup!
        let listener2 = TcpListenerHost::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr2 = listener2.local_addr();
        let dst_path2 = dst_dir.path().to_path_buf();
        let server2 = tokio::spawn(async move {
            let p1 = Arc::new(
                listener2
                    .accept(1, PipeKind::Wifi5, "rx-dedup")
                    .await
                    .unwrap(),
            );
            let (_st, h) =
                RailPipeReceiver::accept_primary(p1, dst_path2, SessionConfig::default())
                    .await
                    .unwrap();
            h.await.unwrap().unwrap();
        });
        let c_dedup = Arc::new(
            TcpTransport::connect(addr2, 1, PipeKind::Wifi5, "tx-dedup")
                .await
                .unwrap(),
        );
        let files2 = collect_folder_files(src_dir.path()).unwrap();
        let out2 = RailPipeSender::send_files(
            c_dedup,
            vec![],
            files2,
            SessionConfig::default(),
            SessionController::new(),
            None,
        )
        .await
        .unwrap();
        server2.await.unwrap();
        assert_eq!(out2.dedup_skipped_files, 21);
        assert_eq!(out2.wire_bytes_sent, 0);
    }

    #[test]
    fn codec_link_estimate_derives_from_active_pipe_kinds() {
        struct DummyPipe(PipeKind);
        #[async_trait::async_trait]
        impl Transport for DummyPipe {
            fn pipe_id(&self) -> u64 {
                1
            }
            fn pipe_kind(&self) -> PipeKind {
                self.0
            }
            fn pipe_label(&self) -> &str {
                "dummy"
            }
            async fn send_frame(&self, _frame: &Frame) -> Result<()> {
                Ok(())
            }
            async fn recv_frame(&self) -> Result<Frame> {
                Err(RailPipeError::Cancelled)
            }
            fn pipe_metrics(&self) -> crate::transport::PipeMetrics {
                Default::default()
            }
            async fn close(&self) -> Result<()> {
                Ok(())
            }
        }
        let w24 = DummyPipe(PipeKind::Wifi24);
        let w24_bps = estimate_link_bps_for_pipes(&w24, &[]);
        assert!(
            w24_bps < railpipe_proto::LZ4_FAST_LINK_BPS,
            "Wifi24 alone should pick Zstd"
        );
        assert!(matches!(
            select_codec(w24_bps),
            railpipe_proto::CompressionCodec::Zstd(_)
        ));

        let usb = DummyPipe(PipeKind::UsbAdb);
        let bonded_bps = estimate_link_bps_for_pipes(&w24, &[Arc::new(usb)]);
        assert!(
            bonded_bps >= railpipe_proto::LZ4_FAST_LINK_BPS,
            "Wifi24+UsbAdb should pick LZ4"
        );
        assert_eq!(
            select_codec(bonded_bps),
            railpipe_proto::CompressionCodec::Lz4
        );
    }
}

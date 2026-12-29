use std::fs::File;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use railpipe_core::pairing::generate_pairing_info;
use railpipe_core::proto::{
    Frame, LaneKind, MsgType, PairingInfo, PipeKind, SecurityMode, TelemetrySnapshot,
    TransferState, DEFAULT_RING_BUFFER_BYTES, DEFAULT_TCP_PORT, TELEMETRY_INTERVAL_MS,
};
use railpipe_core::session::{
    InputFileSpec, RailPipeReceiver, RailPipeSender, ReceiverSessionState, SessionConfig,
    SessionController,
};
use railpipe_core::transport::tcp::{TcpListenerHost, TcpTransport};
use railpipe_core::{DiscoveryService, Transport};
use tokio::runtime::Runtime;
use tokio::sync::oneshot;

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("RailPipe error: {msg}")]
    General { msg: String },
    #[error("Invalid pairing URI: {msg}")]
    InvalidPairing { msg: String },
    #[error("Invalid file descriptor or path: {msg}")]
    InvalidFile { msg: String },
}

impl From<railpipe_core::RailPipeError> for FfiError {
    fn from(e: railpipe_core::RailPipeError) -> Self {
        Self::General { msg: e.to_string() }
    }
}

/// Zero-copy file descriptor or direct path input (never passes byte arrays across FFI).
#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiFileInput {
    pub rel_path: String,
    pub path: Option<String>,
    /// Detached Unix/Android RawFd from `ParcelFileDescriptor.detachFd()`.
    pub raw_fd: Option<i32>,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPairingInfo {
    pub session_id_hex: String,
    pub secret_hex: String,
    pub host_ip: String,
    pub port: u16,
    pub ssid: Option<String>,
    pub passphrase: Option<String>,
    pub band_ghz: Option<String>,
    pub security_mode: String,
    pub device_name: String,
    pub qr_uri: String,
}

impl From<PairingInfo> for FfiPairingInfo {
    fn from(p: PairingInfo) -> Self {
        let qr_uri = p.to_qr_uri();
        let security_mode = match p.security_mode {
            SecurityMode::DirectApNoEncrypt => "ap_plain",
            SecurityMode::DirectApEncrypted => "ap_enc",
            SecurityMode::SharedLanEncrypted => "lan_enc",
        }
        .to_string();
        Self {
            session_id_hex: p.session_id_hex,
            secret_hex: p.secret_hex,
            host_ip: p.host_ip,
            port: p.port,
            ssid: p.ssid,
            passphrase: p.passphrase,
            band_ghz: p.band_ghz,
            security_mode,
            device_name: p.device_name,
            qr_uri,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPipeTelemetry {
    pub pipe_id: u64,
    pub pipe_kind: String,
    pub label: String,
    pub wire_bps: f64,
    pub rtt_ms: f64,
    pub inflight_chunks: u32,
    pub window_size: u32,
    pub bytes_sent: u64,
    pub chunks_completed: u64,
    pub active: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiFileProgress {
    pub file_id: u32,
    pub rel_path: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub lane: String,
    pub completed: bool,
    pub dedup_skipped: bool,
    pub verified: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiTelemetrySnapshot {
    pub session_id_hex: String,
    pub state: String,
    pub total_bytes: u64,
    pub effective_bytes_transferred: u64,
    pub wire_bytes_sent: u64,
    pub bytes_saved_compression: u64,
    pub bytes_saved_delta: u64,
    pub bytes_saved_dedup: u64,
    pub combined_wire_bps: f64,
    pub effective_bps: f64,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
    pub tail_race_wins: u64,
    pub duplicates_discarded: u64,
    pub failover_requeues: u64,
    pub pipes: Vec<FfiPipeTelemetry>,
    pub files: Vec<FfiFileProgress>,
    pub error_message: Option<String>,
}

impl From<TelemetrySnapshot> for FfiTelemetrySnapshot {
    fn from(s: TelemetrySnapshot) -> Self {
        Self {
            session_id_hex: s.session_id_hex,
            state: format!("{:?}", s.state),
            total_bytes: s.total_bytes,
            effective_bytes_transferred: s.effective_bytes_transferred,
            wire_bytes_sent: s.wire_bytes_sent,
            bytes_saved_compression: s.bytes_saved_compression,
            bytes_saved_delta: s.bytes_saved_delta,
            bytes_saved_dedup: s.bytes_saved_dedup,
            combined_wire_bps: s.combined_wire_bps,
            effective_bps: s.effective_bps,
            elapsed_ms: s.elapsed_ms,
            eta_ms: s.eta_ms,
            tail_race_wins: s.tail_race_wins,
            duplicates_discarded: s.duplicates_discarded,
            failover_requeues: s.failover_requeues,
            pipes: s
                .pipes
                .into_iter()
                .map(|p| FfiPipeTelemetry {
                    pipe_id: p.pipe_id,
                    pipe_kind: p.pipe_kind.display_name().to_string(),
                    label: p.label,
                    wire_bps: p.wire_bps,
                    rtt_ms: p.rtt_ms,
                    inflight_chunks: p.inflight_chunks as u32,
                    window_size: p.window_size as u32,
                    bytes_sent: p.bytes_sent,
                    chunks_completed: p.chunks_completed,
                    active: p.active,
                })
                .collect(),
            files: s
                .files
                .into_iter()
                .map(|f| FfiFileProgress {
                    file_id: f.file_id,
                    rel_path: f.rel_path,
                    total_bytes: f.total_bytes,
                    transferred_bytes: f.transferred_bytes,
                    lane: match f.lane {
                        LaneKind::LaneA => "A",
                        LaneKind::LaneB => "B",
                    }
                    .to_string(),
                    completed: f.completed,
                    dedup_skipped: f.dedup_skipped,
                    verified: f.verified,
                })
                .collect(),
            error_message: s.error_message,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiSessionOutcome {
    pub session_id_hex: String,
    pub total_files: u32,
    pub total_bytes: u64,
    pub wire_bytes_sent: u64,
    pub effective_bytes_transferred: u64,
    pub bytes_saved_compression: u64,
    pub bytes_saved_delta: u64,
    pub bytes_saved_dedup: u64,
    pub dedup_skipped_files: u32,
    pub elapsed_ms: u64,
    pub combined_wire_bps: f64,
    pub effective_bps: f64,
    pub tail_race_wins: u64,
    pub failover_requeues: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiApkBundleInfo {
    pub path: String,
    pub is_split_bundle: bool,
    pub apk_entries: Vec<String>,
    pub total_uncompressed_bytes: u64,
}

/// Foreign callback interface throttled to <= 10 Hz (100 ms interval).
#[uniffi::export(callback_interface)]
pub trait FfiProgressListener: Send + Sync {
    fn on_telemetry(&self, snapshot: FfiTelemetrySnapshot);
}

fn parse_security_mode(s: &str) -> SecurityMode {
    match s {
        "ap_plain" => SecurityMode::DirectApNoEncrypt,
        "ap_enc" => SecurityMode::DirectApEncrypted,
        _ => SecurityMode::SharedLanEncrypted,
    }
}

fn parse_pipe_kind(s: &str) -> PipeKind {
    match s {
        "wifi24" => PipeKind::Wifi24,
        "wifi5" => PipeKind::Wifi5,
        "usb_adb" => PipeKind::UsbAdb,
        "usb3" => PipeKind::Usb3,
        "ethernet" => PipeKind::Ethernet,
        _ => PipeKind::Wifi5,
    }
}

/// Main UniFFI object exposed to Android Kotlin.
/// Strict zero-copy contract: accepts integer RawFds or direct paths once per file.
#[derive(uniffi::Object)]
pub struct RailPipeEngine {
    device_name: String,
    runtime: Arc<Runtime>,
    controller: SessionController,
    active_receiver: Arc<Mutex<Option<Arc<ReceiverSessionState>>>>,
    host_shutdown: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    pairing_qr: Arc<Mutex<Option<String>>>,
}

#[uniffi::export]
impl RailPipeEngine {
    #[uniffi::constructor]
    pub fn new(device_name: String) -> Arc<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("failed to initialize RailPipe tokio runtime");
        Arc::new(Self {
            device_name,
            runtime: Arc::new(runtime),
            controller: SessionController::new(),
            active_receiver: Arc::new(Mutex::new(None)),
            host_shutdown: Arc::new(Mutex::new(None)),
            pairing_qr: Arc::new(Mutex::new(None)),
        })
    }

    /// Start Android TCP listener host (zero-firewall-popup direction rule: Android hosts).
    #[allow(clippy::too_many_arguments)]
    pub fn start_host(
        &self,
        bind_port: u16,
        dest_dir: String,
        host_ip: String,
        direct_ap: bool,
        encrypt_direct_ap: bool,
        ssid: Option<String>,
        passphrase: Option<String>,
        band_ghz: Option<String>,
    ) -> Result<FfiPairingInfo, FfiError> {
        self.stop_host();
        let port = if bind_port == 0 {
            DEFAULT_TCP_PORT
        } else {
            bind_port
        };
        let pairing = generate_pairing_info(
            host_ip,
            port,
            self.device_name.clone(),
            ssid,
            passphrase,
            band_ghz,
            direct_ap,
            encrypt_direct_ap,
        );
        let qr_secret = pairing
            .secret_bytes()
            .map_err(|e| FfiError::InvalidPairing { msg: e.to_string() })?;
        *self.pairing_qr.lock() = Some(pairing.to_qr_uri());

        let addr: SocketAddr = format!("0.0.0.0:{port}")
            .parse()
            .map_err(|e: std::net::AddrParseError| FfiError::General { msg: e.to_string() })?;
        let listener = self
            .runtime
            .block_on(TcpListenerHost::bind(addr))
            .map_err(FfiError::from)?;

        let (tx, mut rx) = oneshot::channel::<()>();
        *self.host_shutdown.lock() = Some(tx);

        let dest = PathBuf::from(dest_dir);
        let receiver_slot = self.active_receiver.clone();
        let dev_name = self.device_name.clone();
        let security_mode = pairing.security_mode;
        let pairing_code = pairing.pairing_code();
        let advertised_pipe = match pairing.band_ghz.as_deref() {
            Some("5") | Some("6") => PipeKind::Wifi5,
            _ => PipeKind::Wifi24,
        };

        self.runtime.spawn(async move {
            let mut pipe_counter = 1u64;
            let mut beacon_tick = tokio::time::interval(Duration::from_millis(1500));
            let session_hint = Some(format!("CODE:{pairing_code}"));
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    _ = beacon_tick.tick() => {
                        let _ = DiscoveryService::broadcast_beacon(
                            &dev_name,
                            port,
                            advertised_pipe,
                            security_mode,
                            session_hint.clone(),
                            None,
                        ).await;
                    }
                    accept_res = listener.accept(pipe_counter, advertised_pipe, format!("rx-pipe-{pipe_counter}")) => {
                        let Ok(transport) = accept_res else { break; };
                        let transport: Arc<dyn Transport> = Arc::new(transport);
                        pipe_counter += 1;

                        let receiver_slot = receiver_slot.clone();
                        let dest = dest.clone();
                        let dev_name = dev_name.clone();
                        tokio::spawn(async move {
                            let Ok(first_frame) = transport.recv_frame().await else {
                                return;
                            };
                            match first_frame.msg_type {
                                MsgType::SpeedTestStart => {
                                    let _ = RailPipeReceiver::serve_speed_test(transport, first_frame).await;
                                }
                                MsgType::Ping => {
                                    let _ = transport
                                        .send_frame(&Frame::new(MsgType::Pong, 0, 0, first_frame.payload))
                                        .await;
                                }
                                MsgType::AttachPipe => {
                                    let existing = receiver_slot.lock().clone();
                                    if let Some(st) = existing {
                                        let _ = RailPipeReceiver::serve_attached_pipe_with_first_frame(
                                            transport,
                                            first_frame,
                                            st,
                                            DEFAULT_RING_BUFFER_BYTES,
                                        ).await;
                                    }
                                }
                                MsgType::Hello => {
                                    let cfg = SessionConfig {
                                        device_name: dev_name,
                                        security_mode,
                                        qr_secret: Some(qr_secret),
                                        ..Default::default()
                                    };
                                    match RailPipeReceiver::accept_primary_with_first_frame(
                                        transport,
                                        first_frame,
                                        dest,
                                        cfg,
                                    ).await {
                                        Ok((state, handle)) => {
                                            *receiver_slot.lock() = Some(state);
                                            let _ = handle.await;
                                            *receiver_slot.lock() = None;
                                        }
                                        Err(e) => {
                                            tracing::warn!(error = %e, "primary accept failed");
                                        }
                                    }
                                }
                                _ => {}
                            }
                        });
                    }
                }
            }
        });

        Ok(pairing.into())
    }

    pub fn stop_host(&self) {
        if let Some(tx) = self.host_shutdown.lock().take() {
            let _ = tx.send(());
        }
        self.flush_resume_state();
    }

    /// Connect outbound to a peer host and send files using zero-copy paths or detached RawFds.
    #[allow(clippy::too_many_arguments)]
    pub fn connect_and_send(
        &self,
        host_ip: String,
        port: u16,
        files: Vec<FfiFileInput>,
        security_mode: String,
        qr_secret_hex: Option<String>,
        secondary_adb_port: Option<u16>,
        listener: Box<dyn FfiProgressListener>,
    ) -> Result<FfiSessionOutcome, FfiError> {
        let addr: SocketAddr = format!("{host_ip}:{port}")
            .parse()
            .map_err(|e: std::net::AddrParseError| FfiError::General { msg: e.to_string() })?;
        let qr_secret = match qr_secret_hex {
            Some(ref h) if !h.is_empty() => {
                let bytes =
                    hex::decode(h).map_err(|e| FfiError::InvalidPairing { msg: e.to_string() })?;
                if bytes.len() != 32 {
                    return Err(FfiError::InvalidPairing {
                        msg: "qr_secret_hex must be 32 bytes".into(),
                    });
                }
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&bytes);
                Some(arr)
            }
            _ => None,
        };

        let specs: Vec<InputFileSpec> = files
            .into_iter()
            .map(|f| InputFileSpec {
                rel_path: f.rel_path,
                path: f.path.map(PathBuf::from),
                raw_fd: f.raw_fd,
                size: f.size,
                modified_ms: f.modified_ms,
            })
            .collect();

        let cfg = SessionConfig {
            device_name: self.device_name.clone(),
            security_mode: parse_security_mode(&security_mode),
            qr_secret,
            ..Default::default()
        };

        // 10 Hz throttle guard around Kotlin callback
        let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(1)));
        let listener = Arc::new(listener);
        let cb: Arc<dyn Fn(TelemetrySnapshot) + Send + Sync> = Arc::new(move |snap| {
            let should_emit = {
                let mut last = last_emit.lock();
                if snap.state == TransferState::Completed
                    || snap.state == TransferState::Failed
                    || last.elapsed() >= Duration::from_millis(TELEMETRY_INTERVAL_MS)
                {
                    *last = Instant::now();
                    true
                } else {
                    false
                }
            };
            if should_emit {
                listener.on_telemetry(snap.into());
            }
        });

        let ctrl = self.controller.clone();
        let outcome = self.runtime.block_on(async move {
            let primary: Arc<dyn Transport> =
                Arc::new(TcpTransport::connect(addr, 1, PipeKind::Wifi5, "wifi-primary").await?);
            let mut extras: Vec<Arc<dyn Transport>> = Vec::new();
            if let Some(adb_port) = secondary_adb_port {
                let adb_addr: SocketAddr = SocketAddr::from(([127, 0, 0, 1], adb_port));
                if let Ok(t) = TcpTransport::connect(adb_addr, 2, PipeKind::UsbAdb, "usb-adb").await
                {
                    extras.push(Arc::new(t));
                }
            }
            RailPipeSender::send_files(primary, extras, specs, cfg, ctrl, Some(cb)).await
        })?;

        Ok(FfiSessionOutcome {
            session_id_hex: hex::encode(outcome.session_id),
            total_files: outcome.total_files as u32,
            total_bytes: outcome.total_bytes,
            wire_bytes_sent: outcome.wire_bytes_sent,
            effective_bytes_transferred: outcome.effective_bytes_transferred,
            bytes_saved_compression: outcome.bytes_saved_compression,
            bytes_saved_delta: outcome.bytes_saved_delta,
            bytes_saved_dedup: outcome.bytes_saved_dedup,
            dedup_skipped_files: outcome.dedup_skipped_files as u32,
            elapsed_ms: outcome.elapsed_ms,
            combined_wire_bps: outcome.combined_wire_bps,
            effective_bps: outcome.effective_bps,
            tail_race_wins: outcome.tail_race_wins,
            failover_requeues: outcome.failover_requeues,
        })
    }

    /// Hot-plug an additional TCP pipe mid-transfer via `ATTACH_PIPE` + HMAC proof.
    pub fn attach_pipe_tcp(
        &self,
        host_ip: String,
        port: u16,
        pipe_kind: String,
        label: String,
    ) -> Result<u64, FfiError> {
        let addr: SocketAddr = format!("{host_ip}:{port}")
            .parse()
            .map_err(|e: std::net::AddrParseError| FfiError::General { msg: e.to_string() })?;
        let kind = parse_pipe_kind(&pipe_kind);
        let ctrl = self.controller.clone();
        let pid = self.runtime.block_on(async move {
            let t: Arc<dyn Transport> =
                Arc::new(TcpTransport::connect(addr, 99, kind, label).await?);
            ctrl.attach_sender_pipe(t).await
        })?;
        Ok(pid)
    }

    pub fn pause(&self) {
        self.controller.pause();
        self.flush_resume_state();
    }

    pub fn resume(&self) {
        self.controller.resume();
    }

    pub fn cancel(&self) {
        self.controller.cancel();
        self.flush_resume_state();
    }

    /// Atomically flush all `.part.meta` sidecars (used on Android 15+ `Service.onTimeout()`).
    pub fn flush_resume_state(&self) {
        if let Some(state) = self.active_receiver.lock().as_ref() {
            state.flush_all_meta();
        }
    }

    pub fn get_telemetry(&self) -> FfiTelemetrySnapshot {
        self.controller.snapshot().into()
    }

    pub fn get_pairing_qr(&self) -> Option<String> {
        self.pairing_qr.lock().clone()
    }

    pub fn parse_pairing_qr(&self, uri: String) -> Result<FfiPairingInfo, FfiError> {
        let parsed = PairingInfo::from_qr_uri(&uri)
            .map_err(|e| FfiError::InvalidPairing { msg: e.to_string() })?;
        Ok(parsed.into())
    }

    /// Inspect `.apk`, `.apks`, or `.xapk` bundles so Android can drive `PackageInstaller.Session`.
    pub fn inspect_apk_bundle(&self, path: String) -> Result<FfiApkBundleInfo, FfiError> {
        let lower = path.to_lowercase();
        let p = PathBuf::from(&path);
        if !p.exists() {
            return Err(FfiError::InvalidFile {
                msg: format!("file not found: {path}"),
            });
        }
        let is_split_bundle = lower.ends_with(".apks") || lower.ends_with(".xapk");
        if !is_split_bundle {
            let sz = std::fs::metadata(&p)
                .map_err(|e| FfiError::InvalidFile { msg: e.to_string() })?
                .len();
            return Ok(FfiApkBundleInfo {
                path,
                is_split_bundle: false,
                apk_entries: vec![p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string()],
                total_uncompressed_bytes: sz,
            });
        }
        let file = File::open(&p).map_err(|e| FfiError::InvalidFile { msg: e.to_string() })?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| FfiError::InvalidFile {
            msg: format!("invalid zip archive: {e}"),
        })?;
        let mut entries = Vec::new();
        let mut total = 0u64;
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| FfiError::InvalidFile { msg: e.to_string() })?;
            if entry.name().to_lowercase().ends_with(".apk") {
                entries.push(entry.name().to_string());
                total += entry.size();
            }
        }
        Ok(FfiApkBundleInfo {
            path,
            is_split_bundle: true,
            apk_entries: entries,
            total_uncompressed_bytes: total,
        })
    }
}

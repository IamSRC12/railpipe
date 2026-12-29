mod wlan;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use railpipe_core::transport::adb::{AdbEvent, AdbForward, AdbWatcher};
use railpipe_core::{
    DiscoveryService, InputFileSpec, RailPipeSender, SessionConfig, SessionController,
    TcpTransport, Transport,
};
use railpipe_proto::{
    DEFAULT_TCP_PORT, LANE_A_MAX_FILE_BYTES, LaneKind, PairingInfo, PipeKind, SecurityMode,
    TelemetrySnapshot, TransferState,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use walkdir::WalkDir;

use crate::wlan::WlanJoinResult;

#[derive(Debug, Clone, Serialize)]
pub struct AdbDeviceDto {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub local_port: Option<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdbForwardDto {
    pub serial: String,
    pub local_port: u16,
    pub device_port: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredPeerDto {
    pub ip: String,
    pub port: u16,
    pub device_name: String,
    pub device_os: String,
    pub pipe_kind: PipeKind,
    pub security_mode: SecurityMode,
    pub session_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectedFileDto {
    pub path: String,
    pub rel_path: String,
    pub size: u64,
    pub lane: LaneKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct PathSummaryDto {
    pub file_count: usize,
    pub total_bytes: u64,
    pub files: Vec<InspectedFileDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SendStartDto {
    pub started: bool,
    pub file_count: usize,
    pub total_bytes: u64,
    pub active_pipes: Vec<String>,
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionOutcomeDto {
    pub session_id_hex: String,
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

#[derive(Debug, Clone, Serialize)]
struct DetachedPayload {
    serial: String,
}

impl From<AdbForward> for AdbForwardDto {
    fn from(f: AdbForward) -> Self {
        Self {
            serial: f.serial,
            local_port: f.local_port,
            device_port: f.device_port,
        }
    }
}

pub struct AppState {
    controller: Arc<Mutex<SessionController>>,
    next_pipe_id: AtomicU64,
    adb_forwards: Arc<Mutex<HashMap<String, AdbForward>>>,
    adb_watcher: Arc<AdbWatcher>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            controller: Arc::new(Mutex::new(SessionController::new())),
            next_pipe_id: AtomicU64::new(1),
            adb_forwards: Arc::new(Mutex::new(HashMap::new())),
            adb_watcher: Arc::new(AdbWatcher::new(DEFAULT_TCP_PORT, 47300)),
        }
    }
}

fn expand_input_paths(paths: &[String]) -> Result<Vec<InputFileSpec>, String> {
    let mut specs = Vec::new();
    for raw in paths {
        let p = Path::new(raw);
        if !p.exists() {
            return Err(format!("Path does not exist: {raw}"));
        }
        if p.is_file() {
            let rel = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw.clone());
            let spec = InputFileSpec::from_path(p, rel)
                .map_err(|e| format!("Failed to inspect file {raw}: {e}"))?;
            specs.push(spec);
        } else if p.is_dir() {
            let root_name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "folder".into());
            for entry in WalkDir::new(p).follow_links(false) {
                let entry = entry.map_err(|e| format!("Failed to read directory {raw}: {e}"))?;
                if entry.file_type().is_file() {
                    let sub_rel = entry
                        .path()
                        .strip_prefix(p)
                        .map_err(|e| format!("Failed to relativize path: {e}"))?;
                    let rel = format!(
                        "{}/{}",
                        root_name,
                        sub_rel.to_string_lossy().replace('\\', "/")
                    );
                    let spec = InputFileSpec::from_path(entry.path(), rel)
                        .map_err(|e| format!("Failed to inspect {}: {e}", entry.path().display()))?;
                    specs.push(spec);
                }
            }
        }
    }
    if specs.is_empty() {
        return Err("No files found in the selected paths.".into());
    }
    Ok(specs)
}

fn parse_qr_secret_hex(qr_secret_hex: Option<String>) -> Result<Option<[u8; 32]>, String> {
    let Some(raw) = qr_secret_hex else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let bytes = hex::decode(trimmed).map_err(|e| format!("Invalid QR secret hex: {e}"))?;
    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "QR secret must be exactly 32 bytes (64 hex chars).".to_string())?;
    Ok(Some(arr))
}

async fn connect_tcp_with_timeout(
    addr: SocketAddr,
    pipe_id: u64,
    pipe_kind: PipeKind,
    label: String,
    timeout: Duration,
) -> Result<TcpTransport, String> {
    tokio::time::timeout(timeout, TcpTransport::connect(addr, pipe_id, pipe_kind, label))
        .await
        .map_err(|_| format!("Connection timed out to {addr}"))?
        .map_err(|e| format!("Failed to connect to {addr}: {e}"))
}

fn local_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "RailPipe Desktop".into())
}

#[tauri::command]
async fn get_adb_devices(state: State<'_, AppState>) -> Result<Vec<AdbDeviceDto>, String> {
    let devices = AdbWatcher::list_devices()
        .await
        .map_err(|e| e.to_string())?;
    let fwds = state.adb_forwards.lock();
    Ok(devices
        .into_iter()
        .map(|d| {
            let local_port = fwds.get(&d.serial).map(|f| f.local_port);
            AdbDeviceDto {
                serial: d.serial,
                state: d.state,
                model: d.model,
                local_port,
            }
        })
        .collect())
}

#[tauri::command]
async fn setup_adb_forward(
    serial: String,
    local_port: Option<u16>,
    state: State<'_, AppState>,
) -> Result<AdbForwardDto, String> {
    let port = local_port.unwrap_or(47300);
    let fwd = state
        .adb_watcher
        .setup_forward(&serial, port)
        .await
        .map_err(|e| e.to_string())?;
    state
        .adb_forwards
        .lock()
        .insert(fwd.serial.clone(), fwd.clone());
    Ok(fwd.into())
}

#[tauri::command]
async fn scan_lan_peers(timeout_ms: Option<u64>) -> Result<Vec<DiscoveredPeerDto>, String> {
    let timeout = Duration::from_millis(timeout_ms.unwrap_or(2000).clamp(300, 10_000));
    let peers = DiscoveryService::scan_peers(timeout, None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(peers
        .into_iter()
        .map(|p| DiscoveredPeerDto {
            ip: p.addr.to_string(),
            port: p.beacon.tcp_port,
            device_name: p.beacon.device_name,
            device_os: p.beacon.device_os,
            pipe_kind: p.beacon.pipe_kind,
            security_mode: p.beacon.security_mode,
            session_hint: p.beacon.session_hint,
        })
        .collect())
}

#[tauri::command]
fn parse_pairing_qr(uri: String) -> Result<PairingInfo, String> {
    PairingInfo::from_qr_uri(uri.trim()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn join_direct_ap(ssid: String, passphrase: String) -> Result<WlanJoinResult, String> {
    wlan::join_direct_ap(&ssid, &passphrase).await
}

#[tauri::command]
fn inspect_paths(paths: Vec<String>) -> Result<PathSummaryDto, String> {
    let specs = expand_input_paths(&paths)?;
    let total_bytes = specs.iter().map(|s| s.size).sum();
    let file_count = specs.len();
    let files = specs
        .into_iter()
        .take(200)
        .map(|s| {
            let lane = if s.size < LANE_A_MAX_FILE_BYTES {
                LaneKind::LaneA
            } else {
                LaneKind::LaneB
            };
            InspectedFileDto {
                path: s
                    .path
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                rel_path: s.rel_path,
                size: s.size,
                lane,
            }
        })
        .collect();
    Ok(PathSummaryDto {
        file_count,
        total_bytes,
        files,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn send_files(
    app: AppHandle,
    state: State<'_, AppState>,
    host_ip: String,
    port: u16,
    paths: Vec<String>,
    security_mode: SecurityMode,
    qr_secret_hex: Option<String>,
    adb_local_port: Option<u16>,
    wifi_pipe_kind: Option<PipeKind>,
) -> Result<SendStartDto, String> {
    {
        let current_state = state.controller.lock().snapshot().state;
        if matches!(
            current_state,
            TransferState::Connecting | TransferState::Transferring | TransferState::Paused
        ) {
            return Err("A transfer is already active. Cancel it before starting a new one.".into());
        }
    }

    let specs = expand_input_paths(&paths)?;
    let total_bytes: u64 = specs.iter().map(|s| s.size).sum();
    let file_count = specs.len();
    let qr_secret = parse_qr_secret_hex(qr_secret_hex)?;

    let trimmed_ip = host_ip.trim().to_string();
    let has_wifi = !trimmed_ip.is_empty();
    let mut connected_pipes: Vec<Arc<dyn Transport>> = Vec::new();
    let mut active_pipe_labels: Vec<String> = Vec::new();
    let mut notices: Vec<String> = Vec::new();

    if has_wifi {
        let ip: IpAddr = trimmed_ip
            .parse()
            .map_err(|_| format!("Invalid host IP address: {trimmed_ip}"))?;
        let target_port = if port == 0 { DEFAULT_TCP_PORT } else { port };
        let addr = SocketAddr::new(ip, target_port);
        let pipe_kind = wifi_pipe_kind.unwrap_or(PipeKind::Wifi5);
        let pid = state.next_pipe_id.fetch_add(1, Ordering::Relaxed);
        let label = format!("{} ({ip})", pipe_kind.display_name());
        match connect_tcp_with_timeout(addr, pid, pipe_kind, label.clone(), Duration::from_secs(6))
            .await
        {
            Ok(t) => {
                connected_pipes.push(Arc::new(t));
                active_pipe_labels.push(label);
            }
            Err(e) => notices.push(e),
        }
    }

    if let Some(lp) = adb_local_port {
        let addr = SocketAddr::from(([127, 0, 0, 1], lp));
        let pid = state.next_pipe_id.fetch_add(1, Ordering::Relaxed);
        let label = format!("USB ADB (:{lp})");
        match connect_tcp_with_timeout(
            addr,
            pid,
            PipeKind::UsbAdb,
            label.clone(),
            Duration::from_secs(4),
        )
        .await
        {
            Ok(t) => {
                connected_pipes.push(Arc::new(t));
                active_pipe_labels.push(label);
            }
            Err(e) => notices.push(e),
        }
    }

    if connected_pipes.is_empty() {
        let detail = if notices.is_empty() {
            "Provide a peer IP address or an attached USB (ADB) device.".to_string()
        } else {
            notices.join(" | ")
        };
        return Err(detail);
    }

    let primary_pipe = connected_pipes.remove(0);
    let extra_pipes = connected_pipes;

    let controller = SessionController::new();
    *state.controller.lock() = controller.clone();

    let config = SessionConfig {
        device_name: local_device_name(),
        security_mode,
        qr_secret,
        ..SessionConfig::default()
    };

    let app_for_tel = app.clone();
    let on_telemetry: Arc<dyn Fn(TelemetrySnapshot) + Send + Sync> = Arc::new(move |snap| {
        let _ = app_for_tel.emit("telemetry", snap);
    });

    let app_for_done = app.clone();
    let ctrl_for_err = controller.clone();
    tauri::async_runtime::spawn(async move {
        let res = RailPipeSender::send_files(
            primary_pipe,
            extra_pipes,
            specs,
            config,
            controller,
            Some(on_telemetry),
        )
        .await;
        match res {
            Ok(outcome) => {
                let dto = SessionOutcomeDto {
                    session_id_hex: hex::encode(outcome.session_id),
                    total_files: outcome.total_files,
                    total_bytes: outcome.total_bytes,
                    wire_bytes_sent: outcome.wire_bytes_sent,
                    effective_bytes_transferred: outcome.effective_bytes_transferred,
                    bytes_saved_compression: outcome.bytes_saved_compression,
                    bytes_saved_delta: outcome.bytes_saved_delta,
                    bytes_saved_dedup: outcome.bytes_saved_dedup,
                    dedup_skipped_files: outcome.dedup_skipped_files,
                    elapsed_ms: outcome.elapsed_ms,
                    combined_wire_bps: outcome.combined_wire_bps,
                    effective_bps: outcome.effective_bps,
                    tail_race_wins: outcome.tail_race_wins,
                    duplicates_discarded: outcome.duplicates_discarded,
                    failover_requeues: outcome.failover_requeues,
                };
                let _ = app_for_done.emit("transfer://outcome", dto);
            }
            Err(e) => {
                let msg = e.to_string();
                let mut snap = ctrl_for_err.snapshot();
                if snap.state != TransferState::Cancelled {
                    snap.state = TransferState::Failed;
                    snap.error_message = Some(msg.clone());
                }
                let _ = app_for_done.emit("telemetry", snap);
                let _ = app_for_done.emit("transfer://error", msg);
            }
        }
    });

    Ok(SendStartDto {
        started: true,
        file_count,
        total_bytes,
        active_pipes: active_pipe_labels,
        notice: if notices.is_empty() {
            None
        } else {
            Some(notices.join(" | "))
        },
    })
}

#[tauri::command]
async fn attach_usb_pipe(adb_local_port: u16, state: State<'_, AppState>) -> Result<u64, String> {
    let controller = state.controller.lock().clone();
    let addr = SocketAddr::from(([127, 0, 0, 1], adb_local_port));
    let pid = state.next_pipe_id.fetch_add(1, Ordering::Relaxed);
    let label = format!("USB ADB (:{adb_local_port})");
    let transport = connect_tcp_with_timeout(
        addr,
        pid,
        PipeKind::UsbAdb,
        label,
        Duration::from_secs(4),
    )
    .await?;
    controller
        .attach_sender_pipe(Arc::new(transport))
        .await
        .map_err(|e| format!("Failed to attach USB pipe: {e}"))
}

#[tauri::command]
fn pause_transfer(state: State<'_, AppState>) -> TelemetrySnapshot {
    let ctrl = state.controller.lock().clone();
    ctrl.pause();
    ctrl.snapshot()
}

#[tauri::command]
fn resume_transfer(state: State<'_, AppState>) -> TelemetrySnapshot {
    let ctrl = state.controller.lock().clone();
    ctrl.resume();
    ctrl.snapshot()
}

#[tauri::command]
fn cancel_transfer(state: State<'_, AppState>) -> TelemetrySnapshot {
    let ctrl = state.controller.lock().clone();
    ctrl.cancel();
    ctrl.snapshot()
}

#[tauri::command]
fn get_telemetry(state: State<'_, AppState>) -> TelemetrySnapshot {
    state.controller.lock().snapshot()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app_state = AppState::default();
    let watcher = app_state.adb_watcher.clone();
    let forwards = app_state.adb_forwards.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app_state)
        .setup(move |app| {
            let handle = app.handle().clone();
            let watcher = watcher.clone();
            let forwards = forwards.clone();
            tauri::async_runtime::spawn(async move {
                let mut rx = watcher.spawn_watcher(Duration::from_secs(2));
                while let Some(evt) = rx.recv().await {
                    match evt {
                        AdbEvent::Attached(fwd) => {
                            let dto: AdbForwardDto = fwd.clone().into();
                            forwards.lock().insert(fwd.serial.clone(), fwd);
                            let _ = handle.emit("adb://attached", dto);
                        }
                        AdbEvent::Detached(serial) => {
                            forwards.lock().remove(&serial);
                            let _ = handle.emit(
                                "adb://detached",
                                DetachedPayload { serial },
                            );
                        }
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_adb_devices,
            setup_adb_forward,
            scan_lan_peers,
            parse_pairing_qr,
            join_direct_ap,
            inspect_paths,
            send_files,
            attach_usb_pipe,
            pause_transfer,
            resume_transfer,
            cancel_transfer,
            get_telemetry
        ])
        .run(tauri::generate_context!())
        .expect("error while running RailPipe desktop application");
}

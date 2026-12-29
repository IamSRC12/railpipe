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
    normalize_pairing_code, DEFAULT_TCP_PORT, Frame, LANE_A_MAX_FILE_BYTES, LaneKind, MsgType,
    PairingInfo, PipeKind, SecurityMode, TelemetrySnapshot, TransferState,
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
    pub pairing_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PingPeerDto {
    pub reachable: bool,
    pub wifi_ok: bool,
    pub usb_ok: bool,
    pub rtt_ms: Option<f64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PipeSpeedDto {
    pub label: String,
    pub pipe_kind: PipeKind,
    pub mb_per_sec: f64,
    pub elapsed_ms: u64,
    pub bytes_transferred: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeedTestReportDto {
    pub pipes: Vec<PipeSpeedDto>,
    pub combined_mb_per_sec: f64,
    pub est_1gb_sec: f64,
    pub est_5gb_sec: f64,
    pub est_10gb_sec: f64,
    pub detected_link_summary: String,
    pub recommendation: String,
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
    last_speed_test_bps: Arc<Mutex<Option<f64>>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            controller: Arc::new(Mutex::new(SessionController::new())),
            next_pipe_id: AtomicU64::new(1),
            adb_forwards: Arc::new(Mutex::new(HashMap::new())),
            adb_watcher: Arc::new(AdbWatcher::new(DEFAULT_TCP_PORT, 47300)),
            last_speed_test_bps: Arc::new(Mutex::new(None)),
        }
    }
}

fn extract_pairing_code(hint: &Option<String>) -> Option<String> {
    let raw = hint.as_deref()?;
    let trimmed = raw.strip_prefix("CODE:").unwrap_or(raw);
    let digits = normalize_pairing_code(trimmed);
    if digits.len() == 6 {
        Some(format!("{}-{}", &digits[0..3], &digits[3..6]))
    } else {
        None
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
        .map(|p| {
            let pairing_code = extract_pairing_code(&p.beacon.session_hint);
            DiscoveredPeerDto {
                ip: p.addr.to_string(),
                port: p.beacon.tcp_port,
                device_name: p.beacon.device_name,
                device_os: p.beacon.device_os,
                pipe_kind: p.beacon.pipe_kind,
                security_mode: p.beacon.security_mode,
                session_hint: p.beacon.session_hint,
                pairing_code,
            }
        })
        .collect())
}

#[tauri::command]
async fn connect_by_pairing_code(
    code: String,
    timeout_ms: Option<u64>,
) -> Result<DiscoveredPeerDto, String> {
    let normalized = normalize_pairing_code(&code);
    if normalized.len() != 6 {
        return Err("Enter a 6-digit pairing code (for example, 482-917).".into());
    }
    let formatted = format!("{}-{}", &normalized[0..3], &normalized[3..6]);
    let timeout = Duration::from_millis(timeout_ms.unwrap_or(3000).clamp(1000, 8000));
    let peers = DiscoveryService::scan_peers(timeout, None)
        .await
        .map_err(|e| e.to_string())?;

    for p in peers {
        let pcode = extract_pairing_code(&p.beacon.session_hint);
        if pcode.as_deref() == Some(formatted.as_str()) {
            return Ok(DiscoveredPeerDto {
                ip: p.addr.to_string(),
                port: p.beacon.tcp_port,
                device_name: p.beacon.device_name,
                device_os: p.beacon.device_os,
                pipe_kind: p.beacon.pipe_kind,
                security_mode: p.beacon.security_mode,
                session_hint: p.beacon.session_hint,
                pairing_code: pcode,
            });
        }
    }
    Err(format!(
        "No nearby RailPipe device matched code {formatted}. Make sure Receive/Host is started on your Android device on the same Wi-Fi."
    ))
}

async fn probe_single_ping(addr: SocketAddr, pipe_kind: PipeKind) -> Option<f64> {
    let started = std::time::Instant::now();
    let t = connect_tcp_with_timeout(
        addr,
        9000,
        pipe_kind,
        "ping".into(),
        Duration::from_millis(1800),
    )
    .await
    .ok()?;
    let _ = t
        .send_frame(&Frame::new(MsgType::Ping, 0, 0, b"rp-ping".to_vec()))
        .await;
    let _ = tokio::time::timeout(Duration::from_millis(1200), t.recv_frame()).await;
    let rtt = started.elapsed().as_secs_f64() * 1000.0;
    let _ = t.close().await;
    Some(rtt)
}

#[tauri::command]
async fn ping_peer(
    host_ip: String,
    port: u16,
    adb_local_port: Option<u16>,
) -> Result<PingPeerDto, String> {
    let mut wifi_ok = false;
    let mut usb_ok = false;
    let mut best_rtt: Option<f64> = None;

    let trimmed = host_ip.trim();
    if !trimmed.is_empty() {
        if let Ok(ip) = trimmed.parse::<IpAddr>() {
            let p = if port == 0 { DEFAULT_TCP_PORT } else { port };
            if let Some(rtt) = probe_single_ping(SocketAddr::new(ip, p), PipeKind::Wifi5).await {
                wifi_ok = true;
                best_rtt = Some(rtt);
            }
        }
    }
    if let Some(lp) = adb_local_port {
        if let Some(rtt) =
            probe_single_ping(SocketAddr::from(([127, 0, 0, 1], lp)), PipeKind::UsbAdb).await
        {
            usb_ok = true;
            best_rtt = Some(best_rtt.map_or(rtt, |prev| prev.min(rtt)));
        }
    }
    let reachable = wifi_ok || usb_ok;
    let message = match (wifi_ok, usb_ok) {
        (true, true) => "Connected over Wi-Fi + USB (Bonded Ready)".into(),
        (true, false) => "Connected over Wi-Fi".into(),
        (false, true) => "Connected over USB (ADB)".into(),
        (false, false) => "Device not reachable yet — open Receive/Host on Android".into(),
    };
    Ok(PingPeerDto {
        reachable,
        wifi_ok,
        usb_ok,
        rtt_ms: best_rtt,
        message,
    })
}

#[tauri::command]
async fn run_speed_test(
    host_ip: String,
    port: u16,
    adb_local_port: Option<u16>,
    wifi_pipe_kind: Option<PipeKind>,
    duration_ms: Option<u64>,
    state: State<'_, AppState>,
) -> Result<SpeedTestReportDto, String> {
    let dur = duration_ms.unwrap_or(2500).clamp(1000, 6000);
    let mut pipes_out: Vec<PipeSpeedDto> = Vec::new();
    let trimmed = host_ip.trim();
    let wifi_addr = if !trimmed.is_empty() {
        trimmed
            .parse::<IpAddr>()
            .ok()
            .map(|ip| SocketAddr::new(ip, if port == 0 { DEFAULT_TCP_PORT } else { port }))
    } else {
        None
    };
    let usb_addr = adb_local_port.map(|lp| SocketAddr::from(([127, 0, 0, 1], lp)));
    let wkind = wifi_pipe_kind.unwrap_or(PipeKind::Wifi5);

    let mut wifi_mbs: Option<f64> = None;
    let mut usb_mbs: Option<f64> = None;

    if let Some(addr) = wifi_addr {
        if let Ok(t) = connect_tcp_with_timeout(
            addr,
            9101,
            wkind,
            wkind.display_name().into(),
            Duration::from_secs(3),
        )
        .await
        {
            if let Ok(res) = RailPipeSender::run_pipe_speed_test(Arc::new(t), dur).await {
                let mbs = res.wire_bps / (1024.0 * 1024.0);
                wifi_mbs = Some(mbs);
                pipes_out.push(PipeSpeedDto {
                    label: wkind.display_name().into(),
                    pipe_kind: wkind,
                    mb_per_sec: mbs,
                    elapsed_ms: res.elapsed_ms,
                    bytes_transferred: res.bytes_received,
                });
            }
        }
    }

    if let Some(addr) = usb_addr {
        if let Ok(t) = connect_tcp_with_timeout(
            addr,
            9102,
            PipeKind::UsbAdb,
            "USB (ADB)".into(),
            Duration::from_secs(3),
        )
        .await
        {
            if let Ok(res) = RailPipeSender::run_pipe_speed_test(Arc::new(t), dur).await {
                let mbs = res.wire_bps / (1024.0 * 1024.0);
                usb_mbs = Some(mbs);
                pipes_out.push(PipeSpeedDto {
                    label: "USB (ADB)".into(),
                    pipe_kind: PipeKind::UsbAdb,
                    mb_per_sec: mbs,
                    elapsed_ms: res.elapsed_ms,
                    bytes_transferred: res.bytes_received,
                });
            }
        }
    }

    if pipes_out.is_empty() {
        return Err(
            "Could not reach any active pipe for Speed Test. Connect to a hosting Android device first (and make sure the updated APK is installed)."
                .into(),
        );
    }

    // If both Wi-Fi and USB responded, run a real concurrent bonded burst to measure true combined speed
    let combined_mb_per_sec = if let (Some(wa), Some(ua), true, true) =
        (wifi_addr, usb_addr, wifi_mbs.is_some(), usb_mbs.is_some())
    {
        let t1 = connect_tcp_with_timeout(wa, 9103, wkind, "Wi-Fi".into(), Duration::from_secs(3))
            .await;
        let t2 = connect_tcp_with_timeout(
            ua,
            9104,
            PipeKind::UsbAdb,
            "USB".into(),
            Duration::from_secs(3),
        )
        .await;
        if let (Ok(wt), Ok(ut)) = (t1, t2) {
            let (r1, r2) = tokio::join!(
                RailPipeSender::run_pipe_speed_test(Arc::new(wt), dur),
                RailPipeSender::run_pipe_speed_test(Arc::new(ut), dur),
            );
            let b1 = r1.map(|r| r.wire_bps / (1024.0 * 1024.0)).unwrap_or(0.0);
            let b2 = r2.map(|r| r.wire_bps / (1024.0 * 1024.0)).unwrap_or(0.0);
            if b1 + b2 > 0.0 {
                b1 + b2
            } else {
                pipes_out.iter().map(|p| p.mb_per_sec).sum()
            }
        } else {
            pipes_out.iter().map(|p| p.mb_per_sec).sum()
        }
    } else {
        pipes_out.iter().map(|p| p.mb_per_sec).sum()
    };

    let safe_mbs = combined_mb_per_sec.max(0.1);
    // Persist measured throughput so Lane A compression codec (Zstd vs LZ4) adapts to real link speed
    *state.last_speed_test_bps.lock() = Some(combined_mb_per_sec * 1024.0 * 1024.0);
    let est_1gb_sec = 1024.0 / safe_mbs;
    let est_5gb_sec = (5.0 * 1024.0) / safe_mbs;
    let est_10gb_sec = (10.0 * 1024.0) / safe_mbs;

    let detected_link_summary = match (wifi_mbs, usb_mbs) {
        (Some(w), Some(u)) => {
            let w_class = if w >= 55.0 {
                "5 GHz Wi-Fi"
            } else {
                "2.4 GHz / Congested Wi-Fi"
            };
            let u_class = if u >= 80.0 { "USB 3.x" } else { "USB 2.0" };
            format!("{w_class} + {u_class} Bonded")
        }
        (Some(w), None) => {
            if w >= 55.0 {
                "5 GHz Wi-Fi (Wireless Only)".into()
            } else {
                "2.4 GHz / Congested Wi-Fi (Wireless Only)".into()
            }
        }
        (None, Some(u)) => {
            if u >= 80.0 {
                "USB 3.x Wired (ADB)".into()
            } else {
                "USB 2.0 Wired (ADB)".into()
            }
        }
        (None, None) => "Unknown".into(),
    };

    let recommendation = match (wifi_mbs, usb_mbs) {
        (Some(w), None) if w < 30.0 => {
            "Tip: Your Wi-Fi looks like 2.4 GHz. Plug in a USB cable to bond speeds (2x-4x faster) or switch Android Host to Direct 5 GHz AP.".into()
        }
        (Some(_), None) => {
            "Fast wireless link! Plugging in a USB cable will still bond extra speed and add cable failover.".into()
        }
        (None, Some(u)) if u < 60.0 => {
            "Running on USB 2.0. Connect both devices to Wi-Fi too so RailPipe can bond Wi-Fi + USB simultaneously.".into()
        }
        (Some(_), Some(_)) => {
            "Multi-path bonding active! Large videos will split across Wi-Fi + USB automatically, and code/backups get extra Zstd/LZ4 compression.".into()
        }
        _ => "Connection tested and ready for transfer.".into(),
    };

    Ok(SpeedTestReportDto {
        pipes: pipes_out,
        combined_mb_per_sec,
        est_1gb_sec,
        est_5gb_sec,
        est_10gb_sec,
        detected_link_summary,
        recommendation,
    })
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
            "Connect to a nearby Android device or plug in USB first.".to_string()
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
        estimated_link_bps: *state.last_speed_test_bps.lock(),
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
    let cleanup_watcher = app_state.adb_watcher.clone();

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
                            let _ = handle.emit("adb://detached", DetachedPayload { serial });
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(move |_window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let w = cleanup_watcher.clone();
                tauri::async_runtime::spawn(async move {
                    w.remove_all_forwards().await;
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_adb_devices,
            setup_adb_forward,
            scan_lan_peers,
            connect_by_pairing_code,
            ping_peer,
            run_speed_test,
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

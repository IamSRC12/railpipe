use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::{mpsc, Mutex};

use railpipe_proto::DEFAULT_TCP_PORT;

use crate::error::{RailPipeError, Result};

/// Create an `adb` Command configured with `CREATE_NO_WINDOW` on Windows
/// so background polling never flashes a console window.
fn adb_command() -> Command {
#[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
    let mut cmd = Command::new("adb");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Query the local ADB daemon (`127.0.0.1:5037`) directly over TCP without spawning any subprocess.
async fn query_adb_daemon_devices() -> Option<String> {
    let mut stream = tokio::time::timeout(
        Duration::from_millis(600),
        TcpStream::connect("127.0.0.1:5037"),
    )
    .await
    .ok()?
    .ok()?;

    // ADB wire protocol: 4-hex-char length + "host:devices-l" (14 = 0x000e)
    stream.write_all(b"000ehost:devices-l").await.ok()?;
    let mut status = [0u8; 4];
    stream.read_exact(&mut status).await.ok()?;
    if &status != b"OKAY" {
        return None;
    }
    let mut len_hex = [0u8; 4];
    stream.read_exact(&mut len_hex).await.ok()?;
    let len_str = std::str::from_utf8(&len_hex).ok()?;
    let payload_len = usize::from_str_radix(len_str, 16).ok()?;
    if payload_len > 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; payload_len];
    if payload_len > 0 {
        stream.read_exact(&mut buf).await.ok()?;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// A USB-attached Android device detected via ADB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDevice {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
}

/// Active `adb forward tcp:<local_port> tcp:<device_port>` tunnel.
#[derive(Debug, Clone)]
pub struct AdbForward {
    pub serial: String,
    pub local_port: u16,
    pub device_port: u16,
}

impl AdbForward {
    pub fn local_addr(&self) -> std::net::SocketAddr {
        std::net::SocketAddr::from(([127, 0, 0, 1], self.local_port))
    }

    pub async fn remove(&self) -> Result<()> {
        let output = adb_command()
            .args([
                "-s",
                &self.serial,
                "forward",
                "--remove",
                &format!("tcp:{}", self.local_port),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| RailPipeError::Adb(format!("failed to invoke adb: {e}")))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(RailPipeError::Adb(format!(
                "adb forward --remove failed: {err}"
            )));
        }
        Ok(())
    }
}

/// Hot-plug event emitted by `AdbWatcher`.
#[derive(Debug, Clone)]
pub enum AdbEvent {
    Attached(AdbForward),
    Detached(String),
}

/// Embedded ADB multi-stream forwarder & silent USB hot-plug watcher.
pub struct AdbWatcher {
    device_port: u16,
    base_local_port: u16,
    active: Arc<Mutex<HashMap<String, AdbForward>>>,
}

impl Default for AdbWatcher {
    fn default() -> Self {
        Self::new(DEFAULT_TCP_PORT, 47300)
    }
}

impl AdbWatcher {
    pub fn new(device_port: u16, base_local_port: u16) -> Self {
        Self {
            device_port,
            base_local_port,
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Return currently attached ADB devices.
    /// Uses direct TCP to `127.0.0.1:5037` first (zero subprocesses, zero window flashes),
    /// falling back to hidden `adb devices -l` only if the daemon is not running yet.
    pub async fn list_devices() -> Result<Vec<AdbDevice>> {
        if let Some(text) = query_adb_daemon_devices().await {
            return Ok(parse_adb_devices_output(&text));
        }
        let output = adb_command()
            .args(["devices", "-l"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| RailPipeError::Adb(format!("adb not available: {e}")))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(RailPipeError::Adb(format!("adb devices failed: {err}")));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        Ok(parse_adb_devices_output(&text))
    }

    /// Create an `adb -s <serial> forward tcp:<local> tcp:<device>` tunnel.
    pub async fn setup_forward(&self, serial: &str, local_port: u16) -> Result<AdbForward> {
        let output = adb_command()
            .args([
                "-s",
                serial,
                "forward",
                &format!("tcp:{local_port}"),
                &format!("tcp:{}", self.device_port),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| RailPipeError::Adb(format!("failed to run adb forward: {e}")))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(RailPipeError::Adb(format!(
                "adb forward failed for {serial}: {err}"
            )));
        }
        let fwd = AdbForward {
            serial: serial.to_string(),
            local_port,
            device_port: self.device_port,
        };
        self.active
            .lock()
            .await
            .insert(serial.to_string(), fwd.clone());
        Ok(fwd)
    }

    /// Remove all tracked ADB port forwards cleanly (e.g., on app shutdown).
    pub async fn remove_all_forwards(&self) {
        let all: Vec<AdbForward> = self.active.lock().await.drain().map(|(_, f)| f).collect();
        for fwd in all {
            let _ = fwd.remove().await;
        }
    }

    /// Start background polling for USB hot-plug attach/detach events (completely silent on Windows).
    pub fn spawn_watcher(&self, poll_interval: Duration) -> mpsc::UnboundedReceiver<AdbEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        let active = self.active.clone();
        let device_port = self.device_port;
        let base_local_port = self.base_local_port;

        tokio::spawn(async move {
            let mut next_port = base_local_port;
            loop {
                if let Ok(devices) = Self::list_devices().await {
                    let online: Vec<String> = devices
                        .into_iter()
                        .filter(|d| d.state == "device")
                        .map(|d| d.serial)
                        .collect();

                    // Detect newly attached devices
                    for serial in &online {
                        let already = active.lock().await.contains_key(serial);
                        if !already {
                            let local_port = next_port;
                            next_port = next_port.wrapping_add(1).max(base_local_port);
                            let res = adb_command()
                                .args([
                                    "-s",
                                    serial,
                                    "forward",
                                    &format!("tcp:{local_port}"),
                                    &format!("tcp:{device_port}"),
                                ])
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status()
                                .await;
                            if matches!(res, Ok(s) if s.success()) {
                                let fwd = AdbForward {
                                    serial: serial.clone(),
                                    local_port,
                                    device_port,
                                };
                                active.lock().await.insert(serial.clone(), fwd.clone());
                                if tx.send(AdbEvent::Attached(fwd)).is_err() {
                                    return;
                                }
                            }
                        }
                    }

                    // Detect detached devices
                    let detached: Vec<String> = {
                        let map = active.lock().await;
                        map.keys()
                            .filter(|s| !online.contains(s))
                            .cloned()
                            .collect()
                    };
                    for serial in detached {
                        if let Some(fwd) = active.lock().await.remove(&serial) {
                            let _ = fwd.remove().await;
                            if tx.send(AdbEvent::Detached(serial)).is_err() {
                                return;
                            }
                        }
                    }
                }
                if tx.is_closed() {
                    return;
                }
                tokio::time::sleep(poll_interval).await;
            }
        });
        rx
    }
}

pub fn parse_adb_devices_output(text: &str) -> Vec<AdbDevice> {
    let mut devices = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("List of devices")
            || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(state) = parts.next() else { continue };
        let model = parts
            .find_map(|tok| tok.strip_prefix("model:"))
            .map(|m| m.to_string());
        devices.push(AdbDevice {
            serial: serial.to_string(),
            state: state.to_string(),
            model,
        });
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_l_output() {
        let sample = "\
* daemon not running; starting now at tcp:5037
* daemon started successfully
List of devices attached
R5CW30ABCDE            device product:dm3qxxx model:SM_S918B device:dm3q transport_id:1
emulator-5554          offline transport_id:2
";
        let devs = parse_adb_devices_output(sample);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].serial, "R5CW30ABCDE");
        assert_eq!(devs[0].state, "device");
        assert_eq!(devs[0].model.as_deref(), Some("SM_S918B"));
        assert_eq!(devs[1].state, "offline");
    }

    #[test]
    fn parses_daemon_socket_devices_output() {
        let sample = "R5CW30ABCDE            device model:Pixel_9 transport_id:1\n";
        let devs = parse_adb_devices_output(sample);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].serial, "R5CW30ABCDE");
        assert_eq!(devs[0].model.as_deref(), Some("Pixel_9"));
    }
}

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::net::UdpSocket;

use railpipe_proto::{DEFAULT_DISCOVERY_PORT, DiscoveryBeacon, PROTOCOL_VERSION, PipeKind, SecurityMode};

use crate::error::Result;

/// A peer discovered over UDP LAN broadcast beacons.
#[derive(Debug, Clone)]
pub struct DiscoveredPeer {
    pub addr: IpAddr,
    pub beacon: DiscoveryBeacon,
}

/// UDP LAN beacon discovery service (zero-cloud local network peer discovery).
pub struct DiscoveryService;

impl DiscoveryService {
    /// Broadcast a single discovery beacon to `255.255.255.255:<port>`.
    pub async fn broadcast_beacon(
        device_name: &str,
        tcp_port: u16,
        pipe_kind: PipeKind,
        security_mode: SecurityMode,
        session_hint: Option<String>,
        discovery_port: Option<u16>,
    ) -> Result<()> {
        let port = discovery_port.unwrap_or(DEFAULT_DISCOVERY_PORT);
        let socket = UdpSocket::bind("0.0.0.0:0").await?;
        socket.set_broadcast(true)?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let beacon = DiscoveryBeacon {
            protocol_version: PROTOCOL_VERSION,
            device_name: device_name.to_string(),
            device_os: std::env::consts::OS.to_string(),
            tcp_port,
            pipe_kind,
            security_mode,
            session_hint,
            timestamp_ms: ts,
        };
        let payload = serde_json::to_vec(&beacon)?;
        let target = SocketAddr::from(([255, 255, 255, 255], port));
        let _ = socket.send_to(&payload, target).await?;
        Ok(())
    }

    /// Listen on UDP `0.0.0.0:<port>` for peers for `timeout` duration.
    pub async fn scan_peers(timeout: Duration, discovery_port: Option<u16>) -> Result<Vec<DiscoveredPeer>> {
        let port = discovery_port.unwrap_or(DEFAULT_DISCOVERY_PORT);
        let socket = UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], port))).await?;
        let mut peers = Vec::new();
        let mut buf = vec![0u8; 4096];
        let deadline = tokio::time::Instant::now() + timeout;

        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, socket.recv_from(&mut buf)).await {
                Ok(Ok((n, src))) => {
                    if let Ok(beacon) = serde_json::from_slice::<DiscoveryBeacon>(&buf[..n]) {
                        if beacon.protocol_version == PROTOCOL_VERSION
                            && !peers.iter().any(|p: &DiscoveredPeer| {
                                p.addr == src.ip() && p.beacon.tcp_port == beacon.tcp_port
                            })
                        {
                            peers.push(DiscoveredPeer {
                                addr: src.ip(),
                                beacon,
                            });
                        }
                    }
                }
                Ok(Err(_)) | Err(_) => break,
            }
        }
        Ok(peers)
    }
}

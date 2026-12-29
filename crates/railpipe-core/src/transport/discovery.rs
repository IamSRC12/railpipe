use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;

use railpipe_proto::{
    DiscoveryBeacon, PipeKind, SecurityMode, DEFAULT_DISCOVERY_PORT, PROTOCOL_VERSION,
};

use crate::error::Result;

/// A peer discovered over UDP LAN broadcast beacons.
#[derive(Debug, Clone)]
pub struct DiscoveredPeer {
    pub addr: IpAddr,
    pub beacon: DiscoveryBeacon,
}

fn bind_reusable_udp(port: u16) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    sock.set_nonblocking(true)?;
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    sock.bind(&addr.into())?;
    UdpSocket::from_std(sock.into())
}

/// UDP LAN beacon discovery service (zero-cloud local network peer discovery).
pub struct DiscoveryService;

impl DiscoveryService {
    /// Broadcast a single discovery beacon to `255.255.255.255:<port>` (plus local interface subnet if determinable).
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

    /// Listen on UDP `0.0.0.0:<port>` (with SO_REUSEADDR) for peers for `timeout` duration.
    pub async fn scan_peers(
        timeout: Duration,
        discovery_port: Option<u16>,
    ) -> Result<Vec<DiscoveredPeer>> {
        let port = discovery_port.unwrap_or(DEFAULT_DISCOVERY_PORT);
        let socket = bind_reusable_udp(port)?;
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
                        if beacon.protocol_version == PROTOCOL_VERSION {
                            if let Some(existing) =
                                peers.iter_mut().find(|p: &&mut DiscoveredPeer| {
                                    p.addr == src.ip() && p.beacon.tcp_port == beacon.tcp_port
                                })
                            {
                                existing.beacon = beacon;
                            } else {
                                peers.push(DiscoveredPeer {
                                    addr: src.ip(),
                                    beacon,
                                });
                            }
                        }
                    }
                }
                Ok(Err(_)) | Err(_) => break,
            }
        }
        Ok(peers)
    }
}

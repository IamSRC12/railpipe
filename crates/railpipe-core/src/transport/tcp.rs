use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

use railpipe_proto::{
    frame::constant_time_eq, Frame, FrameError, PipeKind, DEFAULT_SOCKET_BUF_BYTES,
    FRAME_HEADER_LEN, FRAME_TRAILER_LEN,
};

use crate::error::{RailPipeError, Result};
use crate::transport::{MetricsTracker, PipeMetrics, Transport};

/// Raw TCP transport with tuned socket buffers (512 KiB–2 MiB), `TCP_NODELAY`,
/// and split read/write halves so ACKs never block chunk writes.
pub struct TcpTransport {
    pipe_id: u64,
    pipe_kind: PipeKind,
    label: String,
    peer_addr: SocketAddr,
    reader: Mutex<OwnedReadHalf>,
    writer: Mutex<OwnedWriteHalf>,
    metrics: Arc<MetricsTracker>,
    closed: AtomicBool,
}

impl TcpTransport {
    /// Wrap an already-connected `TcpStream`, tuning `SO_SNDBUF`, `SO_RCVBUF`, `TCP_NODELAY`, and keepalive.
    pub fn from_stream(
        stream: TcpStream,
        pipe_id: u64,
        pipe_kind: PipeKind,
        label: String,
        socket_buf_bytes: usize,
    ) -> Result<Self> {
        let clamped_buf = socket_buf_bytes.clamp(512 * 1024, 2 * 1024 * 1024);
        stream.set_nodelay(true)?;
        let sock_ref = SockRef::from(&stream);
        let _ = sock_ref.set_send_buffer_size(clamped_buf);
        let _ = sock_ref.set_recv_buffer_size(clamped_buf);
        let ka = TcpKeepalive::new().with_time(std::time::Duration::from_secs(10));
        let _ = sock_ref.set_tcp_keepalive(&ka);

        let peer_addr = stream.peer_addr()?;
        let (read_half, write_half) = stream.into_split();

        Ok(Self {
            pipe_id,
            pipe_kind,
            label,
            peer_addr,
            reader: Mutex::new(read_half),
            writer: Mutex::new(write_half),
            metrics: Arc::new(MetricsTracker::new()),
            closed: AtomicBool::new(false),
        })
    }

    /// Outbound TCP connector (Windows always calls this — zero firewall popup!).
    pub async fn connect(
        addr: SocketAddr,
        pipe_id: u64,
        pipe_kind: PipeKind,
        label: impl Into<String>,
    ) -> Result<Self> {
        let stream = TcpStream::connect(addr).await?;
        Self::from_stream(
            stream,
            pipe_id,
            pipe_kind,
            label.into(),
            DEFAULT_SOCKET_BUF_BYTES,
        )
    }

    pub fn peer_addr(&self) -> SocketAddr {
        self.peer_addr
    }

    pub fn metrics_tracker(&self) -> Arc<MetricsTracker> {
        self.metrics.clone()
    }
}

#[async_trait]
impl Transport for TcpTransport {
    fn pipe_id(&self) -> u64 {
        self.pipe_id
    }

    fn pipe_kind(&self) -> PipeKind {
        self.pipe_kind
    }

    fn pipe_label(&self) -> &str {
        &self.label
    }

    async fn send_frame(&self, frame: &Frame) -> Result<()> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(RailPipeError::PipeClosed(self.label.clone()));
        }
        let encoded = frame.encode()?;
        let start = Instant::now();
        let mut writer = self.writer.lock().await;
        if let Err(e) = writer.write_all(&encoded).await {
            self.metrics.record_error();
            self.metrics.set_connected(false);
            self.closed.store(true, Ordering::Relaxed);
            return Err(RailPipeError::Io(e));
        }
        let elapsed = start.elapsed().as_secs_f64();
        self.metrics.record_send(encoded.len(), elapsed);
        Ok(())
    }

    async fn recv_frame(&self) -> Result<Frame> {
        if self.closed.load(Ordering::Relaxed) {
            return Err(RailPipeError::PipeClosed(self.label.clone()));
        }
        let mut reader = self.reader.lock().await;
        let mut header = [0u8; FRAME_HEADER_LEN];
        if let Err(e) = reader.read_exact(&mut header).await {
            self.metrics.record_error();
            self.metrics.set_connected(false);
            self.closed.store(true, Ordering::Relaxed);
            return Err(RailPipeError::Io(e));
        }
        let (msg_type, flags, file_id, chunk_idx, payload_len) = Frame::decode_header(&header)?;
        let mut payload = vec![0u8; payload_len];
        if payload_len > 0 {
            if let Err(e) = reader.read_exact(&mut payload).await {
                self.metrics.record_error();
                self.metrics.set_connected(false);
                self.closed.store(true, Ordering::Relaxed);
                return Err(RailPipeError::Io(e));
            }
        }
        let mut tag = [0u8; FRAME_TRAILER_LEN];
        if let Err(e) = reader.read_exact(&mut tag).await {
            self.metrics.record_error();
            self.metrics.set_connected(false);
            self.closed.store(true, Ordering::Relaxed);
            return Err(RailPipeError::Io(e));
        }
        let expected_tag = Frame::compute_tag(&header, &payload);
        if !constant_time_eq(&expected_tag, &tag) {
            self.metrics.record_error();
            return Err(RailPipeError::Frame(FrameError::IntegrityMismatch {
                file_id,
                chunk_idx,
            }));
        }
        self.metrics
            .record_recv(FRAME_HEADER_LEN + payload_len + FRAME_TRAILER_LEN);
        Ok(Frame {
            msg_type,
            flags,
            file_id,
            chunk_idx,
            payload,
        })
    }

    fn pipe_metrics(&self) -> PipeMetrics {
        self.metrics.snapshot()
    }

    async fn close(&self) -> Result<()> {
        if !self.closed.swap(true, Ordering::SeqCst) {
            self.metrics.set_connected(false);
            let mut writer = self.writer.lock().await;
            let _ = writer.shutdown().await;
        }
        Ok(())
    }
}

/// TCP listener host used by Android (and local integration tests / benchmarks).
pub struct TcpListenerHost {
    listener: TcpListener,
    local_addr: SocketAddr,
}

impl TcpListenerHost {
    pub async fn bind(bind_addr: SocketAddr) -> Result<Self> {
        let listener = TcpListener::bind(bind_addr).await?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub async fn accept(
        &self,
        pipe_id: u64,
        pipe_kind: PipeKind,
        label: impl Into<String>,
    ) -> Result<TcpTransport> {
        let (stream, _) = self.listener.accept().await?;
        TcpTransport::from_stream(
            stream,
            pipe_id,
            pipe_kind,
            label.into(),
            DEFAULT_SOCKET_BUF_BYTES,
        )
    }
}

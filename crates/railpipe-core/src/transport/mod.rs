pub mod adb;
pub mod discovery;
pub mod tcp;

use async_trait::async_trait;
use parking_lot::Mutex;
use railpipe_proto::{Frame, PipeKind};

use crate::error::Result;

/// Live EWMA throughput & RTT telemetry tracked per Transport pipe.
#[derive(Debug, Clone, Default)]
pub struct PipeMetrics {
    pub wire_bps: f64,
    pub rtt_ms: f64,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    pub frames_sent: u64,
    pub frames_recv: u64,
    pub errors: u64,
    pub connected: bool,
}

/// Helper for computing EWMA throughput & RTT inside any Transport implementation.
pub struct MetricsTracker {
    inner: Mutex<PipeMetrics>,
}

impl MetricsTracker {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(PipeMetrics {
                connected: true,
                rtt_ms: 8.0,
                ..Default::default()
            }),
        }
    }

    pub fn record_send(&self, wire_bytes: usize, duration_secs: f64) {
        let mut m = self.inner.lock();
        m.bytes_sent += wire_bytes as u64;
        m.frames_sent += 1;
        if duration_secs > 0.000_05 {
            let inst_bps = wire_bytes as f64 / duration_secs;
            if m.wire_bps <= 0.0 {
                m.wire_bps = inst_bps;
            } else {
                m.wire_bps = m.wire_bps * 0.75 + inst_bps * 0.25;
            }
        }
    }

    pub fn record_throughput_sample(&self, bps: f64) {
        let mut m = self.inner.lock();
        if bps > 0.0 {
            if m.wire_bps <= 0.0 {
                m.wire_bps = bps;
            } else {
                m.wire_bps = m.wire_bps * 0.7 + bps * 0.3;
            }
        }
    }

    pub fn record_recv(&self, wire_bytes: usize) {
        let mut m = self.inner.lock();
        m.bytes_recv += wire_bytes as u64;
        m.frames_recv += 1;
    }

    pub fn record_rtt_ms(&self, rtt_ms: f64) {
        let mut m = self.inner.lock();
        if rtt_ms >= 0.0 {
            m.rtt_ms = m.rtt_ms * 0.75 + rtt_ms * 0.25;
        }
    }

    pub fn record_error(&self) {
        let mut m = self.inner.lock();
        m.errors += 1;
    }

    pub fn set_connected(&self, connected: bool) {
        self.inner.lock().connected = connected;
    }

    pub fn snapshot(&self) -> PipeMetrics {
        self.inner.lock().clone()
    }
}

impl Default for MetricsTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Pluggable Transport trait.
/// v2 transports (USB Tethering, Multi-NIC Ethernet, Wi-Fi Aware) plug in here without changing the scheduler.
#[async_trait]
pub trait Transport: Send + Sync {
    fn pipe_id(&self) -> u64;
    fn pipe_kind(&self) -> PipeKind;
    fn pipe_label(&self) -> &str;
    async fn send_frame(&self, frame: &Frame) -> Result<()>;
    async fn recv_frame(&self) -> Result<Frame>;
    fn pipe_metrics(&self) -> PipeMetrics;
    async fn close(&self) -> Result<()>;
}

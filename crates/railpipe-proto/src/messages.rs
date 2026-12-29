use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecurityMode {
    /// Direct AP mode: WPA2/WPA3 link + 256-bit QR secret; app-layer encryption OFF by default.
    DirectApNoEncrypt,
    /// Direct AP mode with explicit user toggle enabling ChaCha20-Poly1305.
    DirectApEncrypted,
    /// Shared LAN mode: automatically defaults to X25519 + ChaCha20-Poly1305.
    SharedLanEncrypted,
}

impl SecurityMode {
    #[inline]
    pub fn encrypts_payload(self) -> bool {
        !matches!(self, Self::DirectApNoEncrypt)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum PipeKind {
    Wifi24 = 1,
    Wifi5 = 2,
    UsbAdb = 3,
    Usb3 = 4,
    Ethernet = 5,
    LoopbackSim = 6,
}

impl PipeKind {
    /// Adaptive in-flight chunk window bounds `(min, initial, max)` per Plexo spec.
    pub fn window_bounds(self) -> (usize, usize, usize) {
        match self {
            Self::Wifi24 => (2, 3, 4),
            Self::Wifi5 | Self::UsbAdb => (8, 10, 16),
            Self::Usb3 | Self::Ethernet => (16, 20, 32),
            Self::LoopbackSim => (4, 8, 16),
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Wifi24 => "Wi-Fi 2.4 GHz",
            Self::Wifi5 => "Wi-Fi 5 GHz",
            Self::UsbAdb => "USB (ADB)",
            Self::Usb3 => "USB 3.x",
            Self::Ethernet => "Ethernet",
            Self::LoopbackSim => "Loopback",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaneKind {
    /// Small & compressible (< 4 MiB or low entropy): 4 MiB super-blocks + FastCDC + LZ4/Zstd
    LaneA,
    /// Large incompressible (>= 4 MiB, high entropy): bypass compression, uniform 1 MiB chunks
    LaneB,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompressionCodec {
    None,
    Lz4,
    Zstd(i32),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeHello {
    pub protocol_version: u16,
    pub device_name: String,
    pub requested_security: SecurityMode,
    pub pipe_kind: PipeKind,
    pub x25519_pubkey: [u8; 32],
    pub nonce: [u8; 16],
    /// Optional 16-byte session ID if reconnecting/resuming
    pub session_id: Option<[u8; 16]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeAck {
    pub protocol_version: u16,
    pub device_name: String,
    pub session_id: [u8; 16],
    pub negotiated_security: SecurityMode,
    pub x25519_pubkey: [u8; 32],
    pub nonce: [u8; 16],
    pub assigned_pipe_id: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachPipeMsg {
    pub session_id: [u8; 16],
    pub pipe_kind: PipeKind,
    pub pipe_label: String,
    /// HMAC-SHA256(attach_secret, session_id || pipe_kind_byte)
    pub hmac_proof: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachPipeAck {
    pub accepted: bool,
    pub assigned_pipe_id: u64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub file_id: u32,
    /// Normalized forward-slash relative path
    pub rel_path: String,
    pub size: u64,
    pub modified_ms: i64,
    pub blake3_hash: [u8; 32],
    pub lane: LaneKind,
    pub chunk_size: u32,
    pub chunk_count: u32,
    pub entropy_bits_per_byte: f32,
    pub is_apk_bundle: bool,
    pub superblock_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperBlockEntry {
    pub superblock_id: u32,
    pub file_ids: Vec<u32>,
    pub raw_size: u32,
    pub blake3_hash: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferManifest {
    pub session_id: [u8; 16],
    pub files: Vec<FileEntry>,
    pub superblocks: Vec<SuperBlockEntry>,
    pub total_bytes: u64,
    pub total_chunks: u32,
    pub security_mode: SecurityMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileResumeState {
    pub file_id: u32,
    pub completed_chunks: Vec<u32>,
    pub total_chunks: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestAck {
    pub accepted_file_ids: Vec<u32>,
    /// Files skipped cleanly with 0 bytes transferred (identical BLAKE3)
    pub skipped_dedup_file_ids: Vec<u32>,
    /// Existing files eligible for FastCDC delta pre-pass
    pub delta_candidate_file_ids: Vec<u32>,
    /// Per-file resume progress loaded from .part.meta sidecars
    pub resume_states: Vec<FileResumeState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkAckMsg {
    pub file_id: u32,
    pub chunk_idx: u32,
    pub bytes_written: u32,
    pub wire_bytes: u32,
    pub dup_discarded: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRejectMsg {
    pub file_id: u32,
    pub chunk_idx: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeltaBasisEntry {
    pub offset: u64,
    pub len: u32,
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeltaRequestMsg {
    pub file_id: u32,
    pub basis_size: u64,
    pub chunks: Vec<DeltaBasisEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorMsg {
    pub code: u32,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveryBeacon {
    pub protocol_version: u16,
    pub device_name: String,
    pub device_os: String,
    pub tcp_port: u16,
    pub pipe_kind: PipeKind,
    pub security_mode: SecurityMode,
    pub session_hint: Option<String>,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferState {
    Idle,
    Discovering,
    Pairing,
    Connecting,
    Transferring,
    Paused,
    Verifying,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PipeTelemetry {
    pub pipe_id: u64,
    pub pipe_kind: PipeKind,
    pub label: String,
    pub wire_bps: f64,
    pub rtt_ms: f64,
    pub inflight_chunks: usize,
    pub window_size: usize,
    pub bytes_sent: u64,
    pub chunks_completed: u64,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileProgress {
    pub file_id: u32,
    pub rel_path: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub lane: LaneKind,
    pub completed: bool,
    pub dedup_skipped: bool,
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetrySnapshot {
    pub session_id_hex: String,
    pub state: TransferState,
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
    pub pipes: Vec<PipeTelemetry>,
    pub files: Vec<FileProgress>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedTestStartMsg {
    pub duration_ms: u64,
    pub chunk_size: u32,
    pub pipe_kind: PipeKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedTestResultMsg {
    pub bytes_received: u64,
    pub elapsed_ms: u64,
    pub wire_bps: f64,
    pub pipe_kind: PipeKind,
}

/// Binary frame magic bytes: "RPIP"
pub const FRAME_MAGIC: [u8; 4] = *b"RPIP";

/// Header size: 4B Magic + 1B MsgType + 1B Flags + 4B FileID + 4B ChunkIdx + 4B PayloadLen
pub const FRAME_HEADER_LEN: usize = 18;

/// Truncated BLAKE3 tag appended to every frame
pub const FRAME_TRAILER_LEN: usize = 16;

/// Exact per-chunk wire framing overhead (18 + 16 = 34 bytes)
pub const FRAME_OVERHEAD: usize = FRAME_HEADER_LEN + FRAME_TRAILER_LEN;

/// Maximum permitted frame payload (16 MiB defensive cap)
pub const MAX_PAYLOAD_LEN: usize = 16 * 1024 * 1024;

/// Protocol version
pub const PROTOCOL_VERSION: u16 = 1;

/// Default Android TCP listener port (Wi-Fi / LAN & ADB forward target)
pub const DEFAULT_TCP_PORT: u16 = 47200;

/// Default UDP discovery beacon port
pub const DEFAULT_DISCOVERY_PORT: u16 = 47201;

/// Lane A / Lane B threshold (4 MiB)
pub const LANE_A_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Lane A virtual super-block target size (4 MiB)
pub const SUPERBLOCK_TARGET_BYTES: usize = 4 * 1024 * 1024;

/// Lane B uniform chunk size (1 MiB)
pub const CHUNK_SIZE_LARGE: usize = 1024 * 1024;

/// 3-point entropy sample window size (4 KiB at start, middle, end)
pub const ENTROPY_SAMPLE_BYTES: usize = 4096;

/// Shannon entropy threshold (bits/byte) above which a >=4 MiB file bypasses compression
pub const ENTROPY_INCOMPRESSIBLE_THRESHOLD: f64 = 7.2;

/// Decoupled storage ring buffer budget (24 MiB default, within 16-32 MiB spec)
pub const DEFAULT_RING_BUFFER_BYTES: usize = 24 * 1024 * 1024;

/// Flush .part.meta sidecar every 32 MiB committed
pub const META_FLUSH_INTERVAL_BYTES: u64 = 32 * 1024 * 1024;

/// 3-second watchdog timeout for unconfirmed in-flight chunks
pub const WATCHDOG_TIMEOUT_MS: u64 = 3000;

/// Maximum CPU worker threads for Lane A parallel compression
pub const MAX_COMPRESS_THREADS: usize = 4;

/// Default socket send/receive buffer size (1 MiB, within 512 KiB - 2 MiB spec)
pub const DEFAULT_SOCKET_BUF_BYTES: usize = 1024 * 1024;

/// Throughput threshold (bytes/sec) switching Lane A from Zstd to LZ4 (20 MB/s)
pub const LZ4_FAST_LINK_BPS: f64 = 20.0 * 1024.0 * 1024.0;

/// Telemetry callback throttle interval (10 Hz = 100 ms)
pub const TELEMETRY_INTERVAL_MS: u64 = 100;

/// Sidecar resume file magic: "RPMETA01"
pub const META_MAGIC: [u8; 8] = *b"RPMETA01";

/// Sidecar resume file format version
pub const META_VERSION: u32 = 1;

/// ChaCha20-Poly1305 nonce length
pub const AEAD_NONCE_LEN: usize = 12;

/// ChaCha20-Poly1305 authentication tag length
pub const AEAD_TAG_LEN: usize = 16;

/// Magic bytes for packed Lane A super-block payload header
pub const SUPERBLOCK_MAGIC: [u8; 4] = *b"RPSB";

# RailPipe Wire Protocol Specification (v1)

RailPipe is an open-source, zero-cloud, multi-path local file transfer protocol designed to bond **Direct Wi-Fi / LAN** and **USB (ADB multi-stream)** simultaneously between **Android ↔ Windows** and **Android ↔ Android**.

## 1. Direction Rule (Zero-Firewall-Popup)

- **Android** always hosts the TCP listeners (default port `47200`) and UDP discovery beacon (port `47201`).
- **Windows** always initiates outbound TCP connections — both over Wi-Fi/LAN and over `adb forward tcp:<local> tcp:47200`.
- **v0.1.0 Direction Support:** `Windows → Android` and `Android → Android` are fully implemented. `Android → Windows` receiving is planned for `v0.2` (Windows desktop intentionally does not open an inbound TCP listener to stay firewall-popup-free).

## 2. Binary Wire Frame (34 Bytes Exact Overhead)

Every message on every pipe uses the same binary frame format:

```text
Offset  Size  Field        Description
------  ----  -----------  -------------------------------------------------
0       4B    Magic        ASCII "RPIP" (0x52 0x50 0x49 0x50)
4       1B    MsgType      Message type enum (see section 3)
5       1B    Flags        Bitmask (compression, encryption, tail-race, etc.)
6       4B    FileID       Little-endian u32 file identifier (0 for session ctrl)
10      4B    ChunkIdx     Little-endian u32 chunk index (or superblock index)
14      4B    PayloadLen   Little-endian u32 payload byte count
18      NB    Payload      Raw, compressed, or encrypted payload bytes
18+N    16B   Tag          First 16 bytes of BLAKE3(Header[0..18] || Payload)
```

Total framing overhead per chunk: **18 bytes header + 16 bytes BLAKE3 tag = 34 bytes**.

When `Flags::ENCRYPTED` is set, `Payload` contains:
- `12B` unique monotonic nonce (`[direction:1B][pipe_seq:3B][frame_seq:8B]`)
- `ciphertext || 16B Poly1305 tag` (encrypted with ChaCha20-Poly1305)
- AAD is the 18-byte frame header so header tampering is rejected cryptographically.

## 3. Message Types

| Value | Name              | Direction | Purpose |
|------:|-------------------|-----------|---------|
| 0x01  | `Hello`           | Client→Host | Protocol version, X25519 pubkey, requested security mode |
| 0x02  | `HelloAck`        | Host→Client | Session ID, X25519 pubkey, negotiated security mode |
| 0x03  | `AttachPipe`      | Client→Host | Attach additional pipe mid-transfer (`session_id`, `pipe_kind`, `hmac_proof`) |
| 0x04  | `AttachPipeAck`   | Host→Client | Confirms pipe attach and returns assigned `pipe_id` |
| 0x05  | `SessionManifest` | Sender→Recv | File list, Lane A/B assignments, super-blocks, hashes |
| 0x06  | `ManifestAck`     | Recv→Sender | Zero-byte dedup skips, resume bitsets, delta basis requests |
| 0x07  | `ChunkData`       | Sender→Recv | Lane B uniform 1 MB file chunk |
| 0x08  | `SuperBlockData`  | Sender→Recv | Lane A 4 MB virtual super-block payload |
| 0x09  | `ChunkAck`        | Recv→Sender | Verified commit or `dup_discarded` notification |
| 0x0A  | `ChunkReject`     | Recv→Sender | Verification/integrity failure; triggers immediate requeue |
| 0x0B  | `DeltaRequest`    | Recv→Sender | FastCDC chunk hash index for an existing destination file |
| 0x0C  | `DeltaResponse`   | Sender→Recv | Copy-op / literal delta stream for a Lane A file |
| 0x0D  | `Pause`           | Either      | Graceful pause; receiver flushes `.part.meta` |
| 0x0E  | `Resume`          | Either      | Resume session from persisted `.part.meta` |
| 0x0F  | `SessionDone`     | Either      | All files verified and finalized |
| 0x10  | `Ping`            | Either      | RTT probe / keepalive |
| 0x11  | `Pong`            | Either      | RTT response |
| 0x12  | `Cancel`          | Either      | Abort transfer cleanly |
| 0x13  | `Error`           | Either      | Structured error code + message |
| 0x14  | `SpeedTestStart`  | Client→Host | Begin zero-disk RAM-to-socket throughput burst (`duration_ms`, `chunk_size`) |
| 0x15  | `SpeedTestChunk`  | Client→Host | 512 KiB reused RAM burst frame (`0` disk I/O) |
| 0x16  | `SpeedTestResult` | Host→Client | Measured `bytes_received`, `elapsed_ms`, `wire_bps` |

## 4. Frame Flags

| Bit  | Name              | Meaning |
|------|-------------------|---------|
| 0x01 | `COMPRESSED_LZ4`  | Payload compressed with LZ4 (fast links) |
| 0x02 | `COMPRESSED_ZSTD` | Payload compressed with Zstd level 1–3 (slower links) |
| 0x04 | `ENCRYPTED`       | Payload encrypted with ChaCha20-Poly1305 |
| 0x08 | `TAIL_RACE_DUP`   | Speculative duplicate chunk from a faster idle pipe |
| 0x10 | `ZERO_DEDUP`      | Identical BLAKE3 match; 0 payload bytes transferred |
| 0x20 | `LAST_CHUNK`      | Final chunk of the referenced file |
| 0x40 | `SUPERBLOCK`      | Chunk belongs to a Lane A 4 MB virtual super-block |
| 0x80 | `DELTA_PATCH`     | Payload encodes a FastCDC delta patch |

## 5. Security Modes

| Mode | Default Encryption | Key Derivation |
|------|-------------------|----------------|
| Direct AP Mode (`railpipe://pair?...`) | **OFF** (WPA2/WPA3 + 256-bit QR secret; user toggle available) | QR `session_secret` authenticates `ATTACH_PIPE` HMAC-SHA256 |
| Shared LAN Mode | **ON** (`X25519 + ChaCha20-Poly1305`) | HKDF-SHA256 over X25519 shared secret + salt |

## 6. Two-Lane Payload Engine

- **Lane A (Small & Compressible):** Files `< 4 MB` or files with 3-point Shannon entropy `< 7.2 bits/byte`.
  - Packed into `4 MB` virtual super-blocks to eliminate per-file round-trip handshakes.
  - Parallel compression across up to 4 CPU threads: `LZ4` when estimated/measured link speed ≥ 20 MB/s (Wi-Fi 5 / USB), `Zstd` level 1–3 when slower (2.4 GHz Wi-Fi).
  - *v0.2 Roadmap:* Over-the-wire FastCDC `DeltaRequest` / `DeltaResponse` patch negotiation (the `fastcdc` module is already implemented and unit-benchmarked offline).
- **Lane B (Large Incompressible):** Files `≥ 4 MB` whose 3-point 4 KB entropy sample (start, middle, end) is `≥ 7.2 bits/byte`.
  - Compression bypassed completely; sliced into uniform `1 MB` chunks.
- **Zero-Byte Dedup:** Any file whose full BLAKE3 matches an existing destination file is skipped with 0 wire bytes.

## 7. Plexo-Style Multi-Path Scheduler

1. Single shared work queue feeds all active `Transport` pipes simultaneously.
2. Adaptive in-flight chunk window per pipe driven by EWMA throughput and RTT:
   - 2.4 GHz Wi-Fi: `2..=4`
   - USB 2.0 (ADB) / 5 GHz Wi-Fi: `8..=16`
   - USB 3.x / Ethernet: `16..=32`
3. **Tail Racing:** Once the work queue drains, idle fast pipes speculatively duplicate the oldest unconfirmed chunk on a slower pipe with `TAIL_RACE_DUP`. First BLAKE3-verified copy commits; late duplicate receives `ChunkAck { dup_discarded: true }`.
4. **3-Second Watchdog & Failover:** Unconfirmed chunks older than 3000 ms (or on any pipe error/disconnect) are returned to the front of the work queue without restarting completed chunks.
5. **Mid-Transfer Hot-Plug:** Secondary pipes connect with `ATTACH_PIPE(session_id, pipe_type, hmac_proof)` where `hmac_proof = HMAC-SHA256(attach_secret, session_id || pipe_type_byte)`.

## 8. `.part.meta` Resume Sidecar Format

Stored alongside each in-progress `.part` file:

```text
Offset  Size  Field            Description
------  ----  ---------------  ------------------------------------
0       8B    Magic            ASCII "RPMETA01"
8       4B    Version          u32 LE (= 1)
12      16B   SessionID        Unique session UUID bytes
28      4B    FileID           u32 LE file ID
32      8B    FileSize         u64 LE total byte size
40      4B    ChunkSize        u32 LE chunk size (typically 1 MiB)
44      4B    TotalChunks      u32 LE number of chunks
48      4B    CompletedChunks  u32 LE count of set bits
52      32B   ExpectedBlake3   Full-file BLAKE3 digest
84      ceil(TotalChunks/8)    Bitset (bit i = chunk i committed)
end     16B   Tag              First 16 bytes of BLAKE3(all preceding bytes)
```

For a 10 GB file at 1 MiB chunk size (10,240 chunks), the bitset is `1,280 bytes` (~1.25 KB), plus 100 bytes header/trailer.
Flushed atomically every `32 MB` committed and on pause, disconnect, or Android 15 `Service.onTimeout()`.

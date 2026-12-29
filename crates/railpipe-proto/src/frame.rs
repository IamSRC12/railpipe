use std::io::{self, Read, Write};
use thiserror::Error;

use crate::constants::{
    FRAME_HEADER_LEN, FRAME_MAGIC, FRAME_OVERHEAD, FRAME_TRAILER_LEN, MAX_PAYLOAD_LEN,
};

#[derive(Debug, Error)]
pub enum FrameError {
    #[error("invalid frame magic: expected RPIP, got {0:?}")]
    InvalidMagic([u8; 4]),
    #[error("unknown message type: 0x{0:02x}")]
    UnknownMsgType(u8),
    #[error("payload too large: {0} bytes (max {MAX_PAYLOAD_LEN})")]
    PayloadTooLarge(usize),
    #[error("truncated frame: expected {expected} bytes, got {actual}")]
    Truncated { expected: usize, actual: usize },
    #[error("BLAKE3 integrity check failed for file_id={file_id} chunk_idx={chunk_idx}")]
    IntegrityMismatch { file_id: u32, chunk_idx: u32 },
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MsgType {
    Hello = 0x01,
    HelloAck = 0x02,
    AttachPipe = 0x03,
    AttachPipeAck = 0x04,
    SessionManifest = 0x05,
    ManifestAck = 0x06,
    ChunkData = 0x07,
    SuperBlockData = 0x08,
    ChunkAck = 0x09,
    ChunkReject = 0x0A,
    DeltaRequest = 0x0B,
    DeltaResponse = 0x0C,
    Pause = 0x0D,
    Resume = 0x0E,
    SessionDone = 0x0F,
    Ping = 0x10,
    Pong = 0x11,
    Cancel = 0x12,
    Error = 0x13,
    SpeedTestStart = 0x14,
    SpeedTestChunk = 0x15,
    SpeedTestResult = 0x16,
}

impl TryFrom<u8> for MsgType {
    type Error = FrameError;

    fn try_from(value: u8) -> Result<Self, FrameError> {
        match value {
            0x01 => Ok(Self::Hello),
            0x02 => Ok(Self::HelloAck),
            0x03 => Ok(Self::AttachPipe),
            0x04 => Ok(Self::AttachPipeAck),
            0x05 => Ok(Self::SessionManifest),
            0x06 => Ok(Self::ManifestAck),
            0x07 => Ok(Self::ChunkData),
            0x08 => Ok(Self::SuperBlockData),
            0x09 => Ok(Self::ChunkAck),
            0x0A => Ok(Self::ChunkReject),
            0x0B => Ok(Self::DeltaRequest),
            0x0C => Ok(Self::DeltaResponse),
            0x0D => Ok(Self::Pause),
            0x0E => Ok(Self::Resume),
            0x0F => Ok(Self::SessionDone),
            0x10 => Ok(Self::Ping),
            0x11 => Ok(Self::Pong),
            0x12 => Ok(Self::Cancel),
            0x13 => Ok(Self::Error),
            0x14 => Ok(Self::SpeedTestStart),
            0x15 => Ok(Self::SpeedTestChunk),
            0x16 => Ok(Self::SpeedTestResult),
            other => Err(FrameError::UnknownMsgType(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameFlags(pub u8);

impl FrameFlags {
    pub const NONE: Self = Self(0);
    pub const COMPRESSED_LZ4: Self = Self(0x01);
    pub const COMPRESSED_ZSTD: Self = Self(0x02);
    pub const ENCRYPTED: Self = Self(0x04);
    pub const TAIL_RACE_DUP: Self = Self(0x08);
    pub const ZERO_DEDUP: Self = Self(0x10);
    pub const LAST_CHUNK: Self = Self(0x20);
    pub const SUPERBLOCK: Self = Self(0x40);
    pub const DELTA_PATCH: Self = Self(0x80);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// Binary wire frame:
/// `[4B Magic: "RPIP"][1B MsgType][1B Flags][4B FileID][4B ChunkIdx][4B PayloadLen][Payload...][16B BLAKE3]`
/// Total overhead = 34 bytes exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub msg_type: MsgType,
    pub flags: FrameFlags,
    pub file_id: u32,
    pub chunk_idx: u32,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(msg_type: MsgType, file_id: u32, chunk_idx: u32, payload: Vec<u8>) -> Self {
        Self {
            msg_type,
            flags: FrameFlags::NONE,
            file_id,
            chunk_idx,
            payload,
        }
    }

    pub fn with_flags(mut self, flags: FrameFlags) -> Self {
        self.flags = flags;
        self
    }

    #[inline]
    pub fn wire_len(&self) -> usize {
        FRAME_OVERHEAD + self.payload.len()
    }

    /// Encode the 18-byte header into `out`.
    #[inline]
    pub fn encode_header(&self, out: &mut [u8; FRAME_HEADER_LEN]) {
        out[0..4].copy_from_slice(&FRAME_MAGIC);
        out[4] = self.msg_type as u8;
        out[5] = self.flags.0;
        out[6..10].copy_from_slice(&self.file_id.to_le_bytes());
        out[10..14].copy_from_slice(&self.chunk_idx.to_le_bytes());
        out[14..18].copy_from_slice(&(self.payload.len() as u32).to_le_bytes());
    }

    /// Compute the truncated 16-byte BLAKE3 integrity tag over header + payload.
    #[inline]
    pub fn compute_tag(header: &[u8; FRAME_HEADER_LEN], payload: &[u8]) -> [u8; FRAME_TRAILER_LEN] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(header);
        hasher.update(payload);
        let full = hasher.finalize();
        let mut tag = [0u8; FRAME_TRAILER_LEN];
        tag.copy_from_slice(&full.as_bytes()[..FRAME_TRAILER_LEN]);
        tag
    }

    /// Encode frame to wire bytes (exact size = `FRAME_OVERHEAD + payload.len()`).
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        if self.payload.len() > MAX_PAYLOAD_LEN {
            return Err(FrameError::PayloadTooLarge(self.payload.len()));
        }
        let mut header = [0u8; FRAME_HEADER_LEN];
        self.encode_header(&mut header);
        let tag = Self::compute_tag(&header, &self.payload);

        let mut buf = Vec::with_capacity(FRAME_OVERHEAD + self.payload.len());
        buf.extend_from_slice(&header);
        buf.extend_from_slice(&self.payload);
        buf.extend_from_slice(&tag);
        Ok(buf)
    }

    /// Parse and validate an 18-byte header, returning `(msg_type, flags, file_id, chunk_idx, payload_len)`.
    pub fn decode_header(
        header: &[u8; FRAME_HEADER_LEN],
    ) -> Result<(MsgType, FrameFlags, u32, u32, usize), FrameError> {
        let magic: [u8; 4] = header[0..4].try_into().unwrap();
        if magic != FRAME_MAGIC {
            return Err(FrameError::InvalidMagic(magic));
        }
        let msg_type = MsgType::try_from(header[4])?;
        let flags = FrameFlags(header[5]);
        let file_id = u32::from_le_bytes(header[6..10].try_into().unwrap());
        let chunk_idx = u32::from_le_bytes(header[10..14].try_into().unwrap());
        let payload_len = u32::from_le_bytes(header[14..18].try_into().unwrap()) as usize;
        if payload_len > MAX_PAYLOAD_LEN {
            return Err(FrameError::PayloadTooLarge(payload_len));
        }
        Ok((msg_type, flags, file_id, chunk_idx, payload_len))
    }

    /// Decode a complete frame from a byte slice, verifying the 16-byte BLAKE3 trailer.
    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        if bytes.len() < FRAME_OVERHEAD {
            return Err(FrameError::Truncated {
                expected: FRAME_OVERHEAD,
                actual: bytes.len(),
            });
        }
        let header: &[u8; FRAME_HEADER_LEN] = bytes[0..FRAME_HEADER_LEN].try_into().unwrap();
        let (msg_type, flags, file_id, chunk_idx, payload_len) = Self::decode_header(header)?;
        let expected_len = FRAME_OVERHEAD + payload_len;
        if bytes.len() < expected_len {
            return Err(FrameError::Truncated {
                expected: expected_len,
                actual: bytes.len(),
            });
        }
        let payload = &bytes[FRAME_HEADER_LEN..FRAME_HEADER_LEN + payload_len];
        let tag_slice = &bytes[FRAME_HEADER_LEN + payload_len..expected_len];
        let expected_tag = Self::compute_tag(header, payload);
        if !constant_time_eq(&expected_tag, tag_slice) {
            return Err(FrameError::IntegrityMismatch { file_id, chunk_idx });
        }
        Ok(Self {
            msg_type,
            flags,
            file_id,
            chunk_idx,
            payload: payload.to_vec(),
        })
    }

    /// Write frame synchronously to any `Write`.
    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<usize, FrameError> {
        let encoded = self.encode()?;
        writer.write_all(&encoded)?;
        Ok(encoded.len())
    }

    /// Read frame synchronously from any `Read`.
    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, FrameError> {
        let mut header = [0u8; FRAME_HEADER_LEN];
        reader.read_exact(&mut header)?;
        let (msg_type, flags, file_id, chunk_idx, payload_len) = Self::decode_header(&header)?;
        let mut payload = vec![0u8; payload_len];
        if payload_len > 0 {
            reader.read_exact(&mut payload)?;
        }
        let mut tag = [0u8; FRAME_TRAILER_LEN];
        reader.read_exact(&mut tag)?;
        let expected_tag = Self::compute_tag(&header, &payload);
        if !constant_time_eq(&expected_tag, &tag) {
            return Err(FrameError::IntegrityMismatch { file_id, chunk_idx });
        }
        Ok(Self {
            msg_type,
            flags,
            file_id,
            chunk_idx,
            payload,
        })
    }
}

#[inline]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_overhead_is_exact_34_bytes() {
        assert_eq!(FRAME_HEADER_LEN, 18);
        assert_eq!(FRAME_TRAILER_LEN, 16);
        assert_eq!(FRAME_OVERHEAD, 34);

        let frame = Frame::new(MsgType::ChunkData, 7, 42, vec![0xAB; 1024])
            .with_flags(FrameFlags::COMPRESSED_LZ4.with(FrameFlags::LAST_CHUNK));
        let wire = frame.encode().unwrap();
        assert_eq!(wire.len(), 1024 + 34);
        assert_eq!(&wire[0..4], b"RPIP");

        let decoded = Frame::decode(&wire).unwrap();
        assert_eq!(decoded, frame);
    }

    #[test]
    fn corrupted_payload_fails_blake3_check() {
        let frame = Frame::new(MsgType::ChunkData, 1, 2, b"hello railpipe".to_vec());
        let mut wire = frame.encode().unwrap();
        wire[FRAME_HEADER_LEN] ^= 0xFF;
        let err = Frame::decode(&wire).unwrap_err();
        assert!(matches!(
            err,
            FrameError::IntegrityMismatch {
                file_id: 1,
                chunk_idx: 2
            }
        ));
    }

    #[test]
    fn corrupted_header_fails_blake3_check() {
        let frame = Frame::new(MsgType::ChunkData, 1, 2, b"hello railpipe".to_vec());
        let mut wire = frame.encode().unwrap();
        wire[5] ^= 0x01; // flip flag byte
        let err = Frame::decode(&wire).unwrap_err();
        assert!(matches!(err, FrameError::IntegrityMismatch { .. }));
    }

    #[test]
    fn empty_payload_frame_roundtrips_at_34_bytes() {
        let frame = Frame::new(MsgType::Ping, 0, 0, Vec::new()).with_flags(FrameFlags::ZERO_DEDUP);
        let wire = frame.encode().unwrap();
        assert_eq!(wire.len(), FRAME_OVERHEAD);
        assert_eq!(frame.wire_len(), FRAME_OVERHEAD);

        let decoded = Frame::decode(&wire).unwrap();
        assert_eq!(decoded, frame);

        let mut stream = std::io::Cursor::new(Vec::new());
        assert_eq!(frame.write_to(&mut stream).unwrap(), FRAME_OVERHEAD);
        stream.set_position(0);
        assert_eq!(Frame::read_from(&mut stream).unwrap(), frame);
    }

    #[test]
    fn invalid_magic_unknown_type_truncated_and_oversized_fail() {
        let frame = Frame::new(MsgType::ChunkData, 3, 9, b"payload-data".to_vec());
        let wire = frame.encode().unwrap();

        // Shorter than overhead
        assert!(matches!(
            Frame::decode(&wire[..10]).unwrap_err(),
            FrameError::Truncated { .. }
        ));
        // Truncated payload
        assert!(matches!(
            Frame::decode(&wire[..wire.len() - 1]).unwrap_err(),
            FrameError::Truncated { .. }
        ));
        // Corrupted magic
        let mut bad_magic = wire.clone();
        bad_magic[0] = b'X';
        assert!(matches!(
            Frame::decode(&bad_magic).unwrap_err(),
            FrameError::InvalidMagic(_)
        ));
        // Unknown message type
        let mut bad_type = wire.clone();
        bad_type[4] = 0xFE;
        assert!(matches!(
            Frame::decode(&bad_type).unwrap_err(),
            FrameError::UnknownMsgType(0xFE)
        ));
        // Corrupted BLAKE3 trailer byte
        let mut bad_tag = wire.clone();
        *bad_tag.last_mut().unwrap() ^= 0x80;
        assert!(matches!(
            Frame::decode(&bad_tag).unwrap_err(),
            FrameError::IntegrityMismatch {
                file_id: 3,
                chunk_idx: 9
            }
        ));
        // Oversized payload length in header
        let mut huge_header = [0u8; FRAME_HEADER_LEN];
        huge_header[0..4].copy_from_slice(&FRAME_MAGIC);
        huge_header[4] = MsgType::ChunkData as u8;
        huge_header[14..18].copy_from_slice(&((MAX_PAYLOAD_LEN as u32) + 1).to_le_bytes());
        assert!(matches!(
            Frame::decode_header(&huge_header).unwrap_err(),
            FrameError::PayloadTooLarge(_)
        ));
    }

    #[test]
    fn stream_roundtrips_back_to_back_frames() {
        let frames = vec![
            Frame::new(MsgType::Hello, 0, 0, b"hello".to_vec()),
            Frame::new(MsgType::SuperBlockData, 42, 1, vec![0x5A; 2048])
                .with_flags(FrameFlags::SUPERBLOCK.with(FrameFlags::COMPRESSED_ZSTD)),
            Frame::new(MsgType::SessionDone, 42, 2, Vec::new()).with_flags(FrameFlags::LAST_CHUNK),
        ];

        let mut buf = Vec::new();
        for f in &frames {
            f.write_to(&mut buf).unwrap();
        }
        let mut cursor = std::io::Cursor::new(buf);
        for expected in &frames {
            let got = Frame::read_from(&mut cursor).unwrap();
            assert_eq!(&got, expected);
        }
    }
}

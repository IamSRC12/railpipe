use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use thiserror::Error;

use crate::constants::{META_MAGIC, META_VERSION};
use crate::frame::constant_time_eq;

#[derive(Debug, Error)]
pub enum MetaError {
    #[error("invalid sidecar magic")]
    InvalidMagic,
    #[error("unsupported sidecar version: {0}")]
    UnsupportedVersion(u32),
    #[error("corrupted sidecar integrity tag")]
    CorruptedTag,
    #[error("sidecar truncated")]
    Truncated,
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Crash-proof `.part.meta` chunk-completion bitset sidecar.
/// ~1.25 KiB bitset per 10 GiB file at 1 MiB chunk size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartMeta {
    pub session_id: [u8; 16],
    pub file_id: u32,
    pub file_size: u64,
    pub chunk_size: u32,
    pub total_chunks: u32,
    pub completed_chunks: u32,
    pub expected_blake3: [u8; 32],
    bitset: Vec<u8>,
}

const META_HEADER_LEN: usize = 8 + 4 + 16 + 4 + 8 + 4 + 4 + 4 + 32; // 84 bytes
const META_TAG_LEN: usize = 16;

impl PartMeta {
    pub fn new(
        session_id: [u8; 16],
        file_id: u32,
        file_size: u64,
        chunk_size: u32,
        total_chunks: u32,
        expected_blake3: [u8; 32],
    ) -> Self {
        let bitset_len = (total_chunks as usize).div_ceil(8);
        Self {
            session_id,
            file_id,
            file_size,
            chunk_size,
            total_chunks,
            completed_chunks: 0,
            expected_blake3,
            bitset: vec![0u8; bitset_len],
        }
    }

    #[inline]
    pub fn bitset_len(&self) -> usize {
        self.bitset.len()
    }

    #[inline]
    pub fn is_complete(&self, chunk_idx: u32) -> bool {
        if chunk_idx >= self.total_chunks {
            return false;
        }
        let byte_idx = (chunk_idx / 8) as usize;
        let bit_mask = 1u8 << (chunk_idx % 8);
        (self.bitset[byte_idx] & bit_mask) != 0
    }

    /// Marks `chunk_idx` complete. Returns `true` if newly set, `false` if already complete.
    pub fn mark_complete(&mut self, chunk_idx: u32) -> bool {
        if chunk_idx >= self.total_chunks {
            return false;
        }
        let byte_idx = (chunk_idx / 8) as usize;
        let bit_mask = 1u8 << (chunk_idx % 8);
        if (self.bitset[byte_idx] & bit_mask) != 0 {
            return false;
        }
        self.bitset[byte_idx] |= bit_mask;
        self.completed_chunks = self.completed_chunks.saturating_add(1);
        true
    }

    pub fn all_complete(&self) -> bool {
        self.completed_chunks == self.total_chunks
    }

    pub fn completed_indices(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.completed_chunks as usize);
        for idx in 0..self.total_chunks {
            if self.is_complete(idx) {
                out.push(idx);
            }
        }
        out
    }

    pub fn missing_indices(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity((self.total_chunks - self.completed_chunks) as usize);
        for idx in 0..self.total_chunks {
            if !self.is_complete(idx) {
                out.push(idx);
            }
        }
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(META_HEADER_LEN + self.bitset.len() + META_TAG_LEN);
        buf.extend_from_slice(&META_MAGIC);
        buf.extend_from_slice(&META_VERSION.to_le_bytes());
        buf.extend_from_slice(&self.session_id);
        buf.extend_from_slice(&self.file_id.to_le_bytes());
        buf.extend_from_slice(&self.file_size.to_le_bytes());
        buf.extend_from_slice(&self.chunk_size.to_le_bytes());
        buf.extend_from_slice(&self.total_chunks.to_le_bytes());
        buf.extend_from_slice(&self.completed_chunks.to_le_bytes());
        buf.extend_from_slice(&self.expected_blake3);
        buf.extend_from_slice(&self.bitset);

        let hash = blake3::hash(&buf);
        buf.extend_from_slice(&hash.as_bytes()[..META_TAG_LEN]);
        buf
    }

    pub fn decode(data: &[u8]) -> Result<Self, MetaError> {
        if data.len() < META_HEADER_LEN + META_TAG_LEN {
            return Err(MetaError::Truncated);
        }
        let body = &data[..data.len() - META_TAG_LEN];
        let tag = &data[data.len() - META_TAG_LEN..];
        let expected_hash = blake3::hash(body);
        if !constant_time_eq(&expected_hash.as_bytes()[..META_TAG_LEN], tag) {
            return Err(MetaError::CorruptedTag);
        }
        if body[0..8] != META_MAGIC {
            return Err(MetaError::InvalidMagic);
        }
        let version = u32::from_le_bytes(body[8..12].try_into().unwrap());
        if version != META_VERSION {
            return Err(MetaError::UnsupportedVersion(version));
        }
        let mut session_id = [0u8; 16];
        session_id.copy_from_slice(&body[12..28]);
        let file_id = u32::from_le_bytes(body[28..32].try_into().unwrap());
        let file_size = u64::from_le_bytes(body[32..40].try_into().unwrap());
        let chunk_size = u32::from_le_bytes(body[40..44].try_into().unwrap());
        let total_chunks = u32::from_le_bytes(body[44..48].try_into().unwrap());
        let _stored_completed = u32::from_le_bytes(body[48..52].try_into().unwrap());
        let mut expected_blake3 = [0u8; 32];
        expected_blake3.copy_from_slice(&body[52..84]);

        let expected_bitset_len = (total_chunks as usize).div_ceil(8);
        let bitset = body[META_HEADER_LEN..].to_vec();
        if bitset.len() != expected_bitset_len {
            return Err(MetaError::Truncated);
        }

        let mut meta = Self {
            session_id,
            file_id,
            file_size,
            chunk_size,
            total_chunks,
            completed_chunks: 0,
            expected_blake3,
            bitset,
        };
        // Recompute completed_chunks authoritatively from bitset
        let mut count = 0u32;
        for idx in 0..total_chunks {
            if meta.is_complete(idx) {
                count += 1;
            }
        }
        meta.completed_chunks = count;
        Ok(meta)
    }

    /// Atomic flush: write to `<path>.tmp`, fsync, and rename into place.
    pub fn flush_atomic(&self, path: &Path) -> Result<(), MetaError> {
        let encoded = self.encode();
        let tmp_path = path.with_extension("meta.tmp");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
        }
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, MetaError> {
        let mut file = File::open(path)?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)?;
        Self::decode(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_gib_bitset_is_approx_1_25_kb() {
        let ten_gib = 10u64 * 1024 * 1024 * 1024;
        let chunk_size = 1024 * 1024;
        let total_chunks = (ten_gib / chunk_size as u64) as u32;
        let meta = PartMeta::new([1u8; 16], 99, ten_gib, chunk_size, total_chunks, [2u8; 32]);
        assert_eq!(meta.bitset_len(), 1280);
    }

    #[test]
    fn roundtrip_and_tamper_detection() {
        let mut meta = PartMeta::new([3u8; 16], 5, 10_000_000, 1_048_576, 10, [9u8; 32]);
        assert!(meta.mark_complete(0));
        assert!(meta.mark_complete(4));
        assert!(meta.mark_complete(9));
        assert!(!meta.mark_complete(4)); // duplicate ignored
        assert_eq!(meta.completed_chunks, 3);
        assert_eq!(meta.missing_indices(), vec![1, 2, 3, 5, 6, 7, 8]);

        let mut encoded = meta.encode();
        let decoded = PartMeta::decode(&encoded).unwrap();
        assert_eq!(decoded, meta);

        encoded[5] ^= 0xFF;
        assert!(matches!(
            PartMeta::decode(&encoded),
            Err(MetaError::CorruptedTag)
        ));
    }
}

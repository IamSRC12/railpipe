use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use railpipe_proto::DeltaBasisEntry;

/// FastCDC rolling-hash parameters (min 16 KiB, avg 64 KiB, max 256 KiB).
pub const CDC_MIN_SIZE: usize = 16 * 1024;
pub const CDC_AVG_SIZE: usize = 64 * 1024;
pub const CDC_MAX_SIZE: usize = 256 * 1024;

/// Mask tuned for ~64 KiB average chunk boundary (16 zero bits -> 1/65536 probability).
const MASK_S: u64 = 0x0000_D903_0353_0000;
const MASK_L: u64 = 0x0000_D900_0353_0000;

/// Deterministic 256-entry Gear hash lookup table generated with splitmix64.
const fn build_gear_table() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut i = 0;
    while i < 256 {
        let mut z = (i as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        table[i] = z ^ (z >> 31);
        i += 1;
    }
    table
}

static GEAR_TABLE: [u64; 256] = build_gear_table();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdcChunk {
    pub offset: u64,
    pub len: usize,
    pub hash: [u8; 32],
}

/// Content-defined chunking using FastCDC normalized Gear rolling hash.
pub fn chunk_bytes(data: &[u8]) -> Vec<CdcChunk> {
    if data.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut offset = 0usize;
    let total = data.len();

    while offset < total {
        let remaining = total - offset;
        let max_len = remaining.min(CDC_MAX_SIZE);
        let min_len = remaining.min(CDC_MIN_SIZE);
        let normal_len = remaining.min(CDC_AVG_SIZE);

        let cut = if remaining <= CDC_MIN_SIZE {
            remaining
        } else {
            let slice = &data[offset..offset + max_len];
            let mut fp = 0u64;
            let mut pos = min_len;
            let mut found = None;

            // Phase 1: stricter mask before average size
            while pos < normal_len {
                fp = (fp << 1).wrapping_add(GEAR_TABLE[slice[pos] as usize]);
                if (fp & MASK_S) == 0 {
                    found = Some(pos + 1);
                    break;
                }
                pos += 1;
            }
            // Phase 2: looser mask after average size
            if found.is_none() {
                while pos < max_len {
                    fp = (fp << 1).wrapping_add(GEAR_TABLE[slice[pos] as usize]);
                    if (fp & MASK_L) == 0 {
                        found = Some(pos + 1);
                        break;
                    }
                    pos += 1;
                }
            }
            found.unwrap_or(max_len)
        };

        let chunk_slice = &data[offset..offset + cut];
        let hash = *blake3::hash(chunk_slice).as_bytes();
        chunks.push(CdcChunk {
            offset: offset as u64,
            len: cut,
            hash,
        });
        offset += cut;
    }

    chunks
}

pub fn build_basis_entries(existing: &[u8]) -> Vec<DeltaBasisEntry> {
    chunk_bytes(existing)
        .into_iter()
        .map(|c| DeltaBasisEntry {
            offset: c.offset,
            len: c.len as u32,
            hash: c.hash,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum DeltaOp {
    /// Copy `len` bytes from `basis_offset` in the existing destination file.
    Copy { basis_offset: u64, len: u32 },
    /// Literal bytes absent from the destination basis.
    Literal(Vec<u8>),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeltaPatch {
    pub target_size: u64,
    pub target_blake3: [u8; 32],
    pub ops: Vec<DeltaOp>,
    pub bytes_reused: u64,
    pub literal_bytes: u64,
}

/// Compute a FastCDC delta patch transforming `basis` into `new_data`.
pub fn compute_delta_patch(new_data: &[u8], basis_entries: &[DeltaBasisEntry]) -> DeltaPatch {
    let mut index: HashMap<[u8; 32], (u64, u32)> = HashMap::with_capacity(basis_entries.len());
    for entry in basis_entries {
        index.entry(entry.hash).or_insert((entry.offset, entry.len));
    }

    let mut ops = Vec::new();
    let mut literal_buf: Vec<u8> = Vec::new();
    let mut bytes_reused = 0u64;
    let mut literal_bytes = 0u64;

    for chunk in chunk_bytes(new_data) {
        if let Some(&(basis_offset, len)) = index.get(&chunk.hash) {
            if len as usize == chunk.len {
                if !literal_buf.is_empty() {
                    literal_bytes += literal_buf.len() as u64;
                    ops.push(DeltaOp::Literal(std::mem::take(&mut literal_buf)));
                }
                bytes_reused += len as u64;
                ops.push(DeltaOp::Copy { basis_offset, len });
                continue;
            }
        }
        let s = chunk.offset as usize;
        literal_buf.extend_from_slice(&new_data[s..s + chunk.len]);
    }
    if !literal_buf.is_empty() {
        literal_bytes += literal_buf.len() as u64;
        ops.push(DeltaOp::Literal(literal_buf));
    }

    DeltaPatch {
        target_size: new_data.len() as u64,
        target_blake3: *blake3::hash(new_data).as_bytes(),
        ops,
        bytes_reused,
        literal_bytes,
    }
}

/// Apply a FastCDC delta patch against `basis_bytes` and verify the resulting BLAKE3 hash.
pub fn apply_delta_patch(basis_bytes: &[u8], patch: &DeltaPatch) -> crate::error::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(patch.target_size as usize);
    for op in &patch.ops {
        match op {
            DeltaOp::Copy { basis_offset, len } => {
                let start = *basis_offset as usize;
                let end = start + *len as usize;
                if end > basis_bytes.len() {
                    return Err(crate::error::RailPipeError::Protocol(
                        "delta copy offset out of bounds".into(),
                    ));
                }
                out.extend_from_slice(&basis_bytes[start..end]);
            }
            DeltaOp::Literal(bytes) => out.extend_from_slice(bytes),
        }
    }
    let actual = *blake3::hash(&out).as_bytes();
    if actual != patch.target_blake3 {
        return Err(crate::error::RailPipeError::IntegrityFailed {
            path: "<delta-patch>".into(),
            expected: hex::encode(patch.target_blake3),
            actual: hex::encode(actual),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fastcdc_delta_reuses_unchanged_blocks_across_shift() {
        let mut basis = vec![0u8; 512 * 1024];
        for (i, b) in basis.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(2654435761)) >> 16) as u8;
        }
        // Insert 128 bytes near the start — shifts all following bytes, rolling hash still matches!
        let mut updated = Vec::with_capacity(basis.len() + 128);
        updated.extend_from_slice(&basis[..4096]);
        updated.extend_from_slice(&[0xEE; 128]);
        updated.extend_from_slice(&basis[4096..]);

        let entries = build_basis_entries(&basis);
        let patch = compute_delta_patch(&updated, &entries);
        assert!(
            patch.bytes_reused > (basis.len() / 2) as u64,
            "expected >50% FastCDC reuse, got {}/{}",
            patch.bytes_reused,
            updated.len()
        );
        let reconstructed = apply_delta_patch(&basis, &patch).unwrap();
        assert_eq!(reconstructed, updated);
    }
}

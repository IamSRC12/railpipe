use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use railpipe_proto::{SUPERBLOCK_MAGIC, SUPERBLOCK_TARGET_BYTES};

use crate::error::{RailPipeError, Result};
use crate::fastcdc::{apply_delta_patch, build_basis_entries, compute_delta_patch, DeltaPatch};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperBlockItemMeta {
    pub file_id: u32,
    pub rel_path: String,
    pub original_size: u64,
    pub modified_ms: i64,
    pub blake3_hash: [u8; 32],
    pub data_offset: u32,
    pub data_len: u32,
    pub is_delta_patch: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuperBlockHeader {
    pub superblock_id: u32,
    pub items: Vec<SuperBlockItemMeta>,
}

/// Source item prepared for packing into a 4 MiB Lane A virtual super-block.
pub struct PackInput {
    pub file_id: u32,
    pub rel_path: String,
    pub original_size: u64,
    pub modified_ms: i64,
    pub blake3_hash: [u8; 32],
    pub payload: Vec<u8>,
    pub is_delta_patch: bool,
}

/// Statistics returned from packing a batch of Lane A files into super-blocks.
#[derive(Debug, Clone, Default)]
pub struct PackStats {
    pub superblocks: Vec<(u32, Vec<u8>)>,
    pub raw_original_bytes: u64,
    pub packed_bytes: u64,
    pub delta_bytes_saved: u64,
    pub delta_files: usize,
}

/// Optionally build a FastCDC delta patch if a basis file exists at `dest_root/rel_path`.
/// Returns `(payload_bytes, is_delta, bytes_saved)`.
pub fn prepare_lane_a_payload(
    new_bytes: &[u8],
    existing_basis: Option<&[u8]>,
) -> (Vec<u8>, bool, u64) {
    if let Some(basis) = existing_basis {
        // Fast exact match check (zero-byte dedup happens earlier at manifest level too)
        if !basis.is_empty() && new_bytes.len() >= 32 * 1024 {
            let entries = build_basis_entries(basis);
            let patch = compute_delta_patch(new_bytes, &entries);
            if patch.bytes_reused > 0 {
                if let Ok(encoded) = serde_json::to_vec(&patch) {
                    if encoded.len() + 64 < new_bytes.len() {
                        let saved = (new_bytes.len() - encoded.len()) as u64;
                        return (encoded, true, saved);
                    }
                }
            }
        }
    }
    (new_bytes.to_vec(), false, 0)
}

/// Encode a single super-block: `[4B "RPSB"][4B header_len LE][header JSON][concatenated item data]`.
pub fn encode_superblock(superblock_id: u32, items: Vec<PackInput>) -> Result<Vec<u8>> {
    let mut metas = Vec::with_capacity(items.len());
    let mut body_len = 0usize;
    for item in &items {
        body_len += item.payload.len();
    }
    let mut body = Vec::with_capacity(body_len);
    for item in items {
        let off = body.len() as u32;
        let len = item.payload.len() as u32;
        body.extend_from_slice(&item.payload);
        metas.push(SuperBlockItemMeta {
            file_id: item.file_id,
            rel_path: item.rel_path,
            original_size: item.original_size,
            modified_ms: item.modified_ms,
            blake3_hash: item.blake3_hash,
            data_offset: off,
            data_len: len,
            is_delta_patch: item.is_delta_patch,
        });
    }
    let header = SuperBlockHeader {
        superblock_id,
        items: metas,
    };
    let header_bytes = serde_json::to_vec(&header)?;
    let mut out = Vec::with_capacity(8 + header_bytes.len() + body.len());
    out.extend_from_slice(&SUPERBLOCK_MAGIC);
    out.extend_from_slice(&(header_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&header_bytes);
    out.extend_from_slice(&body);
    Ok(out)
}

/// Pack a list of `PackInput` files into `4 MiB` virtual super-blocks.
pub fn pack_superblocks(inputs: Vec<PackInput>, first_id: u32) -> Result<PackStats> {
    let mut stats = PackStats::default();
    let mut current: Vec<PackInput> = Vec::new();
    let mut current_bytes = 0usize;
    let mut next_id = first_id;

    for item in inputs {
        stats.raw_original_bytes += item.original_size;
        if item.is_delta_patch {
            stats.delta_files += 1;
            stats.delta_bytes_saved += item.original_size.saturating_sub(item.payload.len() as u64);
        }
        let item_len = item.payload.len();
        if !current.is_empty() && current_bytes + item_len > SUPERBLOCK_TARGET_BYTES {
            let block = encode_superblock(next_id, std::mem::take(&mut current))?;
            stats.packed_bytes += block.len() as u64;
            stats.superblocks.push((next_id, block));
            next_id += 1;
            current_bytes = 0;
        }
        current_bytes += item_len;
        current.push(item);
    }

    if !current.is_empty() {
        let block = encode_superblock(next_id, current)?;
        stats.packed_bytes += block.len() as u64;
        stats.superblocks.push((next_id, block));
    }

    Ok(stats)
}

/// Sanitize a relative path received over the wire to prevent directory traversal.
pub fn sanitize_rel_path(rel_path: &str) -> Result<PathBuf> {
    let normalized = rel_path.replace('\\', "/");
    let path = Path::new(&normalized);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(RailPipeError::InvalidPath(rel_path.to_string()));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(RailPipeError::InvalidPath(rel_path.to_string()));
    }
    Ok(clean)
}

/// Unpack a super-block directly to `dest_dir`, applying any FastCDC delta patches and verifying BLAKE3 for every file.
pub fn unpack_superblock(block: &[u8], dest_dir: &Path) -> Result<Vec<(u32, String, u64)>> {
    if block.len() < 8 || block[0..4] != SUPERBLOCK_MAGIC {
        return Err(RailPipeError::Protocol("invalid superblock magic".into()));
    }
    let header_len = u32::from_le_bytes(block[4..8].try_into().unwrap()) as usize;
    if 8 + header_len > block.len() {
        return Err(RailPipeError::Protocol(
            "truncated superblock header".into(),
        ));
    }
    let header: SuperBlockHeader = serde_json::from_slice(&block[8..8 + header_len])?;
    let body = &block[8 + header_len..];

    let mut unpacked = Vec::with_capacity(header.items.len());
    for item in header.items {
        let start = item.data_offset as usize;
        let end = start + item.data_len as usize;
        if end > body.len() {
            return Err(RailPipeError::Protocol("truncated superblock item".into()));
        }
        let safe_rel = sanitize_rel_path(&item.rel_path)?;
        let target = dest_dir.join(&safe_rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }

        let item_bytes = if item.is_delta_patch {
            let patch: DeltaPatch = serde_json::from_slice(&body[start..end])?;
            let basis = fs::read(&target).unwrap_or_default();
            apply_delta_patch(&basis, &patch)?
        } else {
            body[start..end].to_vec()
        };

        let actual_hash = *blake3::hash(&item_bytes).as_bytes();
        if actual_hash != item.blake3_hash {
            return Err(RailPipeError::IntegrityFailed {
                path: item.rel_path,
                expected: hex::encode(item.blake3_hash),
                actual: hex::encode(actual_hash),
            });
        }

        {
            let mut file = File::create(&target)?;
            file.write_all(&item_bytes)?;
        }
        if item.modified_ms > 0 {
            let dur = std::time::Duration::from_millis(item.modified_ms as u64);
            let ts = std::time::UNIX_EPOCH + dur;
            if let Ok(f) = File::options().write(true).open(&target) {
                let _ = f.set_modified(ts);
            }
        }

        unpacked.push((item.file_id, item.rel_path, item.original_size));
    }

    Ok(unpacked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_and_unpack_preserves_paths_and_hashes() {
        let tmp = tempfile::tempdir().unwrap();
        let data1 = b"fn a() { 1 }".repeat(10);
        let data2 = b"fn b() { 2 }".repeat(20);
        let inputs = vec![
            PackInput {
                file_id: 1,
                rel_path: "src/a.rs".into(),
                original_size: data1.len() as u64,
                modified_ms: 1700000000000,
                blake3_hash: *blake3::hash(&data1).as_bytes(),
                payload: data1.clone(),
                is_delta_patch: false,
            },
            PackInput {
                file_id: 2,
                rel_path: "src/nested/b.rs".into(),
                original_size: data2.len() as u64,
                modified_ms: 1700000001000,
                blake3_hash: *blake3::hash(&data2).as_bytes(),
                payload: data2.clone(),
                is_delta_patch: false,
            },
        ];
        let stats = pack_superblocks(inputs, 0).unwrap();
        assert_eq!(stats.superblocks.len(), 1);
        let unpacked = unpack_superblock(&stats.superblocks[0].1, tmp.path()).unwrap();
        assert_eq!(unpacked.len(), 2);
        assert_eq!(fs::read(tmp.path().join("src/a.rs")).unwrap(), data1);
        assert_eq!(fs::read(tmp.path().join("src/nested/b.rs")).unwrap(), data2);
    }

    #[test]
    fn traversal_path_is_rejected() {
        assert!(sanitize_rel_path("../evil.exe").is_err());
        assert!(sanitize_rel_path("/etc/passwd").is_err());
        assert!(sanitize_rel_path("dir/../../escape").is_err());
        assert!(sanitize_rel_path("safe/sub/file.txt").is_ok());
    }
}

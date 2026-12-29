use std::path::{Path, PathBuf};

use railpipe_proto::{META_FLUSH_INTERVAL_BYTES, PartMeta};

use crate::error::Result;

/// Manages a `.part.meta` sidecar, auto-flushing every 32 MiB and on pause/disconnect/timeout.
pub struct MetaSidecar {
    pub path: PathBuf,
    pub meta: PartMeta,
    bytes_since_flush: u64,
    dirty: bool,
}

impl MetaSidecar {
    pub fn load_or_create(
        meta_path: &Path,
        session_id: [u8; 16],
        file_id: u32,
        file_size: u64,
        chunk_size: u32,
        total_chunks: u32,
        expected_blake3: [u8; 32],
    ) -> Self {
        if meta_path.exists() {
            if let Ok(loaded) = PartMeta::load(meta_path) {
                if loaded.file_size == file_size
                    && loaded.chunk_size == chunk_size
                    && loaded.total_chunks == total_chunks
                    && loaded.expected_blake3 == expected_blake3
                {
                    return Self {
                        path: meta_path.to_path_buf(),
                        meta: loaded,
                        bytes_since_flush: 0,
                        dirty: false,
                    };
                }
            }
        }
        Self {
            path: meta_path.to_path_buf(),
            meta: PartMeta::new(
                session_id,
                file_id,
                file_size,
                chunk_size,
                total_chunks,
                expected_blake3,
            ),
            bytes_since_flush: 0,
            dirty: false,
        }
    }

    /// Record a committed chunk. Returns `true` if newly committed, `false` if duplicate.
    /// Automatically flushes atomically every 32 MiB committed.
    pub fn mark_and_maybe_flush(&mut self, chunk_idx: u32, bytes_written: u64) -> Result<bool> {
        let newly_set = self.meta.mark_complete(chunk_idx);
        if newly_set {
            self.dirty = true;
            self.bytes_since_flush += bytes_written;
            if self.bytes_since_flush >= META_FLUSH_INTERVAL_BYTES {
                self.flush_now()?;
            }
        }
        Ok(newly_set)
    }

    pub fn flush_now(&mut self) -> Result<()> {
        if self.dirty {
            self.meta.flush_atomic(&self.path)?;
            self.bytes_since_flush = 0;
            self.dirty = false;
        }
        Ok(())
    }

    pub fn remove_file(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

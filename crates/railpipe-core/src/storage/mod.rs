pub mod meta;
pub mod ring_buffer;

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(unix)]
use std::os::unix::io::{FromRawFd, RawFd};

#[cfg(windows)]
use std::os::windows::fs::FileExt;

use crate::error::Result;

/// Platform-abstracted direct out-of-order random-access file (`pwrite` / `seek_write`).
/// Supports both regular filesystem paths and detached Android `RawFd` handles with zero byte-copying.
#[derive(Clone)]
pub struct RandomAccessFile {
    file: Arc<File>,
    path: Option<PathBuf>,
}

impl RandomAccessFile {
    /// Open or create a pre-allocated `.part` file at `path`.
    pub fn open_preallocated(path: &Path, total_size: u64) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        let current_len = file.metadata()?.len();
        if current_len < total_size {
            file.set_len(total_size)?;
        }
        Ok(Self {
            file: Arc::new(file),
            path: Some(path.to_path_buf()),
        })
    }

    /// Open an existing file read-only (for sending or delta basis reading).
    pub fn open_readonly(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().read(true).open(path)?;
        Ok(Self {
            file: Arc::new(file),
            path: Some(path.to_path_buf()),
        })
    }

    /// Wrap a detached Unix/Android `RawFd`. Takes ownership of the FD (closed on last drop).
    ///
    /// # Safety
    /// Caller must ensure `raw_fd` is a valid, open, uniquely-owned file descriptor
    /// (e.g., obtained from Android `ParcelFileDescriptor.detachFd()`).
    #[cfg(unix)]
    /// # Safety
    /// Caller must transfer sole ownership of an open, valid raw file descriptor `_raw_fd`.
    pub unsafe fn from_detached_raw_fd(
        raw_fd: RawFd,
        preallocate_size: Option<u64>,
    ) -> Result<Self> {
        let file = unsafe { File::from_raw_fd(raw_fd) };
        if let Some(size) = preallocate_size {
            if size > 0 {
                let _ = file.set_len(size);
            }
        }
        Ok(Self {
            file: Arc::new(file),
            path: None,
        })
    }

    /// Windows fallback signature so cross-platform callers fail cleanly at runtime if invoked.
    #[cfg(not(unix))]
    /// # Safety
    /// Caller must transfer sole ownership of an open, valid raw file descriptor `_raw_fd`.
    pub unsafe fn from_detached_raw_fd(
        _raw_fd: i32,
        _preallocate_size: Option<u64>,
    ) -> Result<Self> {
        Err(crate::error::RailPipeError::Protocol(
            "RawFd is only supported on Unix/Android targets".into(),
        ))
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn len(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    pub fn is_empty(&self) -> io::Result<bool> {
        Ok(self.len()? == 0)
    }

    /// Positional out-of-order write (`pwrite` on Unix/Android, `seek_write` on Windows).
    pub fn write_all_at(&self, mut offset: u64, mut buf: &[u8]) -> io::Result<()> {
        while !buf.is_empty() {
            #[cfg(unix)]
            let n = self.file.write_at(buf, offset)?;
            #[cfg(windows)]
            let n = self.file.seek_write(buf, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "positional write returned 0 bytes",
                ));
            }
            offset += n as u64;
            buf = &buf[n..];
        }
        Ok(())
    }

    /// Positional read (`pread` on Unix/Android, `seek_read` on Windows).
    pub fn read_exact_at(&self, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
        while !buf.is_empty() {
            #[cfg(unix)]
            let n = self.file.read_at(buf, offset)?;
            #[cfg(windows)]
            let n = self.file.seek_read(buf, offset)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "positional read reached EOF early",
                ));
            }
            offset += n as u64;
            buf = &mut buf[n..];
        }
        Ok(())
    }

    pub fn sync_all(&self) -> io::Result<()> {
        self.file.sync_all()
    }

    /// Compute BLAKE3 hash of the entire file sequentially (64 KiB streaming buffer).
    pub fn compute_blake3(&self, total_size: u64) -> io::Result<[u8; 32]> {
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut offset = 0u64;
        while offset < total_size {
            let want = (total_size - offset).min(buf.len() as u64) as usize;
            self.read_exact_at(offset, &mut buf[..want])?;
            hasher.update(&buf[..want]);
            offset += want as u64;
        }
        Ok(*hasher.finalize().as_bytes())
    }
}

/// Compute BLAKE3 hash of a file path without keeping it in memory.
pub fn hash_file_blake3(path: &Path) -> Result<(u64, [u8; 32])> {
    use std::io::Read;
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok((size, *hasher.finalize().as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_order_writes_assemble_exact_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ooo.part");
        let raf = RandomAccessFile::open_preallocated(&path, 4096).unwrap();

        raf.write_all_at(3072, &[0xDD; 1024]).unwrap();
        raf.write_all_at(1024, &[0xBB; 1024]).unwrap();
        raf.write_all_at(0, &[0xAA; 1024]).unwrap();
        raf.write_all_at(2048, &[0xCC; 1024]).unwrap();
        raf.sync_all().unwrap();

        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 4096);
        assert!(bytes[0..1024].iter().all(|&b| b == 0xAA));
        assert!(bytes[1024..2048].iter().all(|&b| b == 0xBB));
        assert!(bytes[2048..3072].iter().all(|&b| b == 0xCC));
        assert!(bytes[3072..4096].iter().all(|&b| b == 0xDD));
    }
}

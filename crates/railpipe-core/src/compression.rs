use std::sync::OnceLock;

use rayon::ThreadPool;
use rayon::ThreadPoolBuilder;

use railpipe_proto::{CompressionCodec, FrameFlags, LZ4_FAST_LINK_BPS, MAX_COMPRESS_THREADS};

use crate::error::{RailPipeError, Result};

/// Shared bounded thread pool (max 4 CPU threads) for Lane A compression.
pub fn compress_pool() -> &'static ThreadPool {
    static POOL: OnceLock<ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        ThreadPoolBuilder::new()
            .num_threads(MAX_COMPRESS_THREADS)
            .thread_name(|i| format!("railpipe-cmp-{i}"))
            .build()
            .expect("failed to build compression thread pool")
    })
}

/// Choose LZ4 on fast links (>= 20 MB/s) and Zstd level 1–3 on slower 2.4 GHz links.
pub fn select_codec(estimated_link_bps: f64) -> CompressionCodec {
    if estimated_link_bps >= LZ4_FAST_LINK_BPS {
        CompressionCodec::Lz4
    } else if estimated_link_bps >= 8.0 * 1024.0 * 1024.0 {
        CompressionCodec::Zstd(1)
    } else {
        CompressionCodec::Zstd(3)
    }
}

/// Compress bytes using `codec`. If compression does not shrink the input, returns raw bytes with `CompressionCodec::None`.
pub fn compress(data: &[u8], codec: CompressionCodec) -> Result<(Vec<u8>, CompressionCodec)> {
    if data.is_empty() || matches!(codec, CompressionCodec::None) {
        return Ok((data.to_vec(), CompressionCodec::None));
    }
    let compressed = match codec {
        CompressionCodec::None => return Ok((data.to_vec(), CompressionCodec::None)),
        CompressionCodec::Lz4 => lz4_flex::compress_prepend_size(data),
        CompressionCodec::Zstd(level) => zstd::bulk::compress(data, level.clamp(1, 3))
            .map_err(|e| RailPipeError::Compression(format!("zstd compress failed: {e}")))?,
    };
    if compressed.len() < data.len() {
        Ok((compressed, codec))
    } else {
        Ok((data.to_vec(), CompressionCodec::None))
    }
}

/// Decompress bytes according to frame flags (`COMPRESSED_LZ4` or `COMPRESSED_ZSTD`).
pub fn decompress(data: &[u8], flags: FrameFlags) -> Result<Vec<u8>> {
    if flags.contains(FrameFlags::COMPRESSED_LZ4) {
        lz4_flex::decompress_size_prepended(data)
            .map_err(|e| RailPipeError::Compression(format!("lz4 decompress failed: {e}")))
    } else if flags.contains(FrameFlags::COMPRESSED_ZSTD) {
        zstd::stream::decode_all(data)
            .map_err(|e| RailPipeError::Compression(format!("zstd decompress failed: {e}")))
    } else {
        Ok(data.to_vec())
    }
}

pub fn codec_to_flag(codec: CompressionCodec) -> FrameFlags {
    match codec {
        CompressionCodec::None => FrameFlags::NONE,
        CompressionCodec::Lz4 => FrameFlags::COMPRESSED_LZ4,
        CompressionCodec::Zstd(_) => FrameFlags::COMPRESSED_ZSTD,
    }
}

/// Compress multiple Lane A blocks in parallel across up to 4 CPU threads.
pub fn compress_batch(
    blocks: &[Vec<u8>],
    codec: CompressionCodec,
) -> Result<Vec<(Vec<u8>, CompressionCodec)>> {
    use rayon::prelude::*;
    compress_pool().install(|| {
        blocks
            .par_iter()
            .map(|block| compress(block, codec))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lz4_and_zstd_roundtrip() {
        let input = b"pub struct RailPipe { pub fast: bool, pub multi_path: bool }\n".repeat(400);
        for codec in [CompressionCodec::Lz4, CompressionCodec::Zstd(1), CompressionCodec::Zstd(3)] {
            let (out, used) = compress(&input, codec).unwrap();
            assert_eq!(used, codec);
            assert!(out.len() < input.len() / 5);
            let dec = decompress(&out, codec_to_flag(used)).unwrap();
            assert_eq!(dec, input);
        }
    }
}

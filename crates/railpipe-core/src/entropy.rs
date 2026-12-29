use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use railpipe_proto::{
    LaneKind, ENTROPY_INCOMPRESSIBLE_THRESHOLD, ENTROPY_SAMPLE_BYTES, LANE_A_MAX_FILE_BYTES,
};

use crate::error::Result;

/// Compute Shannon entropy in bits/byte (range `0.0..=8.0`).
pub fn shannon_entropy(sample: &[u8]) -> f64 {
    if sample.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &b in sample {
        counts[b as usize] += 1;
    }
    let len = sample.len() as f64;
    let mut entropy = 0.0f64;
    for &c in &counts {
        if c > 0 {
            let p = c as f64 / len;
            entropy -= p * p.log2();
        }
    }
    entropy
}

/// 3-point 4 KiB entropy sample (start, middle, end) for classifying files into Lane A vs Lane B.
pub fn sample_file_entropy(path: &Path, file_size: u64) -> Result<f64> {
    if file_size == 0 {
        return Ok(0.0);
    }
    let mut file = File::open(path)?;
    let mut buf = Vec::with_capacity(ENTROPY_SAMPLE_BYTES * 3);
    let mut tmp = vec![0u8; ENTROPY_SAMPLE_BYTES];

    if file_size <= (ENTROPY_SAMPLE_BYTES * 3) as u64 {
        file.read_to_end(&mut buf)?;
        return Ok(shannon_entropy(&buf));
    }

    let offsets = [
        0u64,
        (file_size / 2).saturating_sub((ENTROPY_SAMPLE_BYTES / 2) as u64),
        file_size.saturating_sub(ENTROPY_SAMPLE_BYTES as u64),
    ];
    for off in offsets {
        file.seek(SeekFrom::Start(off))?;
        let n = file.read(&mut tmp)?;
        buf.extend_from_slice(&tmp[..n]);
    }
    Ok(shannon_entropy(&buf))
}

/// Classify a file into Lane A (small/compressible) or Lane B (large incompressible).
pub fn classify_lane(file_size: u64, entropy_bits_per_byte: f64) -> LaneKind {
    if file_size >= LANE_A_MAX_FILE_BYTES
        && entropy_bits_per_byte >= ENTROPY_INCOMPRESSIBLE_THRESHOLD
    {
        LaneKind::LaneB
    } else {
        LaneKind::LaneA
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_distinguishes_text_from_random() {
        let text = b"fn main() { println!(\"hello railpipe\"); }".repeat(200);
        let text_h = shannon_entropy(&text);
        assert!(text_h < 5.0, "expected low entropy for code, got {text_h}");
        assert_eq!(classify_lane(10 * 1024 * 1024, text_h), LaneKind::LaneA);

        let random = crate::crypto::random_bytes::<4096>();
        let rand_h = shannon_entropy(&random);
        assert!(
            rand_h > 7.5,
            "expected high entropy for random, got {rand_h}"
        );
        assert_eq!(classify_lane(10 * 1024 * 1024, rand_h), LaneKind::LaneB);
        // Files < 4 MiB stay in Lane A for super-block packing
        assert_eq!(classify_lane(1024 * 1024, rand_h), LaneKind::LaneA);
    }
}

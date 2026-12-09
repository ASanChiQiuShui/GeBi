//! SHA-256 吞吐基准 + 本机 CPU 是否支持 SHA-NI。
//!
//! ```text
//! cargo run -p peerbeam-core --release --example bench_hash
//! ```

use sha2::{Digest, Sha256};
use std::time::Instant;

fn main() {
    let sha_ni = {
        #[cfg(target_arch = "x86_64")]
        {
            std::arch::is_x86_feature_detected!("sha")
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            false
        }
    };
    println!("CPU 支持 SHA-NI: {sha_ni}");

    let size = 256 * 1024 * 1024usize;
    let mut data = vec![0u8; size];
    let mut state: u64 = 0x1234_5678_9abc_def0;
    for chunk in data.chunks_mut(8) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let bytes = state.to_le_bytes();
        let n = chunk.len().min(8);
        chunk[..n].copy_from_slice(&bytes[..n]);
    }

    // 预热，避开首次调用的分派开销
    let mut warm = Sha256::new();
    warm.update(&data[..1024 * 1024]);
    let _ = warm.finalize();

    let started = Instant::now();
    let mut hasher = Sha256::new();
    hasher.update(&data);
    let digest = hasher.finalize();
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "SHA-256: {:.0} MiB/s（256 MiB / {:.2}s，摘要 {:02x}{:02x}…）",
        (size as f64 / 1024.0 / 1024.0) / elapsed,
        elapsed,
        digest[0],
        digest[1]
    );

    let mut warm = blake3::Hasher::new();
    warm.update(&data[..1024 * 1024]);
    let _ = warm.finalize();

    let started = Instant::now();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&data);
    let digest = hasher.finalize();
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "BLAKE3 : {:.0} MiB/s（256 MiB / {:.2}s，摘要 {:02x}{:02x}…）",
        (size as f64 / 1024.0 / 1024.0) / elapsed,
        elapsed,
        digest.as_bytes()[0],
        digest.as_bytes()[1]
    );
}

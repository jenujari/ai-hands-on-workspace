//! Throwaway benchmark for wayfinder ticket #8: Argon2id parameter selection.
//!
//! Measures the exact call the spec mandates (`hash_password_into_with_memory`,
//! per the key-hierarchy decision in #7) across a grid of m/t/p, separating the
//! caller-owned allocation cost from the KDF cost, because the one-shot CLI pays
//! both on every single lookup.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use std::time::Instant;

const OUT_LEN: usize = 32;
const PASSWORD: &[u8] = b"correct horse battery staple foobar quux"; // 6-word diceware shape
const SALT: &[u8] = b"0123456789abcdef"; // 16 bytes, per #7 header.kdf_salt

struct Sample {
    alloc_ms: f64,
    kdf_ms: f64,
    total_ms: f64,
}

fn run_once(m_kib: u32, t: u32, p: u32) -> Sample {
    let params = Params::new(m_kib, t, p, Some(OUT_LEN)).expect("valid params");
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params.clone());

    let t0 = Instant::now();
    // The caller owns the working memory so it can be zeroized afterwards (#7).
    let mut blocks = vec![Block::new(); params.block_count()];
    let alloc = t0.elapsed();

    let mut out = [0u8; OUT_LEN];
    let t1 = Instant::now();
    argon2
        .hash_password_into_with_memory(PASSWORD, SALT, &mut out, &mut blocks)
        .expect("hash ok");
    let kdf = t1.elapsed();

    // Keep the output alive so nothing is optimized away.
    std::hint::black_box(&out);
    drop(blocks);

    Sample {
        alloc_ms: alloc.as_secs_f64() * 1000.0,
        kdf_ms: kdf.as_secs_f64() * 1000.0,
        total_ms: (alloc + kdf).as_secs_f64() * 1000.0,
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let reps: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);

    let mems_mib: Vec<u32> = vec![64, 128, 256, 512, 1024, 2048];
    let times: Vec<u32> = vec![1, 2, 3];
    let lanes: Vec<u32> = vec![1, 4];

    println!("m_mib,t,p,alloc_ms,kdf_ms,total_ms,min_total_ms,mib_per_s_kdf");

    for &m_mib in &mems_mib {
        let m_kib = m_mib * 1024;
        for &t in &times {
            for &p in &lanes {
                // one untimed warm-up so the allocator and caches are in steady state
                let _ = run_once(m_kib, t, p);

                let samples: Vec<Sample> = (0..reps).map(|_| run_once(m_kib, t, p)).collect();
                let alloc = median(samples.iter().map(|s| s.alloc_ms).collect());
                let kdf = median(samples.iter().map(|s| s.kdf_ms).collect());
                let total = median(samples.iter().map(|s| s.total_ms).collect());
                let min_total = samples
                    .iter()
                    .map(|s| s.total_ms)
                    .fold(f64::INFINITY, f64::min);
                // total blocks touched = m * t
                let throughput = (m_mib as f64 * t as f64) / (kdf / 1000.0);

                println!(
                    "{m_mib},{t},{p},{alloc:.1},{kdf:.1},{total:.1},{min_total:.1},{throughput:.0}"
                );
            }
        }
    }
}

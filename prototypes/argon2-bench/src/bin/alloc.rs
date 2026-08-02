//! Follow-up for #8: where does the one-shot CLI's wall clock actually go?
//!
//! The baseline grid showed allocation is 30-45% of total. That cost buys zero
//! security -- an attacker allocates once and reuses the buffer for every guess.
//! Three strategies compared, plus a fine grid at candidate parameters.

use argon2::{Algorithm, Argon2, Block, Params, Version};
use std::time::Instant;

const OUT_LEN: usize = 32;
const PASSWORD: &[u8] = b"correct horse battery staple foobar quux";
const SALT: &[u8] = b"0123456789abcdef";

fn hash_into(m_kib: u32, t: u32, p: u32, blocks: &mut [Block]) -> f64 {
    let params = Params::new(m_kib, t, p, Some(OUT_LEN)).unwrap();
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; OUT_LEN];
    let t0 = Instant::now();
    argon2
        .hash_password_into_with_memory(PASSWORD, SALT, &mut out, blocks)
        .unwrap();
    let d = t0.elapsed().as_secs_f64() * 1000.0;
    std::hint::black_box(&out);
    d
}

/// `vec![Block::new(); n]` -- what the obvious code does. Explicit memset.
fn alloc_vec_clone(n: usize) -> (Vec<Block>, f64) {
    let t0 = Instant::now();
    let v = vec![Block::new(); n];
    (v, t0.elapsed().as_secs_f64() * 1000.0)
}

/// `alloc_zeroed` -- the calloc path. For an allocation this size the kernel
/// hands back lazily-faulted zero pages, so nothing is written until Argon2
/// touches them. Layout is built for `Block` so the matching dealloc is correct.
fn alloc_calloc(n: usize) -> (Vec<Block>, f64) {
    let layout = std::alloc::Layout::array::<Block>(n).unwrap();
    let t0 = Instant::now();
    // Block is a plain [u64; 128]; an all-zero byte pattern is a valid Block.
    let ptr = unsafe { std::alloc::alloc_zeroed(layout) } as *mut Block;
    assert!(!ptr.is_null(), "allocation of {n} blocks failed");
    let v = unsafe { Vec::from_raw_parts(ptr, n, n) };
    (v, t0.elapsed().as_secs_f64() * 1000.0)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let reps = 5;

    println!("== allocation strategy, cold buffer each time (the one-shot CLI case) ==");
    println!("m_mib,t,strategy,alloc_ms,kdf_ms,total_ms");
    for &m_mib in &[256u32, 512, 1024] {
        let m_kib = m_mib * 1024;
        let n = Params::new(m_kib, 1, 1, Some(OUT_LEN)).unwrap().block_count();
        for &t in &[1u32, 3] {
            for strategy in ["vec_clone", "calloc"] {
                let mut a = Vec::new();
                let mut k = Vec::new();
                for _ in 0..reps {
                    let (mut blocks, alloc_ms) = if strategy == "vec_clone" {
                        alloc_vec_clone(n)
                    } else {
                        alloc_calloc(n)
                    };
                    let kdf_ms = hash_into(m_kib, t, 1, &mut blocks);
                    drop(blocks);
                    a.push(alloc_ms);
                    k.push(kdf_ms);
                }
                let (am, km) = (median(a), median(k));
                println!("{m_mib},{t},{strategy},{am:.1},{km:.1},{:.1}", am + km);
            }
        }
    }

    println!();
    println!("== warm buffer reused across hashes (the TUI case, and the attacker's case) ==");
    println!("m_mib,t,kdf_ms");
    for &m_mib in &[256u32, 512, 1024] {
        let m_kib = m_mib * 1024;
        let n = Params::new(m_kib, 1, 1, Some(OUT_LEN)).unwrap().block_count();
        let mut blocks = vec![Block::new(); n];
        for &t in &[1u32, 2, 3, 4] {
            let _ = hash_into(m_kib, t, 1, &mut blocks); // warm-up
            let s: Vec<f64> = (0..reps).map(|_| hash_into(m_kib, t, 1, &mut blocks)).collect();
            println!("{m_mib},{t},{:.1}", median(s));
        }
    }

    println!();
    println!("== fine grid at candidate parameters, p=1, calloc allocation, cold ==");
    println!("m_mib,t,alloc_ms,kdf_ms,total_ms,mib_passes");
    for &m_mib in &[128u32, 192, 256, 384, 512, 768, 1024] {
        let m_kib = m_mib * 1024;
        let n = Params::new(m_kib, 1, 1, Some(OUT_LEN)).unwrap().block_count();
        for &t in &[1u32, 2, 3, 4] {
            let mut a = Vec::new();
            let mut k = Vec::new();
            for _ in 0..reps {
                let (mut blocks, alloc_ms) = alloc_calloc(n);
                let kdf_ms = hash_into(m_kib, t, 1, &mut blocks);
                drop(blocks);
                a.push(alloc_ms);
                k.push(kdf_ms);
            }
            let (am, km) = (median(a), median(k));
            println!("{m_mib},{t},{am:.1},{km:.1},{:.1},{}", am + km, m_mib * t);
        }
    }
}

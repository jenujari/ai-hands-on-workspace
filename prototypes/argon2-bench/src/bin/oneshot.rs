//! One unlock, one process -- the actual shape of a one-shot CLI lookup.
//!
//! Usage: oneshot <m_mib> <t> <p> <vec_clone|calloc>
//! Prints: alloc_ms,kdf_ms,in_proc_ms  (wrap with `time` for true end-to-end)

use argon2::{Algorithm, Argon2, Block, Params, Version};
use std::time::Instant;

const OUT_LEN: usize = 32;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m_mib: u32 = a[1].parse().unwrap();
    let t: u32 = a[2].parse().unwrap();
    let p: u32 = a[3].parse().unwrap();
    let strategy = a.get(4).map(|s| s.as_str()).unwrap_or("calloc");

    let params = Params::new(m_mib * 1024, t, p, Some(OUT_LEN)).unwrap();
    let n = params.block_count();

    let start = Instant::now();

    let t0 = Instant::now();
    let mut blocks: Vec<Block> = if strategy == "vec_clone" {
        vec![Block::new(); n]
    } else {
        let layout = std::alloc::Layout::array::<Block>(n).unwrap();
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) } as *mut Block;
        if ptr.is_null() {
            eprintln!("ALLOC_FAILED {m_mib} MiB");
            std::process::exit(2);
        }
        unsafe { Vec::from_raw_parts(ptr, n, n) }
    };
    let alloc_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0u8; OUT_LEN];
    let t1 = Instant::now();
    argon2
        .hash_password_into_with_memory(
            b"correct horse battery staple foobar quux",
            b"0123456789abcdef",
            &mut out,
            &mut blocks,
        )
        .unwrap();
    let kdf_ms = t1.elapsed().as_secs_f64() * 1000.0;

    std::hint::black_box(&out);
    let in_proc_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("{alloc_ms:.1},{kdf_ms:.1},{in_proc_ms:.1}");
}

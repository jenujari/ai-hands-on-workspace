# Argon2id parameter benchmark

Raw data behind [#8](https://github.com/jenujari/ai-hands-on-workspace/issues/8).
Reproduce with `prototypes/argon2-bench` (throwaway).

## Test bed

| | |
|---|---|
| CPU | Intel Core i7-11850H (Tiger Lake, 8C/16T, 2.5 GHz base / 4.8 GHz boost) |
| RAM | 31 GiB, **no swap** |
| OS | Linux 7.1.2 |
| Toolchain | rustc 1.96.0, `--release`, no extra `RUSTFLAGS` |
| Crate | `argon2` 0.5.3 (RustCrypto), features `std`, `zeroize` |
| Call | `hash_password_into_with_memory`, caller-owned `Vec<Block>` (mandated by [#7](https://github.com/jenujari/ai-hands-on-workspace/issues/7)) |
| Inputs | 40-byte password (6-word diceware shape), 16-byte salt, 32-byte output, `Version::V0x13` |

## 1. One-shot CLI cost — the binding constraint

A fresh process per measurement, wall clock measured by the shell, median of 5.
This is what `pw get <entry>` actually costs, including process start. `p=1`,
`vec![Block::new(); n]` allocation.

| m (MiB) | t=1 | t=2 | t=3 |
|--------:|----:|----:|----:|
| 128 | 255 ms | 407 ms | 591 ms |
| 256 | 510 ms | **854 ms** | 1194 ms |
| 384 | 809 ms | 1332 ms | 1897 ms |
| 512 | 1090 ms | 1827 ms | 2528 ms |
| 768 | 1628 ms | 2718 ms | 3867 ms |
| 1024 | 2207 ms | 3686 ms | 5147 ms |

Decomposition is close to linear in both terms:

- allocation ≈ **0.68 ms per MiB** (depends on `m` only)
- KDF ≈ **1.36 ms per MiB-pass** (~730 MiB-passes/s), degrading from 880 MiB/s at
  m=64 to 690 MiB/s at m=2048 as the working set leaves L3
- process start ≈ 15–20 ms

So `wall_ms ≈ 18 + 0.68·m + 1.36·m·t`, m in MiB.

## 2. Allocation is a third of the bill and buys nothing

At `t=1` allocation is 33% of wall clock; at `t=2`, 20%. The defender pays it on
every one-shot invocation. An attacker allocates once and reuses the buffer for
every guess, so **this share of the defender's latency has no security value at all.**

Attempted fix: `std::alloc::alloc_zeroed` (the `calloc` path), hoping the kernel's
lazily-faulted zero pages would skip the userspace memset. **Measured negative** —
it was consistently *slower*, both in-process and in a fresh process:

| m (MiB) | t | `vec![Block::new(); n]` | `alloc_zeroed` |
|--------:|--:|------------------------:|---------------:|
| 256 | 1 | 168 ms | 191 ms |
| 512 | 1 | 372 ms | 408 ms |
| 1024 | 1 | 691 ms | 814 ms |

The allocation cost is irreducible with this crate. It is a fixed tax on `m`, and
it is the reason a large `m` with a small `t` is a worse deal for the defender than
the raw parameters suggest.

Warm-buffer KDF cost (the TUI case, which allocates once per session — and also the
attacker's case):

| m (MiB) | t=1 | t=2 | t=3 | t=4 |
|--------:|----:|----:|----:|----:|
| 256 | 318 ms | 660 ms | 986 ms | 1324 ms |
| 512 | 667 ms | 1374 ms | 2077 ms | 2840 ms |
| 1024 | 1418 ms | 2854 ms | 4339 ms | 5841 ms |

## 3. `p` > 1 is a pure gift to the attacker

`argon2` 0.5.3 contains no threading whatsoever — no `rayon`, no `parallel`
feature, no threads in the source. Measured `p=4` against `p=1` across the whole
grid: the difference is inside noise (worst case 4%, no consistent direction).

| m (MiB), t | p=1 | p=4 |
|---|----:|----:|
| 256, 1 | 316 ms | 305 ms |
| 512, 2 | 1403 ms | 1369 ms |
| 1024, 3 | 4403 ms | 4443 ms |
| 2048, 3 | 8859 ms | 8870 ms |

Total work is `m·t` regardless of `p`; `p` only splits memory into lanes that a
*parallel* implementation could compute concurrently. A single-threaded defender
gets nothing from `p>1`, while an attacker with `p` execution units gets a `p`-way
speedup on exactly that structure. The same holds on the other targets the mobile
escape hatch names: libsodium's `crypto_pwhash` and Bouncy Castle's
`Argon2BytesGenerator` are both single-threaded.

## 4. `-C target-cpu=native` is 57% slower

Reproducible, well outside noise, KDF time only:

| config | generic `--release` | `-C target-cpu=native` |
|---|---:|---:|
| m=512, t=1 | 670 / 678 / 680 ms | 1035 / 1039 / 1048 ms |
| m=256, t=3 | 1002 / 1019 / 1028 ms | 1571 / 1577 / 1610 ms |

Almost certainly AVX-512 downclocking and/or a worse autovectorization choice on
Tiger Lake. The practical consequences:

- The distributed static-musl binary must **not** be built with `target-cpu=native`.
- A user running `cargo install` with native flags in their `~/.cargo/config.toml`
  gets a *slower* unlock, not a faster one — and no warning.
- Any `RUSTFLAGS` or codegen change must be re-benchmarked; do not assume "more
  optimization" moves this number in the good direction.

## 5. Low-memory failure mode

Address space capped with `ulimit -v` on a box with no swap:

| cap | m | `vec![Block::new(); n]` | `alloc_zeroed` + null check |
|---|---|---|---|
| 300 MiB | 256 MiB | ok, 487 ms | ok, 518 ms |
| 300 MiB | 512 MiB | **process aborts**: `memory allocation of 536870912 bytes failed` | clean error, exit 2 |
| 600 MiB | 512 MiB | ok, 977 ms | ok, 1070 ms |
| 600 MiB | 1024 MiB | **process aborts** | clean error, exit 2 |

The obvious allocation aborts the process through Rust's OOM handler. There is no
unwinding, no chance to print "this store needs 512 MiB to unlock; this device
cannot". A fallible allocation with an explicit null check is the only way to get
a diagnosable failure.

Note this is the *friendly* failure. On a real phone there is no address-space cap:
the allocation succeeds and the OS kills the process later under memory pressure —
iOS jetsam terminates on RSS, with no signal the app can catch.

Peak RSS is exactly `m`, to the MiB — Argon2's working memory swamps everything
else in the process:

| config | peak RSS |
|---|---|
| m=256, t=2, p=1 | 256 MiB |
| m=512, t=2, p=1 | 512 MiB |

## 6. Mobile ceilings (published, not measured here)

No phone was available to benchmark. Per-app memory budgets, which are what
actually gates `m`:

| device class | app memory limit |
|---|---|
| iPhone SE 2nd/3rd gen (3 GB RAM) | ~900 MB |
| iPhone 11 and earlier (4 GB RAM) | ~2098 MB (fatal) |
| iPhone 16 Pro (8 GB RAM) | ~4000 MB |
| iOS Network Extension, iOS 15+ | 50 MB (15 MB on iOS ≤14) |

The weakest in-scope target is the 3 GB iPhone SE at ~900 MB. Against a ~150–250 MB
app baseline, a 512 MiB Argon2 allocation leaves almost no headroom; 256 MiB is
comfortable. The 50 MB extension limit is only relevant if the reader is ever
shipped as an app extension — out of scope today, but it would rule out *every*
parameter set considered here.

Phone throughput was not measured. Memory-bound work on LPDDR5 runs materially
slower than on this laptop's DDR4, so treat the mobile unlock as ~2–3× the desktop
number until someone measures it.

## 7. Attacker cost

Published reference points (Specops research, 2025-2026), both at hashcat's
`-m 34000` benchmark configuration `m=65536 KiB (64 MiB), t=3, p=1` = **192
MiB-passes per guess**:

- 8 × RTX 5090 → ~490 Argon2id H/s (~94,080 MiB-passes/s for the whole rig)
- 1 × AMD EPYC 9B14 (~$2,100) with `mdxfind` → 730 H/s (~140,160 MiB-passes/s)

**A single $2,100 server CPU beats an eight-GPU rig.** GPUs do badly here because
Argon2id's data-dependent addressing destroys coalescing — the rig achieves ~1.3%
of the RTX 5090's nominal memory bandwidth. So the attacker to model is a CPU, not
a GPU.

Sanity check against this box: measured 730 MiB-passes/s on one Tiger Lake thread.
The 96-core EPYC figure is 192× that — the right order of magnitude for the core
count and a hand-optimized cracker. The local measurements and the published
attacker numbers agree.

At the recommended `m=256 MiB, t=2` (**512 MiB-passes per guess**):

- 140,160 / 512 = **274 guesses/s** per $2,100 EPYC
- 96 concurrent lanes × 256 MiB = 24 GiB RAM — trivially available on such a box,
  so memory *capacity* never gates the attacker at any `m` we can afford. Only
  bandwidth and access latency do.

Cost per guess:

| attacker | rate | guesses per dollar |
|---|---|---|
| cloud, 96-vCPU EPYC @ ~$3.50/hr | 274/s | 2.8 × 10⁵ |
| owned hardware, $2,100 over 3 yr + power (~$0.13/hr) | 274/s | 7.6 × 10⁶ |

Using the attacker-favorable owned-hardware figure (**7.6 × 10⁶ guesses/$**):

| master password | search space | expected cost | GPU-hours equivalent |
|---|---|---|---|
| 4-word diceware (51.7 bits) | 2⁵¹·⁷ | $5.0 × 10⁸ | 3.7 × 10¹⁰ |
| 5-word diceware (64.6 bits) | 2⁶⁴·⁶ | $3.5 × 10¹² | 2.6 × 10¹⁴ |
| **6-word diceware (77.5 bits)** — the threat model's assumption | 2⁷⁷·⁵ | **$1.2 × 10¹⁶** | **1.1 × 10¹⁸** |

Read the other way — what a budget buys:

| budget | guesses | bits exhausted |
|---|---|---|
| $1,000 | 7.6 × 10⁹ | 32.8 |
| $1,000,000 | 7.6 × 10¹² | 42.8 |
| $1,000,000,000 | 7.6 × 10¹⁵ | 52.8 |

### What the parameter choice is actually worth

| parameters | MiB-passes | desktop one-shot | bits vs. the recommendation |
|---|---:|---:|---:|
| m=64, t=3 (hashcat/OWASP-ish floor) | 192 | ~190 ms | −1.4 |
| **m=256, t=2 (recommended)** | **512** | **870 ms** | **0** |
| m=512, t=2 | 1024 | 1827 ms | +1.0 |
| m=1024, t=3 | 3072 | 5147 ms | +2.6 |

The entire practical parameter range spans about **4 bits**. One extra diceware
word is **12.9 bits**. Tuning Argon2 is worth roughly a third of a single word of
the master password — which is the quantified form of what
[#5](https://github.com/jenujari/ai-hands-on-workspace/issues/5) already concluded
when it made the password, not the keyfile, the wall.

## Recommendation

```
argon2_m = 262144      # KiB = 256 MiB
argon2_t = 2
argon2_p = 1
argon2_version = 0x13
```

- **870 ms** one-shot CLI unlock on the test bed, **256 MiB** peak RSS.
- `p=1` because every implementation on every target platform is single-threaded;
  `p>1` would hand a parallel attacker a free speedup for zero defender benefit.
- `t=2` rather than `t=1`: RFC 9106 blesses `t=1` only at its 2 GiB first-choice
  profile, which the mobile ceiling rules out. `t=2` stays clear of the
  single-pass tradeoff for 236 ms.
- `m=256 MiB` rather than 512: same order of attacker cost (1 bit), but half the
  mobile footprint and 950 ms cheaper per CLI call. 512 MiB does not fit
  comfortably in a 3 GB iPhone's ~900 MB budget.

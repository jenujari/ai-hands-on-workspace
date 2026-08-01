# Rust crypto crate landscape: AEAD, Argon2id, keyfile combination, zeroization, RNG

Research for [#2](https://github.com/jenujari/ai-hands-on-workspace/issues/2) under map [#1](https://github.com/jenujari/ai-hands-on-workspace/issues/1).
Blocks the key-hierarchy tickets (#7, #8).

**Date of survey:** 2026-08-02. All crate versions and release dates were read from the
crates.io registry API (`https://crates.io/api/v1/crates/<name>`) on that date.

**Sourcing rule applied:** only the crates' own docs.rs pages and repositories, the RustCrypto
org repos, RFCs, NIST publications, published audit reports, and the platform vendors' own
documentation (Apple, Google/Android, Google/Tink, Google/Conscrypt, Mozilla, Bouncy Castle,
libsodium). No third-party blog summaries.

**This document does not pick the design.** It ends with the decisions the key-hierarchy ticket
has to make and the facts each one turns on.

---

## 1. Recommendation table

Verdicts are crate-level engineering judgements (is this crate safe to depend on, and does it
survive every target?), not design choices.

| Crate | Version / last release | Audit | musl-static | `no_std` | Mobile first-party equivalent | Verdict |
|---|---|---|---|---|---|---|
| `chacha20poly1305` (XChaCha20-Poly1305) | 0.11.0, 2026-06-28 (prev. stable 0.10.1, 2022-08-10) | NCC Group, Feb 2020, no significant findings — audited the 2019/20 code, not 0.11 | Yes — pure Rust, no C, no runtime CPU deps | Yes (`alloc` optional, default-on) | **None.** Not in CryptoKit, not in Conscrypt. Tink has `XCHACHA20_POLY1305` (Java/Obj-C/Go/Py) | **Viable** |
| `aes-gcm` (AES-256-GCM) | 0.11.0, 2026-06-28 | NCC Group, Feb 2020, no significant findings (same engagement) | Yes — pure Rust; AES-NI/VAES runtime-detected via CPUID | Yes (`alloc` optional) | **Yes, both.** CryptoKit `AES.GCM`; Android/Conscrypt `AES/GCM/NoPadding` | **Viable** |
| `aes-gcm-siv` | **stable 0.11.1, 2022-08-01**; 0.12.0-rc.3 (2026-02-02) still RC | **None for this crate.** Deps (`aes`, `polyval`) covered by the NCC engagement | Yes — pure Rust | Yes | Android/Conscrypt `AES/GCM-SIV/NoPadding`; **not** in CryptoKit; **not** in Tink Obj-C | **Viable with caveats** — 4-year-old stable release, no crate-level audit, iOS gap |
| `argon2` (RustCrypto) | **stable 0.5.3, 2024-01-20**; 0.6.0-rc.8 (2026-03-22) still RC | None published | Yes — pure Rust | Yes, incl. **without `alloc`** | **None first-party.** Bouncy Castle `Argon2BytesGenerator` (Java/Android); libsodium `crypto_pwhash` (iOS via SwiftPM) | **Viable** — but stable line is 2.5 years old and pinned to MSRV 1.65 |
| `hkdf` | 0.13.0, 2026-03-30 | None published | Yes — pure Rust | Yes | **Yes, both.** CryptoKit `HKDF` (SHA256/SHA384); Tink & Bouncy Castle `HKDFBytesGenerator` on Android | **Viable** |
| `blake3` | 1.8.5, 2026-04-25 | None published | **Needs care** — `cc` is a build-dependency; x86_64 default build uses hand-written assembly. `--features pure` forces pure Rust | Yes (`std` default-on, disable-able) | **None.** No RFC either — spec lives in BLAKE3-specs / C2SP | **Viable with caveats** — C toolchain in default build, no audit, no standards track, no mobile platform API |
| `zeroize` | 1.9.0, 2026-06-12 | None published (it is ~200 lines of `write_volatile` + fences) | Yes | Yes | n/a (JVM/Swift have no equivalent guarantee at all) | **Viable, but see §6 — it guarantees far less than people assume** |
| `secrecy` | 0.10.3, **2024-10-09** | None published | Yes | Yes | n/a | **Optional.** A type-level lint, not a memory defense. Slow-moving (no release in ~22 months) |
| `getrandom` | 0.4.3, 2026-06-17 | None published | **Yes — musl is explicitly handled** (see §7) | Yes | Uses `CCRandomGenerateBytes` on iOS, `getrandom(2)` on Android | **Viable — this is the one to use directly** |
| `rand` | 0.10.2 (2026-07-02) and 0.9.5 (2026-07-11) both current | None published | Yes | Yes (`os_rng`, `thread_rng` features) | n/a | **Not needed for this design.** Adds a userspace CSPRNG layer over `getrandom` for no benefit when you only need salts/nonces/keys |

Supporting crates in the same trees, for completeness:
`aes` 0.9.2 (2026-07-27), `chacha20` 0.10.1 (2026-06-24), `poly1305` 0.9.1 (2026-07-08),
`ghash` 0.6.0 (2026-02-28), `polyval` 0.7.3 (2026-07-17), `password-hash` 0.6.1 (2026-04-08),
`rand_core` 0.10.1 (2026-04-13), `subtle` 2.6.1 (2024-06-24), `zeroize_derive` 1.5.0 (2026-06-12).

> **Version churn warning.** RustCrypto did a coordinated 2025–2026 major-version wave. `aes-gcm`
> and `chacha20poly1305` reached 0.11.0 on 2026-06-28 after ~4 years on 0.10.x; MSRV moved to
> 1.85. `aes-gcm-siv` and `argon2` have **not** completed that wave — their newest published
> artifacts are release candidates. Depending on `aes-gcm-siv` or `argon2` today means either
> pinning an old stable (0.11.1 / 0.5.3, on the pre-1.85 trait stack) or depending on an RC.
> Sources: crates.io API for each crate.

---

## 2. AEAD candidates

### 2.1 The audit that exists

There is exactly one published third-party audit covering any of these AEAD crates.

- **NCC Group, "RustCrypto AES/GCM and ChaCha20+Poly1305 Implementation Review", report v1.0,
  2020-02-12, published 2020-02-26.** Commissioned and funded by MobileCoin in December 2019.
  Two consultants, five person-days. Scope was the `aes-gcm` and `chacha20poly1305` crates in
  the RustCrypto/AEADs repo, with SGX enclave usage (and therefore timing side channels) as the
  stated threat context.
  - Report page: <https://research.nccgroup.com/2020/02/26/public-report-rustcrypto-aes-gcm-and-chacha20poly1305-implementation-review/>
  - PDF: <https://research.nccgroup.com/wp-content/uploads/2020/02/NCC_Group_MobileCoin_RustCrypto_AESGCM_ChaCha20Poly1305_Implementation_Review_2020-02-12_v1.0.pdf/>
  - RustCrypto's tracking issue: <https://github.com/RustCrypto/AEADs/issues/87>
- Both crates' READMEs state: *"This crate has received one security audit by NCC Group, with no
  significant findings."*
  <https://github.com/RustCrypto/AEADs/blob/master/aes-gcm/README.md>,
  <https://github.com/RustCrypto/AEADs/blob/master/chacha20poly1305/README.md>
- **Caveat that matters:** the audited code is the 2019/2020 tree. Both crates have since gone
  through 0.9 → 0.10 → 0.11 with backend rewrites (fixslicing, VAES, the `aead` 0.6 trait
  redesign). The audit is evidence of design and review culture, not a certificate on 0.11.0.
- **`aes-gcm-siv` has no crate-level audit.** Its docs say so directly: no independent security
  audits have been performed on the crate; only its dependencies (`aes`, `polyval`) were covered
  by the NCC engagement. <https://docs.rs/aes-gcm-siv/latest/aes_gcm_siv/>

Both audited crates carry the same constant-time caveat, verbatim from their READMEs:
implementations *"are designed to execute in constant time, either by relying on hardware
intrinsics… or using a portable implementation which is only constant time on processors which
implement constant-time multiplication"* and *"It is not suitable for use on processors with a
variable-time multiplication operation (e.g. short circuit on multiply-by-zero /
multiply-by-one, such as certain 32-bit PowerPC CPUs and some non-ARM microcontrollers)."*
None of the four targets in scope (x86_64/aarch64 Linux, aarch64/x86_64 macOS, aarch64 Android,
aarch64 iOS) fall in that hole.

### 2.2 Nonce size and nonce-reuse failure behaviour

| | Nonce | Spec | Failure on nonce reuse |
|---|---|---|---|
| ChaCha20-Poly1305 | 96 bit / 12 B | RFC 8439 (Standards Track) | Catastrophic |
| **X**ChaCha20-Poly1305 | **192 bit / 24 B** | `draft-irtf-cfrg-xchacha-03` — **EXPIRED, never an RFC** | Catastrophic (but reuse is not realistically reachable with random nonces) |
| AES-256-GCM | 96 bit / 12 B recommended | NIST SP 800-38D | Catastrophic, and worse than ChaCha's — leaks the authentication key |
| AES-256-GCM-SIV | 96 bit / 12 B | RFC 8452 (Informational) | **Degraded, not catastrophic** — leaks only whether two messages were equal |

**ChaCha20-Poly1305 (RFC 8439 §4):** *"If a nonce is repeated, then both the one-time Poly1305
key and the keystream are identical between the messages. This reveals the XOR of the
plaintexts…"* — and, because the Poly1305 one-time key repeats, an attacker who sees two
messages under one nonce can forge. RFC 8439 also notes a single (key, nonce) pair covers 2^32
blocks (~256 GB) of keystream.
<https://www.rfc-editor.org/rfc/rfc8439.html>

**XChaCha20-Poly1305:** the 24-byte nonce is the whole point — at 192 bits, uniformly random
per-record nonces have negligible collision probability, so no counter, no state, and no
"who wrote last" coordination is needed. The construction is HChaCha20 key-derivation followed
by ordinary ChaCha20-Poly1305. Its **specification status is the weak point**: IETF datatracker
lists `draft-irtf-cfrg-xchacha` as *"no longer active"*, a *"Dead IRTF Document"* in Expired IESG
state, latest revision `-03` (2020-01-10). It never became an RFC.
<https://datatracker.ietf.org/doc/draft-irtf-cfrg-xchacha/>
It is nonetheless the default AEAD in libsodium, which documents `crypto_aead_xchacha20poly1305_ietf`
with a 192-bit nonce and says: *"If the target CPU has hardware AES acceleration… AEGIS-256 is
the safest choice. If not, use XChaCha20-Poly1305-IETF."*
<https://doc.libsodium.org/secret-key_cryptography/aead>

**AES-256-GCM (NIST SP 800-38D):** two hard numbers the design has to respect.
- §5.2.1.1: *"For IVs, it is recommended that implementations restrict support to the length of
  96 bits, to promote interoperability, efficiency, and simplicity of design."*
- §8.3, Constraints on the Number of Invocations, for the RBG-based (i.e. random) IV construction
  at any IV length: *"The total number of invocations of the authenticated encryption function
  shall not exceed 2^32… including all IV lengths and all instances of the authenticated
  encryption function with the given key."*
  <https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-38d.pdf>

  That 2^32 is a **per-key** budget across every device and every rewrite. With random 96-bit
  nonces, collision probability reaches ~2^-32 at 2^32 encryptions. Under the map's decided sync
  model — last-writer-wins dumb file sync, plus restore-from-a-conflict-copy as the recovery
  path — a deterministic counter cannot be guaranteed monotonic across devices, so the
  deterministic construction (the one exempt from the 2^32 limit) is not available without extra
  machinery. NIST Appendix A spells out why reuse is fatal: CTR-mode keystream reuse plus
  malleability, which is exactly why GCM bolts on authentication — and GHASH's authentication key
  is itself recoverable from two messages sharing a nonce.

**AES-256-GCM-SIV (RFC 8452):** the abstract's claim is that these constructions *"do not fail
catastrophically if a nonce is repeated"*; concretely, *"encrypting two messages with the same
nonce only discloses whether the messages were equal or not. This is the minimum amount of
information that a deterministic algorithm can leak."* The authors are explicit that this is
insurance, not licence: *"We stress that the nonce misuse-resistance property is not intended to
be coupled with intentional nonce reuse; rather, such schemes provide the best possible security
in the event of nonce reuse."* Published limits for adversary advantage ≤ 2^-32 with **random**
nonces: 2^32 messages of ≤8 GiB, 2^48 messages of ≤32 MiB, or 2^64 messages of ≤128 KiB — i.e.
for password-record-sized plaintexts the message budget is effectively unbounded. Per-message
caps: 2^36 − 31 bytes of plaintext and of AAD.
<https://www.rfc-editor.org/rfc/rfc8452.html>
The Rust crate reports decryption throughput equal to AES-GCM and encryption "marginally slower".
<https://docs.rs/aes-gcm-siv/latest/aes_gcm_siv/>

> For a password store the leak "these two records are byte-identical" is not nothing — two
> entries sharing a password become visible — but it is a metadata leak of the same family the
> map already accepted (plaintext folder/entry/user names).

### 2.3 Hardware acceleration on the targets

Everything below is from the crates' own docs.

**`aes` 0.9.x backends** (<https://docs.rs/aes/latest/aes/>):
- x86 / x86_64: AES-NI, plus VAES. **Runtime detection is enabled by default** (CPUID-based, via
  `cpufeatures` — no libc call, so it works in a static musl binary). Forcing at compile time:
  `RUSTFLAGS=-Ctarget-feature=+aes,+ssse3`; VAES additionally needs
  `--cfg aes_backend="avx256"` or `"avx512"`.
- aarch64: ARMv8 Cryptography Extensions, **Rust 1.61+**, *"On Linux and macOS, hardware
  intrinsics are autodetected at runtime"*. Other platforms need `+aes` via RUSTFLAGS.
  → macOS arm64 and Linux arm64 get it automatically. **Android arm64 and iOS arm64 are neither
  "Linux" nor "macOS" for this check**, so a mobile reader that wants AES-NI-class speed from the
  Rust `aes` crate must set the target feature explicitly (safe in practice: ARMv8-A crypto
  extensions are effectively universal on 64-bit Android/iOS devices, but it is a build flag you
  must not forget).
- Fallback: *"a constant-time pure Rust implementation based on fixslicing"* — correct but an
  order of magnitude slower.
- *"runtime detection is not possible on SGX targets"* (not in scope here, noted for completeness).

**`chacha20` / `chacha20poly1305`** (<https://docs.rs/chacha20poly1305/latest/chacha20poly1305/>):
AVX2 acceleration on x86/x86_64; portable implementation elsewhere. ChaCha20 is designed to be
fast in plain 32-bit ARM/x86 integer code, so the *absence* of acceleration costs far less than
it does for AES. This is the classic reason libsodium recommends XChaCha20-Poly1305 wherever AES
hardware is not guaranteed — and it also documents that it will not ship a software AES-GCM at
all: *"The current implementation of this construction is hardware-accelerated and requires the
Intel AES-NI extensions, or the ARM Crypto extensions… There are no plans to support non
hardware-accelerated implementations of AES-GCM."*
<https://doc.libsodium.org/secret-key_cryptography/aead>

For this application the throughput argument is close to irrelevant — records are a few hundred
bytes and the unlock cost is dominated by Argon2, not the AEAD. The acceleration facts matter
only as a build-configuration hazard (the aarch64 target-feature flag), not as a performance
tiebreaker.

### 2.4 Realistic reimplementability on Android / iOS

Verified against the vendors' own docs.

| Primitive | Apple (CryptoKit, iOS 13+/macOS 10.15+) | Android (Conscrypt / JCA) | Google Tink | Notes |
|---|---|---|---|---|
| AES-256-GCM | **Yes** — `AES.GCM`, default 12-byte nonce | **Yes** — `AES/GCM/NoPadding`, `AES_256/GCM/NoPadding` | Yes, all languages | Only option with first-party APIs on both platforms |
| ChaCha20-Poly1305 (12 B nonce) | **Yes** — `ChaChaPoly`, nonce is **exactly 12 bytes** | **Yes** — `ChaCha20/Poly1305/NoPadding` | Yes | RFC 8439 variant only |
| **X**ChaCha20-Poly1305 (24 B nonce) | **No** | **No** | **Yes** — `XCHACHA20_POLY1305` in Java, Obj-C, Go, Python, C++/BoringSSL | Reachable on both platforms only via Tink or libsodium |
| AES-GCM-SIV | **No** | **Yes** — Conscrypt lists `AES/GCM-SIV/NoPadding` | Java (requires Conscrypt as JCE provider), C++/BoringSSL, Go, Python — **not Obj-C** | The iOS gap is the real problem |

Sources: <https://developer.apple.com/documentation/cryptokit>;
`swift-crypto` (Apple's own open-source CryptoKit implementation) `Sources/Crypto/AEADs/Nonces.swift`,
which validates `data.count != ChaChaPoly.nonceByteCount` against 12 and documents AES.GCM's
default 12-byte nonce — <https://github.com/apple/swift-crypto>;
<https://github.com/google/conscrypt/blob/master/CAPABILITIES.md>;
<https://developers.google.com/tink/supported-key-types>;
<https://developers.google.com/tink/aead>.

**Bottom line for the mobile reader:** if the reader is written in Kotlin/Swift against platform
crypto, AES-256-GCM is the only choice with no third-party dependency on either OS. If the reader
is a **UniFFI-wrapped Rust core**, all three are equally available and this whole column stops
mattering. UniFFI (Mozilla) generates bindings from Rust with **full feature support for Kotlin
and Swift** (Python too; Ruby partial); it explicitly does not solve shipping/packaging, only the
binding layer. <https://mozilla.github.io/uniffi-rs/latest/>

---

## 3. Argon2id — RustCrypto `argon2`

`argon2` 0.5.3 (2024-01-20, MSRV 1.65) is the current **stable**; 0.6.0-rc.8 (2026-03-22) is the
in-flight rewrite on MSRV 1.85. Repo: <https://github.com/RustCrypto/password-hashes>.
Pure Rust. Implements Argon2d, Argon2i and **Argon2id (the crate default)**, and both
`ARGON2_VERSION_10` and `0x13`. *"Support is provided for embedded (i.e. `no_std`) environments,
including ones without `alloc` support."* No published audit.
<https://docs.rs/argon2/latest/argon2/>

### 3.1 Parameter surface

From `argon2::Params` (<https://docs.rs/argon2/latest/argon2/struct.Params.html>):

```rust
pub const fn new(m_cost: u32, t_cost: u32, p_cost: u32, output_len: Option<usize>) -> Result<Self>
```

| Constant | Value |
|---|---|
| `DEFAULT_M_COST` | `19456` (19 MiB) |
| `DEFAULT_T_COST` | `2` |
| `DEFAULT_P_COST` | `1` |
| `DEFAULT_OUTPUT_LEN` | `32` |
| `MIN_M_COST` / `MAX_M_COST` | `8` / `u32::MAX` |
| `MIN_T_COST` / `MAX_T_COST` | `1` / `u32::MAX` |
| `MIN_P_COST` / `MAX_P_COST` | `1` / `0xFFFFFF` |
| `MIN_OUTPUT_LEN` / `MAX_OUTPUT_LEN` | `4` / `0xFFFFFFFF` |

`m_cost` is in **1 KiB blocks**. `ParamsBuilder` also carries `KeyId` and `AssociatedData`.

**Secret / pepper is supported:**
`Argon2::new_with_secret(secret, algorithm, version, params)` (bounded by `MAX_SECRET_LEN`).
This is Argon2's own `K` parameter from the spec — the keyfile can be fed *into* the memory-hard
function rather than mixed in afterwards. <https://docs.rs/argon2/latest/argon2/struct.Argon2.html>

### 3.2 PHC string format

Via the `password-hash` crate (0.6.1, 2026-04-08, RustCrypto/traits), `argon2` emits and parses
the PHC string format: `$argon2id$v=19$m=19456,t=2,p=1$<b64 salt>$<b64 hash>`.

**Two facts the key-hierarchy ticket needs:**
1. The PHC string encodes the **algorithm, version and all three cost parameters**, so storing it
   in the DB makes the KDF parameters self-describing and lets them be raised later without a
   schema migration or a format version bump.
2. The PHC string **cannot carry the secret/pepper** (by design — the whole point is that `K` is
   not stored). If the keyfile is used as Argon2's `secret`, the PHC string is a parameter record
   only, and verification requires the caller to re-supply the keyfile. It is also worth noting
   that PHC's `keyid`/`data` fields exist but are *not* the secret.

### 3.3 Memory allocation behaviour

Two entry points, and the difference matters for the mobile reader:

- `hash_password_into(pwd, salt, out)` — requires the `alloc` feature; the crate allocates the
  `m_cost` KiB working buffer internally, on the heap, per call.
- `hash_password_into_with_memory(pwd, salt, out, memory_blocks: &mut [Block])` — **no `alloc`
  required**; the caller owns the buffer. The docs: *"Users with the `alloc` feature enabled can
  use `hash_password_into` to have it allocated for them. `no_std` users on 'heapless' targets can
  use an array of the `Block` type to stack allocate this buffer."*

`Block` is 1 KiB, so `m_cost = 65536` ⇒ a 64 MiB slice of `Block`. Caller-supplied memory means
the buffer can be allocated once, reused, and **zeroized deterministically** — relevant to §6,
because the Argon2 working memory transiently contains material derived from the master password.

<https://docs.rs/argon2/latest/argon2/struct.Argon2.html>

### 3.4 Parameter choice, and phone viability

**RFC 9106 §4 (Argon2, Informational, the current spec of record):**
- *"If you do not know the difference between the types or you consider side-channel attacks to
  be a viable threat, choose Argon2id."*
- First recommended option: *"Argon2id with t=1 iteration, p=4 lanes, m=2^21 (2 GiB of RAM),
  128-bit salt, and 256-bit tag size."*
- Second recommended option, for memory-constrained environments: *"Argon2id with t=3 iterations,
  p=4 lanes, m=2^16 (64 MiB of RAM), 128-bit salt, and 256-bit tag size."*

<https://www.rfc-editor.org/rfc/rfc9106.html>

**Reference points:**
- RustCrypto's `Params::DEFAULT` = m=19456 (19 MiB), t=2, p=1 — well below RFC 9106's *second*
  option. It is a conservative "works everywhere" default, not a hardened one.
- libsodium's tiers: `INTERACTIVE` ≈ 64 MiB, `MODERATE` ≈ 256 MiB (~0.7 s on a 2.8 GHz Core i7),
  `SENSITIVE` ≈ 1024 MiB (~3.5 s). <https://doc.libsodium.org/password_hashing/default_phf>

**Phone viability.** The controlling fact is that the read-only mobile reader must derive the
*same* key from the *same* parameters — so whatever tier is chosen is pinned by the weakest device
that must unlock the DB, not by the desktop.
- 64 MiB (RFC 9106 option 2 / libsodium `INTERACTIVE`) is a well-established mobile-safe tier and
  is what libsodium ships for interactive use.
- 2 GiB (RFC 9106 option 1) is not viable on a phone. On Android a large native allocation risks
  the low-memory killer even though native (NDK/Rust) allocations bypass the managed-heap limit;
  on iOS, exceeding the jetsam limit terminates the app outright.
- `p=4` costs nothing on a phone (all 64-bit Android/iOS devices are multicore), and RFC 9106
  standardises on 4 lanes for both options. Note that RustCrypto's implementation is
  single-threaded regardless of `p_cost` unless you drive lanes yourself — `p` still changes the
  *derived key*, so it is a compatibility-critical parameter, but it does not automatically buy
  wall-clock speed.
- Store the parameters in the DB (PHC string or explicit columns) so the tier can be raised on
  desktop-only deployments later.

### 3.5 Argon2 on Android / iOS

| Platform | Argon2 available? | How |
|---|---|---|
| Apple (Swift) | **No first-party API.** CryptoKit ships AEADs, HKDF and SHA-2 and *no* password hashing at all — no Argon2, no scrypt, no PBKDF2 | libsodium `crypto_pwhash` (Argon2id since 1.0.15) via SwiftPM/CocoaPods, or a Rust core |
| Android (Kotlin/Java) | **No first-party API.** JCA `SecretKeyFactory` offers PBKDF2/PBE only | **Bouncy Castle `Argon2BytesGenerator`** — pure Java, exposes `ARGON2_d/i/id`, `ARGON2_VERSION_10/13`, and a Builder with `withSecret()`, `withAdditional()`, `withMemoryAsKB()`, `withIterations()`, `withParallelism()`, `withVersion()` |

Sources: <https://developer.apple.com/documentation/cryptokit>;
<https://developer.android.com/privacy-and-security/cryptography>;
<https://github.com/bcgit/bc-java/blob/main/core/src/main/java/org/bouncycastle/crypto/params/Argon2Parameters.java>;
<https://doc.libsodium.org/password_hashing/default_phf>.

Note the asymmetry if the keyfile is used as Argon2's **secret**: Bouncy Castle exposes
`withSecret()`, but **libsodium's `crypto_pwhash` has no secret/key parameter**. A native-Swift
reader built on libsodium therefore could not reproduce an Argon2-with-secret derivation. A
Rust core via UniFFI has no such gap.

---

## 4. Keyfile combination primitives

The keyfile is a second factor held outside the DB. Two published, boring ways to fold it into
the key hierarchy, plus a third that is fast but unstandardised.

### 4.1 `hkdf` — RFC 5869

`hkdf` 0.13.0 (2026-03-30, MSRV 1.85), <https://github.com/RustCrypto/KDFs>. Pure Rust, `no_std`,
generic over any `digest` hash. API: `Hkdf::new(salt, ikm)` (extract), `Hkdf::from_prk(prk)`
(skip extract when the input is already a uniformly random key), `expand(info, okm)`,
`expand_multi_info`. Max output is 255 × HashLen (8160 bytes for SHA-256). No published audit —
but it is a thin, heavily-used wrapper over `hmac` + `sha2`, and RFC 5869 is Standards Track.
<https://docs.rs/hkdf/latest/hkdf/>, <https://www.rfc-editor.org/rfc/rfc5869>

Both placements of the keyfile are RFC-legal: RFC 5869 permits a **secret** salt to
`HKDF-Extract` and permits secret IKM. `expand`'s `info` field is the natural place for domain
separation between subkeys (record key vs. index key vs. future purposes).

**Mobile:** CryptoKit ships `HKDF` (SHA256/SHA384) first-party on iOS; Android gets it from Tink
or Bouncy Castle's `HKDFBytesGenerator`. This is the most portable of the three options.

### 4.2 BLAKE3 keyed hashing

`blake3` 1.8.5 (2026-04-25), <https://github.com/BLAKE3-team/BLAKE3>. Three modes:

- `hash(input) -> [u8; 32]`
- `keyed_hash(key: &[u8; 32], input) -> [u8; 32]` — the C2SP spec: *"can be used whenever a
  pseudorandom function (PRF) or message authentication code (MAC) is needed"* and as a DRBG.
  The Rust docs warn that constant-time comparison of the resulting `Hash` is *"almost always a
  security requirement"* — do not compare MACs as raw bytes.
- `derive_key(context: &str, key_material: &[u8]) -> [u8; 32]` — an HKDF substitute. Context must
  be *"hardcoded, globally unique, and application-specific"*, format
  `"[application] [commit timestamp] [purpose]"`.

**Explicit warning in both the crate docs and the C2SP spec:** *"BLAKE3 is not a password hash,
and `derive_key` should never be used with passwords."* / *"BLAKE3 must not be used as a
password-based hash function or password-based key derivation function."* It is a **post-Argon2**
combiner only.

Security level: *"BLAKE3 with an output of at least 32 bytes offers a security level of at least
128 bits for all its security goals."* Design reduced the compression-function rounds from
BLAKE2's 10 to 7.

Sources: <https://docs.rs/blake3/latest/blake3/fn.keyed_hash.html>,
<https://docs.rs/blake3/latest/blake3/fn.derive_key.html>,
<https://github.com/C2SP/C2SP/blob/main/BLAKE3.md>,
<https://github.com/BLAKE3-team/BLAKE3-specs>.

**Costs to be honest about:**
- **No RFC, no NIST document.** The spec is the BLAKE3 team's paper plus a C2SP *editor's working
  copy*. BLAKE2 has RFC 7693; BLAKE3 has nothing equivalent.
- **No published third-party audit.**
- **Build hazard for static musl.** `blake3`'s `Cargo.toml` lists `cc = "1.1.12"` as a
  build-dependency, and *"By default on x86_64, this crate uses Samuel Neves' hand-written
  assembly implementations for SSE4.1, AVX2, and AVX-512."* The `pure` feature forces pure Rust;
  `prefer_intrinsics` switches to intrinsics. NEON *"does not participate in dynamic feature
  detection, which is currently x86-only"* — non-AArch64 ARM needs the `neon` feature explicitly.
  A `x86_64-unknown-linux-musl` build therefore needs either a musl-targeting C/asm toolchain or
  `--features pure`. <https://github.com/BLAKE3-team/BLAKE3/blob/master/Cargo.toml>
- **No mobile platform API.** Neither CryptoKit nor Conscrypt/JCA nor Tink offers BLAKE3. A native
  Kotlin/Swift reader would need a third-party port.

### 4.3 Comparison for this specific use

| | `hkdf` (HMAC-SHA-256) | BLAKE3 `keyed_hash` / `derive_key` | Argon2 `secret` (`new_with_secret`) |
|---|---|---|---|
| Standard | RFC 5869, Standards Track | BLAKE3 paper + C2SP working copy | RFC 9106 §3.1 parameter `K` |
| Audit | none for the crate; primitive is 15+ years deployed | none | none |
| Keyfile is | mixed **after** Argon2 (or as extract salt) | mixed **after** Argon2 | mixed **inside** the memory-hard function |
| GPU-attacker effect | attacker who lacks the keyfile must still break Argon2 first, then guess the keyfile — but if the keyfile leaks, the password alone is the barrier | same | keyfile is a *pepper*: without it, the attacker cannot even run the Argon2 candidate check |
| Domain separation | native (`info`) | native (`context`) | not applicable — one output |
| iOS first-party | **Yes** (CryptoKit HKDF) | No | No (and libsodium can't do it either) |
| Android first-party | Tink / Bouncy Castle | No | Bouncy Castle `withSecret()` |
| musl-static | clean pure Rust | needs `pure` feature or C toolchain | clean pure Rust |

---

## 5. Zeroization — what `zeroize` and `secrecy` actually guarantee

Be blunt: this section is the one where the gap between what the crates promise and what people
assume is widest. It is also, per map #1, *outside the stated threat model* (the attacker holds a
copy of the `.db` file; malware on an unlocked device is explicitly out of scope). Treat it as
cheap hygiene, not as a control.

### 5.1 `zeroize` 1.9.0 (2026-06-12)

**The one guarantee**, verbatim from the crate docs: *"the zeroing operation can't be 'optimized
away' by the compiler, as ensured by LLVM's volatile semantics."* Implemented with
`core::ptr::write_volatile` plus atomic memory fences — no compiler-specific tricks, no unstable
features, stable Rust. The Unsafe Code Guidelines WG resolved the earlier concern about mixing
volatile and non-volatile accesses; the crate's specific pattern is considered well-defined.

**What it explicitly does not guarantee** (all from the same docs):
- **Microarchitectural leaks.** *"there is still potential for microarchitectural attacks (ala
  Spectre/Meltdown) to leak 'zeroized' secrets through covert channels"* — flaws in the hardware,
  outside the crate's scope.
- **Registers.** Clearing registers needs inline assembly or rustc support; declared out of scope.
- **`mlock()` / `mprotect()`.** *"explicitly out-of-scope for this crate."* Nothing here stops the
  key from being written to swap, a hibernation image, or a core dump.
- **Stack spills.** Heap storage is recommended to reduce copies, but *"stack spilling and other
  optimizations may leave temporary copies of data from the heap on the stack."*
- **Prior copies in reallocated buffers.** `Vec`, `String` and `CString` zeroize their whole
  backing capacity, but *"cannot guarantee copies of the data were not previously made by buffer
  reallocation."* You must size the buffer correctly up front and never let it grow.
- **Rust's own move semantics.** Every non-`Copy` move is a `memcpy`; the source bytes are simply
  abandoned. `zeroize` can only wipe the location it is pointed at.

Practical consequences for this design, stated plainly:
- Reading the keyfile with `std::fs::read` produces a `Vec<u8>` whose growth-reallocation history
  is unreachable. Stat the file, `Vec::with_capacity(len)` (or a fixed array), read once.
- Argon2's `m_cost` KiB working buffer holds password-derived material.
  `hash_password_into_with_memory` gives you an owned `&mut [Block]` you can wipe; the `alloc`
  path does not hand you the buffer.
- The TUI holding a derived key for the session (a decided-up-front UX choice) means the key is
  resident for minutes-to-hours. `zeroize` on drop does not change that; `mlock` would, and is
  out of scope for the crate.
- Nothing in Rust prevents the OS from paging the key out. If that matters, it is an
  `mlock`/`madvise(MADV_DONTDUMP)` decision, not a crate decision.

<https://docs.rs/zeroize/latest/zeroize/>, <https://github.com/RustCrypto/utils/tree/master/zeroize>

### 5.2 `secrecy` 0.10.3 (2024-10-09)

Maintained by iqlusioninc (<https://github.com/iqlusioninc/crates/tree/main/secrecy>), depends on
and re-exports `zeroize`. No release in ~22 months as of this survey.

What it provides: `SecretBox<S>` (aliases `SecretString`, `SecretSlice`) that *"attempts to limit
accidental exposure and ensure secrets are wiped from memory when dropped"*, and the
`ExposeSecret` / `ExposeSecretMut` traits that make access *"explicit and easy-to-audit"*. No
`Debug` impl, and no `Serialize` by default (`Deserialize` is supported) so secrets do not fall
into logs or serialisers by accident.

What it does not provide, verbatim: *"Presently this crate favors a simple, `no_std`-friendly,
safe implementation and does not provide more advanced memory protection mechanisms e.g. ones
based on `mlock(2)`/`mprotect(2)`."*

**Honest framing:** `secrecy` is a *type-level lint*. Its value is that `.expose_secret()` shows
up in `git grep` and in code review; every memory guarantee it has is `zeroize`'s, with all of
`zeroize`'s caveats. It is worth adopting for the ergonomics; it is not a defence against
anything in or out of this threat model.

<https://docs.rs/secrecy/latest/secrecy/>

---

## 6. RNG on musl and on mobile

### 6.1 `getrandom` 0.4.3 (2026-06-17)

<https://docs.rs/getrandom/latest/getrandom/>, <https://github.com/rust-random/getrandom>.
MSRV 1.85. This is the crate every other one (including `rand` and `chacha20poly1305`'s
`getrandom` default feature) bottoms out on.

**Per-target backends** (from the crate's Supported Targets table):

| Target | Mechanism |
|---|---|
| `*-linux-*` (incl. Android) | *"getrandom system call if available, otherwise /dev/urandom after successfully polling /dev/random"* |
| `*-apple-darwin` | `getentropy` |
| `*-apple-{ios,tvos,watchos}` | `CCRandomGenerateBytes` |

**musl-static:** explicitly handled. The docs state the `/dev/urandom` fallback is compiled in
*"only if either `target_env` is `musl`, or `target_arch` is one of the following: aarch64, arm,
powerpc, powerpc64, s390x, x86, x86_64"* — so a musl target gets the fallback **by construction**,
independent of architecture, precisely because musl's `getrandom(3)` wrapper cannot be assumed.
The default path needs Linux 3.17+ / Android API 23+ for the syscall, and degrades to
`/dev/urandom` below that.

If you want to eliminate libc from the entropy path entirely in a fully-static binary, the
`linux_raw` opt-in backend issues **raw assembly syscalls instead of going through libc**. Opt-in
backends are selected with `--cfg getrandom_backend="…"` via RUSTFLAGS or `.cargo/config.toml`:
`linux_getrandom` (syscall only, no `/dev/urandom` fallback), `linux_raw`, `rdrand`, `rndr`
(AArch64 RNDR), `efi_rng`, `windows_legacy`, `custom`, `unsupported`.

**Blocking / early boot:** on the fallback path the crate *"first poll[s] /dev/random and only
switch[es] to /dev/urandom once this has succeeded"*, so it will not hand out low-entropy bytes
during early boot. For a desktop/TUI password manager this never triggers.

### 6.2 `rand`

Two current lines: `rand` 0.10.2 (2026-07-02, MSRV 1.85) and `rand` 0.9.5 (2026-07-11, MSRV
1.63), on `rand_core` 0.10.1. `rand` 0.10 depends on `rand_core ^0.10`, optionally `getrandom
^0.4` (the `os_rng` path) and `chacha20 ^0.10` (the CSPRNG behind `ThreadRng`). `CryptoRng` is
documented as *"a marker trait for securely unpredictable infallible RNGs"*, with `TryCryptoRng`
for the fallible variant. `no_std` supported via feature flags (`std`, `os_rng`, `thread_rng`,
`getrandom`). <https://docs.rs/rand/latest/rand/>

**For this design, `rand` is not needed.** Salts, nonces and keys are generated a handful of times
per operation; `getrandom::fill()` is the direct, unbuffered path to the OS CSPRNG with no
userspace state, no fork-safety question, and one fewer crate in the trust set. `rand`'s value is
distributions and speed for bulk sampling, neither of which this application has — the one place
it might appear is a password generator (listed as "not yet specified" in map #1), and even
there rejection sampling on top of `getrandom` is sufficient.

Note that the AEAD crates pull `getrandom` in themselves: `chacha20poly1305` 0.11's default
features are `alloc` **and `getrandom`**, which is what backs `KeyInit::generate_key` /
`AeadCore::generate_nonce`. <https://docs.rs/crate/chacha20poly1305/latest/features>

### 6.3 Mobile

- **iOS:** `CCRandomGenerateBytes` (CommonCrypto). Works from a Rust core with no extra
  entitlements. A native Swift reader would use `SystemRandomNumberGenerator` /
  `SecRandomCopyBytes`.
- **Android:** the same `getrandom(2)` syscall path as any Linux target (API 23+). A native Kotlin
  reader would use `java.security.SecureRandom()` with no explicit provider — Android's own docs
  deprecate `SecureRandom.getInstance("SHA1PRNG", "Crypto")`, which throws
  `NoSuchProviderException` on API 28+. <https://developer.android.com/privacy-and-security/cryptography>

---

## 7. Platform / build viability summary

**Target tiers** (<https://doc.rust-lang.org/rustc/platform-support.html>):
`x86_64-apple-darwin` and `aarch64-apple-darwin` are **Tier 2 with host tools**;
`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `aarch64-linux-android` and
`aarch64-apple-ios` are **Tier 2 without host tools**. All have full `std`. musl targets are
against musl 1.2.5.

**Static musl:** every crate in the recommendation table is pure Rust with no C dependency
**except `blake3`**, which carries `cc` as a build-dependency and defaults to hand-written x86_64
assembly. That is solvable (`--features pure`, or a musl C toolchain), but it is a real constraint
and worth weighing when BLAKE3 is being considered purely as a key-combiner where HKDF would do.
(The other C dependency in the eventual project — `libsqlite3-sys` bundled — is out of this
ticket's scope but is the same class of problem and will need the same toolchain either way,
which weakens the argument against BLAKE3 somewhat.)

**Runtime CPU detection under static linking:** `aes`'s x86 detection is CPUID-based via
`cpufeatures` and does not need libc, so AES-NI still engages in a static musl binary. `aarch64`
autodetection is gated on Linux/macOS; Android and iOS need `-Ctarget-feature=+aes` set
explicitly if the Rust `aes` backend is used there.

**Mobile path:** UniFFI has full Kotlin and Swift support and is Mozilla-maintained
(<https://mozilla.github.io/uniffi-rs/latest/>). Given that (a) Argon2id has **no** first-party
API on either mobile OS, (b) XChaCha20-Poly1305 has none either, and (c) BLAKE3 has none, a
**UniFFI-wrapped Rust core is the realistic mobile path for every candidate design in this
document** — with the single exception of a design built entirely from AES-256-GCM +
HKDF-SHA-256 + Bouncy-Castle/libsodium Argon2, which is the only combination a native
Kotlin/Swift reader could reproduce without a Rust core, and even that needs a third-party Argon2
on both platforms.

---

## 8. The choices the key-hierarchy ticket must make

Three coupled decisions. Facts for each are above; none is picked here.

### Choice A — record AEAD and nonce discipline

The deciding constraint is the map's already-decided sync model: **dumb file sync,
last-writer-wins, and "restore the sync tool's conflict copy" as the recovery path**. That makes a
monotonic per-key nonce counter unenforceable — two devices can independently advance the same
counter, and a restore can rewind it. So the choice is really "how do you survive a nonce
collision you cannot prevent".

1. **XChaCha20-Poly1305, random 192-bit nonce per record.**
   *For:* collision probability is negligible at any realistic record count, so no counter, no
   cross-device coordination, no state. Audited crate (2020, no significant findings). Pure Rust,
   clean static musl, no hardware dependency — the software fallback is fast, which matters for
   the low-end phone. Battle-tested as libsodium's default.
   *Against:* the spec is an **expired IRTF draft that never became an RFC**. No first-party API
   on iOS or Android — Tink or libsodium or a Rust core. Reuse remains catastrophic if the nonce
   source is ever broken (e.g. a bad RNG on a restored VM image).

2. **AES-256-GCM, 96-bit nonce.**
   *For:* the only candidate with a first-party API on **both** mobile OSes (CryptoKit `AES.GCM`,
   Conscrypt `AES/GCM/NoPadding`), which is the only route to a mobile reader with no Rust core.
   Audited crate. NIST-specified. Hardware-accelerated everywhere in scope.
   *Against:* 96 bits is too small for carefree random nonces. NIST SP 800-38D §8.3 caps
   random-IV usage at **2^32 invocations per key**, and reuse is the worst failure of the three —
   it leaks the GHASH authentication key, enabling forgery, not just plaintext XOR. Making this
   safe requires either a per-record fresh key (a nonce-collision-proof hierarchy) or a counter
   the sync model cannot guarantee.

3. **AES-256-GCM-SIV, 96-bit nonce.**
   *For:* engineered for exactly this failure mode. RFC 8452: repeating a nonce *"only discloses
   whether the messages were equal or not"*. For password-record-sized plaintexts the message
   budget is effectively unbounded (2^64 messages ≤128 KiB at advantage 2^-32). Decryption as fast
   as GCM.
   *Against:* **the crate is the weak link** — stable is 0.11.1 from 2022-08-01, 0.12 is still an
   RC, and the crate itself has **no audit** (only its `aes`/`polyval` deps were covered). No
   CryptoKit API and **not in Tink Obj-C**, so the iOS reader has no non-Rust route at all. Leaks
   "these two records are identical", which for a password store means "these two entries share a
   password".

### Choice B — how the keyfile enters the key hierarchy

1. **Keyfile as Argon2's `secret` (pepper), via `Argon2::new_with_secret`.**
   *For:* strongest against the stated threat model. An attacker holding only the `.db` cannot
   even *test* a password guess without the keyfile — the memory-hard work is unusable to them.
   RFC 9106 parameter `K`; one primitive instead of two.
   *Against:* the PHC string cannot encode the secret, so the stored record is parameters-only and
   verification always requires the keyfile (no "wrong password" vs "wrong keyfile"
   distinguishability — arguably a feature). Bouncy Castle supports `withSecret()`, but
   **libsodium's `crypto_pwhash` does not expose a secret parameter at all**, so a native-Swift
   reader on libsodium could not reproduce this derivation. Effectively forces the Rust-core
   mobile path.

2. **Keyfile combined after Argon2 with HKDF-SHA-256 (RFC 5869).**
   *For:* Standards Track; the most portable option by a wide margin — CryptoKit ships `HKDF`
   first-party on iOS, Tink and Bouncy Castle provide it on Android. `info` gives free domain
   separation for multiple subkeys (record key, index key, future purposes). Clean pure Rust,
   trivially static-musl-safe. Keyfile can go in as extract-salt or as part of the IKM; both are
   RFC-legal.
   *Against:* the keyfile is mixed *after* the memory-hard step, so an attacker who obtains **both**
   the DB and the keyfile is back to Argon2-alone strength — the same as option 1 in that case,
   but option 1 additionally denies offline guessing when only the DB leaks. Adds `hmac` + `sha2`
   to the dependency set (unaudited, but RFC-specified and universally deployed).

3. **Keyfile combined after Argon2 with BLAKE3 `keyed_hash` / `derive_key`.**
   *For:* one dependency covering combining, domain separation (`context`) and any hashing the
   schema needs; fast; the C2SP spec explicitly blesses `keyed_hash` as a PRF/MAC and `derive_key`
   as an HKDF substitute.
   *Against:* **no RFC and no published audit**; the spec is a paper plus a C2SP editor's working
   copy. `cc` build-dependency and default x86_64 assembly complicate the static-musl build
   (`--features pure` fixes it at a speed cost). **No mobile platform API on either OS.** The
   crate docs themselves forbid the tempting shortcut: *"`derive_key` should never be used with
   passwords"* — it is strictly a post-Argon2 combiner. Against HKDF it buys speed this
   application does not need, and pays in standardisation and portability.

### Choice C — the Argon2id parameter tier (and where it is stored)

Not a "which crate" question but a hierarchy question, because **the mobile reader must derive the
same key from the same parameters**, so the tier is pinned by the weakest device that must unlock
the store.

- **RFC 9106 option 1** — t=1, p=4, m=2^21 (**2 GiB**): infeasible on a phone (jetsam on iOS,
  low-memory killer on Android). Only viable if the mobile reader is dropped.
- **RFC 9106 option 2 / libsodium `INTERACTIVE`** — t=3, p=4, m=2^16 (**64 MiB**): the documented
  memory-constrained recommendation, and the tier libsodium ships for interactive use. The natural
  ceiling if a phone must unlock.
- **RustCrypto `Params::DEFAULT`** — t=2, p=1, m=19456 (**19 MiB**): safe everywhere, but below
  RFC 9106's own memory-constrained recommendation. Against a GPU/ASIC offline attacker — the
  stated threat model — this is the weakest of the three by a wide margin.

Two sub-decisions ride along:
- **Storage format:** PHC string (`$argon2id$v=19$m=,t=,p=$salt$hash`, self-describing, raisable
  later without a format change) versus explicit schema columns. PHC is supported out of the box
  via `password-hash` 0.6.1 and cannot leak the pepper.
- **Allocation:** `hash_password_into` (needs `alloc`, crate owns the buffer) versus
  `hash_password_into_with_memory` (caller owns an `&mut [Block]`, 1 KiB each, and can reuse and
  zeroize it). The second is the only one that lets you wipe the Argon2 working memory
  deterministically.

---

## 9. Sources

Crate metadata (versions, release dates, MSRV, features, dependencies): crates.io registry API and
docs.rs, queried 2026-08-02.

- RustCrypto AEADs: <https://github.com/RustCrypto/AEADs> · <https://docs.rs/chacha20poly1305/latest/chacha20poly1305/> · <https://docs.rs/aes-gcm/latest/aes_gcm/> · <https://docs.rs/aes-gcm-siv/latest/aes_gcm_siv/> · <https://docs.rs/crate/chacha20poly1305/latest/features>
- RustCrypto block ciphers: <https://docs.rs/aes/latest/aes/>
- RustCrypto password hashes: <https://github.com/RustCrypto/password-hashes> · <https://docs.rs/argon2/latest/argon2/> · <https://docs.rs/argon2/latest/argon2/struct.Params.html> · <https://docs.rs/argon2/latest/argon2/struct.Argon2.html>
- RustCrypto KDFs: <https://docs.rs/hkdf/latest/hkdf/>
- RustCrypto utils: <https://docs.rs/zeroize/latest/zeroize/> · <https://github.com/RustCrypto/utils/tree/master/zeroize>
- secrecy: <https://docs.rs/secrecy/latest/secrecy/> · <https://github.com/iqlusioninc/crates/tree/main/secrecy>
- getrandom: <https://docs.rs/getrandom/latest/getrandom/> · <https://github.com/rust-random/getrandom>
- rand: <https://docs.rs/rand/latest/rand/>
- BLAKE3: <https://github.com/BLAKE3-team/BLAKE3> · <https://github.com/BLAKE3-team/BLAKE3/blob/master/Cargo.toml> · <https://docs.rs/blake3/latest/blake3/fn.keyed_hash.html> · <https://docs.rs/blake3/latest/blake3/fn.derive_key.html> · <https://github.com/BLAKE3-team/BLAKE3-specs> · <https://github.com/C2SP/C2SP/blob/main/BLAKE3.md>
- Audit: <https://research.nccgroup.com/2020/02/26/public-report-rustcrypto-aes-gcm-and-chacha20poly1305-implementation-review/> · <https://research.nccgroup.com/wp-content/uploads/2020/02/NCC_Group_MobileCoin_RustCrypto_AESGCM_ChaCha20Poly1305_Implementation_Review_2020-02-12_v1.0.pdf/> · <https://github.com/RustCrypto/AEADs/issues/87>
- Specs: RFC 8439 <https://www.rfc-editor.org/rfc/rfc8439.html> · RFC 8452 <https://www.rfc-editor.org/rfc/rfc8452.html> · RFC 9106 <https://www.rfc-editor.org/rfc/rfc9106.html> · RFC 5869 <https://www.rfc-editor.org/rfc/rfc5869> · NIST SP 800-38D <https://nvlpubs.nist.gov/nistpubs/Legacy/SP/nistspecialpublication800-38d.pdf> · draft-irtf-cfrg-xchacha (expired) <https://datatracker.ietf.org/doc/draft-irtf-cfrg-xchacha/>
- Platforms: <https://developer.apple.com/documentation/cryptokit> · <https://github.com/apple/swift-crypto> · <https://developer.android.com/privacy-and-security/cryptography> · <https://github.com/google/conscrypt/blob/master/CAPABILITIES.md> · <https://developers.google.com/tink/aead> · <https://developers.google.com/tink/supported-key-types> · <https://github.com/bcgit/bc-java/blob/main/core/src/main/java/org/bouncycastle/crypto/params/Argon2Parameters.java> · <https://doc.libsodium.org/secret-key_cryptography/aead> · <https://doc.libsodium.org/password_hashing/default_phf> · <https://mozilla.github.io/uniffi-rs/latest/> · <https://doc.rust-lang.org/rustc/platform-support.html>

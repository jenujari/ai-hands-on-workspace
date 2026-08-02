# SQLite from Rust: rusqlite/bundled, SQLCipher, journal modes, musl and mobile

Research for [issue #3](https://github.com/jenujari/ai-hands-on-workspace/issues/3), under map
[#1](https://github.com/jenujari/ai-hands-on-workspace/issues/1).

**Status:** facts only. The SQLCipher question is reported as a tradeoff, not decided.

## Scope and method

Sources are restricted to primary material: sqlite.org documentation, the rusqlite/libsqlite3-sys
repository and docs.rs, the SQLCipher repository and Zetetic's own pages, the Rust reference and
`rustc` platform-support docs, the `cc` crate source, Android and Apple developer documentation,
POSIX, and the UniFFI manual. Every claim carries a URL.

Where the documentation is ambiguous about what actually lands on disk, the fact was verified by
running it. Empirical results are labelled **[measured]** and the environment is stated in
[Appendix A](#appendix-a-measurement-environment). Measured results are evidence about this
environment, not a specification; the cited docs are the specification.

---

## 0. Headline conclusions

1. **Journal mode is the load-bearing decision, and WAL is the dangerous one for dumb file sync.**
   In WAL mode a committed transaction can live entirely in `store.db-wal` and not in `store.db`.
   A sync tool that copies only `store.db` produces a file that is *internally valid* — it passes
   `PRAGMA integrity_check` — but is missing committed data. **[measured]** In one probe the copy
   was missing the table itself, so it was not "some lost rows", it was total loss of everything
   written since the last checkpoint. `-wal` and `-shm` also make WAL unusable over a network
   filesystem by SQLite's own statement. See [§3](#3-journal-modes-what-is-on-disk-and-what-a-sync-tool-gets).
2. **`rusqlite` with `bundled` is the low-friction default.** It compiles SQLite 3.53.2 from
   vendored C via the `cc` crate. It needs a working C compiler for the *target*, nothing else —
   no system libsqlite3, no pkg-config, no bindgen.
3. **The static musl build works, but the C-toolchain question is where it breaks.** On a
   musl-native host it is a one-liner. Cross-compiling from a glibc host, `cc` looks for
   `x86_64-linux-musl-gcc` or `musl-gcc` and *silently falls back to the host `cc`* if neither
   exists. See [§2.2](#22-statically-linked-musl).
4. **SQLCipher composes with, or replaces, column encryption — both are coherent; the costs are
   real and asymmetric.** `bundled-sqlcipher` (system libcrypto) **breaks the static musl build**:
   the output binary was dynamically linked against `libcrypto.so.3` **[measured]**.
   `bundled-sqlcipher-vendored-openssl` keeps it static but adds an OpenSSL build to every
   compile and lags the SQLite core by two minor versions. Licensing is BSD-3-Clause with an
   explicit "user-accessible location" attribution requirement from Zetetic.
   See [§4](#4-sqlcipher-whole-database-encryption).
5. **`VACUUM INTO` is the cheapest correct atomic snapshot** and — verified — it works under
   SQLCipher, producing an encrypted output readable with the same key **[measured]**. It is not
   crash-atomic on its own; it still needs write-to-temp + `rename(2)`.
   See [§5](#5-atomic-write-options).
6. **Both Android and iOS ship SQLite.** A read-only reader is feasible on either without shipping
   a Rust core; a shared Rust core via UniFFI is the sane path *only if* the crypto envelope is
   non-trivial enough that reimplementing it twice is the bigger risk.
   See [§6](#6-reading-the-same-file-from-androidios).

---

## 1. rusqlite and libsqlite3-sys: how the linkage actually works

`libsqlite3-sys` is a separate crate that provides "the Rust declarations for SQLite's C API. By
default, `libsqlite3-sys` attempts to find a SQLite library that already exists on your system
using pkg-config, or a Vcpkg installation for MSVC ABI builds."
([README](https://github.com/rusqlite/rusqlite/blob/master/README.md))

Base `rusqlite` "supports SQLite version 3.34.1 or newer."
([README](https://github.com/rusqlite/rusqlite/blob/master/README.md))

### 1.1 `bundled` vs system libsqlite3

| | `bundled` | system libsqlite3 |
|---|---|---|
| Where SQLite comes from | C source vendored inside `libsqlite3-sys`, compiled by the [`cc`](https://crates.io/crates/cc) crate | pkg-config / Vcpkg lookup, or `SQLITE3_LIB_DIR` + `SQLITE3_INCLUDE_DIR` |
| Version determinism | Pinned. SQLite **3.53.2** as of `rusqlite` 0.40.1 / `libsqlite3-sys` 0.38.1 | Whatever the user's distro ships; may be "old or missing" |
| Static linking | Automatic — the object files are linked into your rlib | Requires `SQLITE3_STATIC=1` and a `libsqlite3.a` to exist |
| Build requirement | A C compiler for the target | Dev headers + library for the target |
| Compile-time feature flags | Fixed by `build.rs`, overridable via `LIBSQLITE3_FLAGS` | Whatever the distro chose |

Sources: [rusqlite README](https://github.com/rusqlite/rusqlite/blob/master/README.md),
[libsqlite3-sys build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs).

The README's own framing: `bundled` "causes us to automatically compile and link in an up to date
version of SQLite for you. This avoids many common build issues, and avoids depending on the
version of SQLite on the users system (or your system), which may be old or missing. It's the
right choice for most programs that control their own SQLite databases."
([README](https://github.com/rusqlite/rusqlite/blob/master/README.md))

That last clause — *programs that control their own SQLite databases* — is exactly this project.

**Relevant environment variables** (all from the
[README](https://github.com/rusqlite/rusqlite/blob/master/README.md)):

- `SQLITE3_LIB_DIR` / `SQLITE3_INCLUDE_DIR` — point at a system library and its `sqlite3.h`.
- `SQLITE3_STATIC=1` — request static instead of dynamic linkage against a *system* library.
- `SQLCIPHER_LIB_DIR` / `SQLCIPHER_INCLUDE_DIR` / `SQLCIPHER_STATIC` — the SQLCipher equivalents.
- `LIBSQLITE3_SYS_USE_PKG_CONFIG` — force the pkg-config path
  ([build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs)).
- `SQLITE_MAX_VARIABLE_NUMBER`, `SQLITE_MAX_EXPR_DEPTH`, `LIBSQLITE3_FLAGS` — honoured under any
  `bundled` feature; `LIBSQLITE3_FLAGS` takes a form like `"-USQLITE_ALPHA -DSQLITE_BETA"`.

**No bindgen at build time by default.** `libsqlite3-sys` ships pregenerated bindings precisely
because "Running `bindgen` requires a relatively-recent version of Clang, which many systems do not
have installed by default" and it "increased dramatically" the build time
([README](https://github.com/rusqlite/rusqlite/blob/master/README.md)). This matters: it removes
libclang from the cross-compilation dependency set. Only the `buildtime_bindgen` feature (implied
by `session`) reintroduces it.

### 1.2 What `bundled` compiles SQLite with

From [`libsqlite3-sys/build.rs`](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs),
the fixed flag set includes `SQLITE_CORE`, `SQLITE_DEFAULT_FOREIGN_KEYS=1`,
`SQLITE_ENABLE_API_ARMOR`, `SQLITE_ENABLE_COLUMN_METADATA`, `SQLITE_ENABLE_FTS3`,
`SQLITE_ENABLE_FTS5`, `SQLITE_ENABLE_JSON1`, `SQLITE_ENABLE_LOAD_EXTENSION=1`,
`SQLITE_ENABLE_MEMORY_MANAGEMENT`, `SQLITE_ENABLE_RTREE`, `SQLITE_ENABLE_STAT4`,
`SQLITE_THREADSAFE=1`, `SQLITE_USE_URI`, `HAVE_USLEEP=1`, `HAVE_ISNAN`, and (non-Windows)
`HAVE_LOCALTIME_R`.

Two target-conditional behaviours worth knowing:

- **Android** gets `-DSQLITE_TEMP_STORE=3` (temp tables always in memory), keyed off
  `CARGO_CFG_TARGET_OS == "android"`.
- **crt-static** is propagated: if `CARGO_CFG_TARGET_FEATURE` contains `crt-static`, the build
  calls `cfg.static_crt(true)`.

`SQLITE_ENABLE_LOAD_EXTENSION=1` is on by default. For a password manager it is worth considering
turning it off via `LIBSQLITE3_FLAGS="-USQLITE_ENABLE_LOAD_EXTENSION"` — it is an arbitrary-code
load path reachable from SQL. Flagged, not decided.

### 1.3 Features that matter to this project

From [docs.rs feature list](https://docs.rs/crate/rusqlite/latest/features) and the
[README](https://github.com/rusqlite/rusqlite/blob/master/README.md):

- `bundled` — vendored SQLite. Implies `modern_sqlite`.
- `backup` — the [online backup API](https://sqlite.org/backup.html). Needed for
  [§5.2](#52-online-backup-api).
- `blob`, `functions`, `hooks`, `limits`, `serde_json`, `time`/`jiff`/`chrono`, `uuid` — optional
  conveniences.
- `buildtime_bindgen` — runs bindgen; **adds a libclang dependency**. Only `session` requires it.
- `sqlcipher` — "looks for the SQLCipher library to link against instead of SQLite. **This feature
  overrides `bundled`.**"
- `bundled-sqlcipher` — vendored SQLCipher, links a *system* crypto library.
- `bundled-sqlcipher-vendored-openssl` — vendored SQLCipher + vendored OpenSSL via `openssl-sys`.

---

## 2. Build reality per target

### 2.1 The one requirement `bundled` adds

`cc` "requires the following tools to be available: ... `cc` to be the C compiler. This can be
found by installing `cc`/`clang` on Linux" ([cc docs](https://docs.rs/cc/latest/cc/)). For the
selected compiler it consults, in priority order,
`<var>_<target>`, `<var>_<target_with_underscores>`, `<build-kind>_<var>`, then `<var>` — i.e.
`CC_x86_64-unknown-linux-musl`, `CC_x86_64_unknown_linux_musl`, `HOST_CC`/`TARGET_CC`, `CC`
([cc docs](https://docs.rs/cc/latest/cc/)). Same scheme for `CFLAGS`, `AR`, `ARFLAGS`.

### 2.2 Statically linked musl

`x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` are **Tier 2 with Host Tools** —
"guaranteed to build", with official builds available
([platform support](https://doc.rust-lang.org/rustc/platform-support.html)).

Static linkage is the *default* for these targets. The Rust Reference lists
`x86_64-unknown-linux-musl`, `i686-unknown-linux-musl`, `arm-unknown-linux-musleabi`,
`arm-unknown-linux-musleabihf` and `armv7-unknown-linux-musleabihf` among the targets that are
"static by default", and exposes the choice as `cfg(target_feature = "crt-static")`
([Rust Reference, Linkage](https://doc.rust-lang.org/reference/linkage.html)).

So `rustc` needs nothing extra. **The C toolchain is the whole question.** From the
[`cc` crate source](https://github.com/rust-lang/cc-rs/blob/main/src/lib.rs), when
`is_cross_compile()` is true and the target is `x86_64-unknown-linux-musl`, `cc` resolves a
compiler prefix via `find_working_gnu_prefix(&["x86_64-linux-musl", "musl"])` — i.e. it probes for
`x86_64-linux-musl-gcc`, then `musl-gcc`. `aarch64-unknown-linux-musl` maps to the prefix
`aarch64-linux-musl`. **If no prefix works, the match arm returns `None` and `cc` falls back to
the plain default compiler** (`cc`, or `clang` when `prefer_clang()`). On a glibc host that means
SQLite's C is compiled against glibc headers and then linked into a musl binary. It usually
"works" for SQLite, but it is not a supported configuration and it fails silently rather than
loudly.

**[measured]** On a musl-native host, `bundled` needs nothing at all:

```
$ cargo build --target x86_64-unknown-linux-musl        # rusqlite 0.40.1, features = ["bundled"]
   Compiling libsqlite3-sys v0.38.1
   Compiling rusqlite v0.40.1
    Finished `dev` profile in 19.43s

$ file target/x86_64-unknown-linux-musl/debug/musltest
ELF 64-bit LSB pie executable, x86-64, static-pie linked
$ ./target/x86_64-unknown-linux-musl/debug/musltest
3.53.2
```

`HOST` was `x86_64-unknown-linux-musl` and `gcc -dumpmachine` was `x86_64-chimera-linux-musl`, so
`cc` correctly took the non-cross path and used the host `cc`, which *is* a musl compiler. This is
the honest reading of the result: **it is trivial when the host is musl; it is a toolchain
provisioning problem when the host is glibc.**

Practical options for a glibc host, in increasing order of hermeticity:

| Approach | What you install | Notes |
|---|---|---|
| Distro musl cross toolchain | `musl-gcc` (Debian `musl-tools`, Fedora `musl-gcc`) | `cc` finds it by prefix probe. Cheapest. |
| [`cross`](https://github.com/cross-rs/cross) | Docker or Podman + `cargo install cross` | "provides an environment, cross toolchain and cross compiled libraries, that produces the most portable binaries" and "will provide all the ingredients needed for cross compilation without touching your system installation". Requires Docker ≥ 20.10 (API 1.40) or Podman ≥ 3.4.0. |
| musl-native CI image | Alpine/Chimera container | Host == target, no cross path at all. What was measured above. |

If you go the `musl-gcc`/`cross` route, pin it explicitly rather than relying on the probe:

```
CC_x86_64_unknown_linux_musl=x86_64-linux-musl-gcc \
AR_x86_64_unknown_linux_musl=x86_64-linux-musl-ar \
cargo build --release --target x86_64-unknown-linux-musl
```

### 2.3 macOS

`aarch64-apple-darwin` is **Tier 1 with Host Tools**; `x86_64-apple-darwin` is Tier 2 with Host
Tools ([platform support](https://doc.rust-lang.org/rustc/platform-support.html)). The build is
the boring case: install the Xcode Command Line Tools so `cc` exists, then
`cargo build --features bundled`. No pkg-config, no Homebrew SQLite, no `SQLITE3_LIB_DIR`.

Two macOS-specific notes:

- **There is no static macOS binary.** The musl "one file, no dependencies" property does not
  transfer. macOS binaries link `libSystem` dynamically; `crt-static` is not offered for Apple
  targets ([Rust Reference, Linkage](https://doc.rust-lang.org/reference/linkage.html) lists the
  static-by-default set, and no Apple target appears in it). With `bundled`, SQLite itself is
  still statically linked into the binary, which is the part that matters here — no dependency on
  the system `libsqlite3.dylib` and its Apple-specific patches.
- **Universal binaries** mean building `aarch64-apple-darwin` and `x86_64-apple-darwin` separately
  and `lipo`-ing them. `bundled` compiles the C twice; that is fine, just slower.
- For `bundled-sqlcipher` on Apple, `build.rs` falls back to `SQLCIPHER_CRYPTO_CC` +
  `cargo:rustc-link-lib=framework=Security` **only when `host.contains("apple") &&
  target.contains("apple")`** — cross-compiling *to* Apple from Linux does not get that fallback
  ([build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs)).

---

## 3. Journal modes: what is on disk, and what a sync tool gets

**This is the section that feeds the safe-write/sync ticket.**

### 3.1 The files SQLite can create next to `store.db`

From [SQLite: Temporary Files](https://sqlite.org/tempfiles.html):

| File | Naming rule (verbatim) | Lifetime |
|---|---|---|
| Rollback journal | "the same name as the database file except with the 8 characters `-journal` appended" | "usually created when a transaction starts"; destroyed at transaction end (mode-dependent) |
| WAL | "the same name as the database file except with the 4 characters `-wal` appended" | "created when the first connection to the database is opened and is normally removed when the last connection to the database closes" |
| Shared-memory (wal-index) | "the same name as the database file except with the 4 characters `-shm` appended" | "created when the WAL file is created and is deleted when the WAL file is deleted" |
| Super-journal | in the same directory "with a randomized suffix" | only for `COMMIT` of multi-database (ATTACH) transactions |
| Statement journal | "a randomized name, not necessarily in the same directory as the main database" | during a statement that may hit a constraint violation |

Two facts from that page that change the design space:

- "Shared memory files only exist while running in WAL mode. The shared-memory file contains **no
  persistent content**." So `-shm` never needs to be synced — but its *absence* is not free, see
  §3.4.
- "if `PRAGMA locking_mode` is set to `EXCLUSIVE` ... the shared memory will be allocated from
  heap rather than out of the shared-memory file, and the shared-memory file will never be
  created." **[measured]** confirmed: WAL + `locking_mode=EXCLUSIVE` produced `store.db` and
  `store.db-wal` only, no `-shm`.

### 3.2 Per-mode on-disk layout and sync consequences

Legend for observation points: **A** = no connection open (app quiescent); **B** = connection open,
write transaction not yet committed; **C** = committed, connection still open; **D** = connection
closed cleanly.

**[measured]** for A–D; semantics and quotes from
[`PRAGMA journal_mode`](https://sqlite.org/pragma.html#pragma_journal_mode),
[Atomic Commit](https://sqlite.org/atomiccommit.html), [WAL](https://sqlite.org/wal.html),
[Temporary Files](https://sqlite.org/tempfiles.html).

| Mode | A (idle) | B (txn open) | C (committed, conn open) | D (clean close) | What a sync tool copying `store.db` alone gets | Other hazards |
|---|---|---|---|---|---|---|
| **DELETE** (default) | `store.db` | `store.db` + `store.db-journal` | `store.db` | `store.db` | **At A/C/D: a complete, correct database.** At B: `store.db` may hold uncommitted spilled pages that only the journal can undo — "The backup copy then might contain some old and some new content, and thus be corrupt." | "Copying a database file without also copying its journal" is listed as "likely to lead to corruption". Deleting a hot `-journal` after a crash means "automatic recovery will not work and the database may go corrupt." |
| **TRUNCATE** | `store.db` + **zero-length** `store.db-journal` | `store.db` + non-empty `store.db-journal` | `store.db` + zero-length `store.db-journal` | same as C | Same as DELETE. The zero-length `-journal` is inert (a hot journal must be "not an empty file"), so a sync tool that ignores it is safe at rest. | Journal file permanently clutters the sync set. Mode is **not persistent** — see §3.3. |
| **PERSIST** | `store.db` + `store.db-journal` with **zeroed header** | `store.db` + live `store.db-journal` | `store.db` + zeroed-header `store.db-journal` | same as C | Same as DELETE. A zeroed-header journal is not hot (hot requires the header "has not been zeroed out"), so it is inert at rest. | "The only safe way to delete a persistent journal file is to commit a transaction with journaling mode set to DELETE ... Beware of deleting persistent journal files by any other means since the journal file might be hot, in which case deleting it will corrupt the corresponding database file." |
| **WAL** | `store.db` **only** (header bytes 18/19 = `2`,`2`) | `store.db` + `store.db-wal` + `store.db-shm` | `store.db` + **`store.db-wal` holding committed data** + `store.db-shm` | `store.db` only (`-wal`/`-shm` removed) | **Silent data loss.** Committed transactions live in `-wal` until a checkpoint. The lone `store.db` is a structurally valid but *stale* database. | Does not work over a network filesystem. Write access to `-shm`, or to the directory, is needed even to *read*. |
| **MEMORY** | `store.db` | `store.db` | `store.db` | `store.db` | Nothing extra on disk, but "If the application using SQLite crashes in the middle of a transaction when the MEMORY journaling mode is set, then the database file will very likely go corrupt." | Disqualifying for a password store. |
| **OFF** | `store.db` | `store.db` | `store.db` | `store.db` | "No rollback journal is ever created ... The OFF journaling mode disables the atomic commit and rollback capabilities of SQLite." | Disqualifying. |

### 3.3 WAL mode is persistent; the rollback modes are not

> "Unlike the other journaling modes, `PRAGMA journal_mode=WAL` is persistent. If a process sets WAL
> mode, then closes and reopens the database, the database will come back in WAL mode. In contrast,
> if a process sets (for example) `PRAGMA journal_mode=TRUNCATE` and then closes and reopens the
> database will come back up in the default rollback mode of DELETE rather than the previous
> TRUNCATE setting."
> — [WAL §3.3](https://sqlite.org/wal.html)

It is persistent because it is recorded *in the file header*. Offsets 18 and 19 are the "file
format write version" and "file format read version", each "1 for legacy; 2 for WAL"
([File Format](https://sqlite.org/fileformat2.html)).

**[measured]** After a clean close, a WAL database is a single `store.db` file whose bytes 18/19
read `2 2`; a DELETE-mode database reads `1 1`.

Three consequences:

- **A single `store.db` file with no `-wal` next to it can still be a WAL database.** You cannot
  tell the mode from the directory listing; you have to read the header. Any tool that inspects
  the store — including the mobile reader — must handle this.
- **WAL mode travels with the file.** If the desktop app ever turns WAL on, every device that
  syncs that file inherits WAL mode, including the mobile reader.
- **Also: "The WAL journal mode will be set on all connections to the same database file if it is
  set on any one connection."** ([WAL §3.3](https://sqlite.org/wal.html))

### 3.4 The WAL failure mode, demonstrated

**[measured]** WAL, `wal_autocheckpoint=0`, one committed row, connection still open. A sync tool
grabs `store.db`:

```
  files on disk:   4096  store.db
                  32768  store.db-shm
                  12392  store.db-wal
  rows in the LIVE database:                 2
  rows in a copy of store.db alone:          Parse error: no such table: secrets
```

The copy did not lose rows. It lost the schema. `store.db` was a 1-page file containing nothing but
a header, because *every* page written since the database was created still sat in the WAL.

**[measured]** Same shape after an unclean exit (`SIGKILL` of the writer), copying before any
recovery could happen:

```
  PARTIAL copy (store.db only)  -> no such table: secrets
  PARTIAL copy integrity_check  -> ok            <-- valid, and wrong
  FULL copy (db + wal + shm)    -> 1
```

`PRAGMA integrity_check` returning `ok` on a copy that is missing everything is the point worth
internalising: **there is no local check that detects this.** Only a comparison against the
original would.

This is exactly what SQLite warns about:

> "The WAL file is part of the persistent state of the database and should be kept with the
> database if the database is copied or moved. If a database file is separated from its WAL file,
> then transactions that were previously committed to the database might be lost, or the database
> file might become corrupted."
> — [WAL §4](https://sqlite.org/wal.html)

And:

> "It is also safe to make a copy of an SQLite database file as long as there are no transactions
> in progress while the copy is taking place. If the previous write transaction failed, then it is
> important that any rollback journal (the `*-journal` file) or write-ahead log (the `*-wal` file)
> be copied together with the database file itself."
> — [How To Corrupt §1.2](https://sqlite.org/howtocorrupt.html)

### 3.5 Two independent hazards, often conflated

A dumb file-sync tool exposes the store to **two separate failure modes**. Fixing one does not fix
the other.

**Hazard A — incomplete file set.** The database's state lives in more than one file. Copying
`store.db` without `store.db-wal` (WAL) or `store.db-journal` (rollback, when hot) yields a wrong
database. Documented at
[How To Corrupt §1.3–1.4](https://sqlite.org/howtocorrupt.html): the list of corrupting actions
includes "Swapping journal files between two different databases", "Moving a journal file from one
database to another", "Copying a database file without also copying its journal", and "Overwriting
a database file with another without also deleting any hot journal associated with the original
database."

Note that syncing the *set* is not a fix either — the sync tool copies files independently and at
different instants, so it can pair `store.db` from time T1 with `store.db-wal` from time T2. That
is precisely the "mispairing" case. And a `-wal` from one machine landing next to a `store.db` from
another is "Swapping journal files between two different databases".

**Hazard B — non-atomic read of a single file.** Even in DELETE mode with the app quiescent, the
sync tool's own read of `store.db` is not atomic with respect to a concurrent writer. It can read
page 1 before a commit and page 900 after it. SQLite has no way to detect or prevent this;
[How To Corrupt §1.2](https://sqlite.org/howtocorrupt.html) is exactly this scenario.

Hazard B is why "just use DELETE mode" is necessary but not sufficient, and why the answer is
[§5](#5-atomic-write-options) — hand the sync tool a file that is *never* written in place.

### 3.6 WAL and network filesystems

> "All processes using a database must be on the same host computer; WAL does not work over a
> network filesystem. This is because WAL requires all processes to share a small amount of memory
> and processes on separate host machines obviously cannot share memory with each other."
> — [WAL §1](https://sqlite.org/wal.html)

Syncthing/Dropbox/rclone are not network filesystems — they are file replicators — so this quote
does not literally forbid the setup. But it establishes that WAL's coordination model assumes one
host, which a replicated file explicitly is not.

Separately, more relevant to a `~/Dropbox/store.db` layout:

> "SQLite depends on the underlying filesystem to do locking as the documentation says it will. But
> some filesystems contain bugs in their locking logic such that the locks do not always behave as
> advertised. This is especially true of network filesystems and NFS in particular."
> — [How To Corrupt §2.1](https://sqlite.org/howtocorrupt.html)

### 3.7 WAL read-only access — matters for the mobile reader

> "It is not possible to open read-only WAL databases. The opening process must have write
> privileges for `-shm` wal-index shared memory file associated with the database, if that file
> exists, or else write access on the directory containing the database file if the `-shm` file
> does not exist."
> — [WAL §1](https://sqlite.org/wal.html)

Relaxed since 3.22.0, but only conditionally:

> "a WAL-mode database on read-only media, or a WAL-mode database that lacks write permission, can
> still be read as long as one or more of the following conditions are met: The `-shm` and `-wal`
> files already exist and are readable. There is write permission on the directory containing the
> database so that the `-shm` and `-wal` files can be created. The database connection is opened
> using the `immutable` query parameter."
> — [WAL §5](https://sqlite.org/wal.html)

And SQLite's own advice for exactly the shape of thing being built:

> "Even though it is possible to open a read-only WAL-mode database, it is good practice to convert
> the database to `PRAGMA journal_mode=DELETE` prior to burning an SQLite database image onto
> read-only media."
> — [WAL §5](https://sqlite.org/wal.html)

### 3.8 Checkpointing, if WAL is used anyway

> "By default, SQLite will automatically checkpoint whenever a COMMIT occurs that causes the WAL
> file to be 1000 pages or more in size, or when the last database connection on a database file
> closes."
> — [WAL §3.1](https://sqlite.org/wal.html)

Two knobs: `PRAGMA wal_autocheckpoint` / `sqlite3_wal_autocheckpoint()`, and explicit
`sqlite3_wal_checkpoint_v2()` with `PASSIVE`/`FULL`/`RESTART` aggressiveness. "The default
checkpoint style is PASSIVE, which does as much work as it can without interfering with other
database connections, and which might **not run to completion** if there are concurrent readers or
writers" ([WAL §3.2](https://sqlite.org/wal.html)) — so a PASSIVE checkpoint is not a guarantee
that `-wal` is now empty.

Also note the WAL removal rule: "The only safe way to remove a WAL file is to open the database
file using one of the `sqlite3_open()` interfaces then immediately close the database using
`sqlite3_close()`." ([WAL §4](https://sqlite.org/wal.html))

### 3.9 How the rollback modes actually commit

Useful background for reasoning about torn copies
([Atomic Commit §3.11](https://sqlite.org/atomiccommit.html)):

> "After the database changes are all safely on the mass storage device, the rollback journal file
> is deleted. **This is the instant where the transaction commits.**"

A journal is "hot" — i.e. will be replayed — only if all of: it exists, it "is not an empty file",
there is no reserved lock on the main database, "The header of the rollback journal is well-formed
and in particular has not been zeroed out", and any named super-journal exists
([Atomic Commit §4.2](https://sqlite.org/atomiccommit.html)). That is why the TRUNCATE (zero-length)
and PERSIST (zeroed header) leftovers are inert, and why the equivalent leftover in WAL mode is
*not* inert.

Recovery is also name-sensitive:

> "During recovery ... SQLite locates the hot journal by looking for a file in the same directory
> as the database being opened and whose name is derived from the name of the file being opened. If
> either the original database file or the hot journal have been moved or renamed, then the hot
> journal will not be seen and the database will not be rolled back."
> — [Atomic Commit §9.5](https://sqlite.org/atomiccommit.html)

Sync tools rename things (conflict copies: `store.sync-conflict-20260801-120000-XXXX.db`). If a
conflict copy is made of `store.db` but not of `store.db-journal`, the conflict copy is
unrecoverable by design.

---

## 4. SQLCipher: whole-database encryption

**Reported as a tradeoff. Not decided here.**

### 4.1 What it is

SQLCipher is "a standalone fork of the SQLite database library that adds 256 bit AES encryption of
database files" ([SQLCipher README](https://github.com/sqlcipher/sqlcipher/blob/master/README.md)).
Per the [design page](https://www.zetetic.net/sqlcipher/design/):

- Page-level encryption, AES-256-CBC, 4096-byte default page size.
- Per-page random IV, regenerated on every write.
- Per-page HMAC-SHA512 over ciphertext + IV, verified on read (tamper detection).
- Key derivation PBKDF2-HMAC-SHA512, **256,000 iterations** by default (`PRAGMA kdf_iter`).
- "Each database is initialized with a unique random salt in the first 16 bytes of the file."
- Encrypted components include the main database, **rollback journals, WAL files, and statement
  journals**.

Keying is `PRAGMA key = 'passphrase'` (PBKDF2 applied) or `PRAGMA key = "x'<64 hex chars>'"` (raw
32-byte key, no KDF), and "`PRAGMA key` or `sqlite3_key` should be called as the first operation
when a database is open"
([README](https://github.com/sqlcipher/sqlcipher/blob/master/README.md)).

### 4.2 What it gives over secrets-only column encryption

| | Secrets-only columns (already chosen) | + SQLCipher |
|---|---|---|
| Passwords / notes / TOTP seeds protected at rest | Yes | Yes (twice) |
| Folder names, entry names, usernames, URLs | **Plaintext on disk** (deliberate — SQL indexes them) | Encrypted on disk |
| Row counts, table names, schema, timestamps, entry sizes | Visible to anyone holding the file | Encrypted |
| Free-space / deleted-record forensic residue | Present in the file | Encrypted |
| Tamper detection over the whole file | None | Per-page HMAC-SHA512 |
| `-wal` / `-journal` side files | Contain plaintext names | Encrypted — **[measured]**, see below |
| SQL indexing of names | Works normally | Works normally (decryption is below the SQL layer) |

**[measured]** With `bundled-sqlcipher-vendored-openssl`, `PRAGMA key='hunter2'`, journal_mode=WAL,
one row `('gmail','hunter2')`:

```
  -wal contains plaintext 'hunter2'? false
  -wal contains plaintext 'gmail'?   false
  main db starts with 'SQLite format 3'? false
  plain sqlite3 opening it -> "file is not a database (26)"
```

So the entire file including byte 0 is opaque; there is not even a recognisable SQLite header.

The map already accepts the metadata leak from secrets-only encryption. SQLCipher's *only*
functional addition against the stated threat model (attacker holds a copy of the `.db`) is that it
closes that accepted leak and adds file-level tamper detection. It does not make the secrets
themselves meaningfully more secret — they are already encrypted.

### 4.3 Compose or replace?

Both are coherent; they are different designs:

- **Compose (SQLCipher + secrets-only columns).** Defence in depth. Names are protected by the
  SQLCipher key; secrets are protected by the app key *and* the SQLCipher key. Crucially it
  preserves the map's existing key hierarchy and keyfile second factor untouched, because SQLCipher
  keying is a separate, independent key. Cost: two key-management stories, two unlock steps,
  double encryption on the hot path, and the mobile reader must implement both.
- **Replace (SQLCipher only).** Simpler crypto surface, single key. But: (a) the derived key
  becomes a raw `PRAGMA key` blob and the keyfile second factor has to be folded into *that* KDF
  rather than the app's own; (b) the per-record envelope, versioning and rotation story the map
  wants is gone — you get SQLCipher's `PRAGMA rekey`, which rewrites the entire file; (c) you
  inherit SQLCipher's KDF parameters and defaults rather than choosing them against the stated
  GPU/ASIC offline-brute-force threat model.
- **Neither (status quo).** Secrets-only, plaintext names. Already decided; the metadata leak is
  already documented.

The decision hinges on whether the accepted metadata leak is genuinely acceptable, and that is the
column-split ticket's call, not this one's.

### 4.4 Costs

**Build complexity.** SQLCipher must be compiled with `SQLITE_HAS_CODEC`, `SQLITE_TEMP_STORE=2` or
`3`, `SQLITE_EXTRA_INIT=sqlcipher_extra_init`, `SQLITE_EXTRA_SHUTDOWN=sqlcipher_extra_shutdown`,
`SQLITE_THREADSAFE=1` or `2`, and linked against "a supported cryptographic provider (OpenSSL,
LibTomCrypt, CommonCrypto/Security.framework, or NSS)"
([README](https://github.com/sqlcipher/sqlcipher/blob/master/README.md)).
`libsqlite3-sys` sets all of these for you
([build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs)) — the
crypto provider is the part you still have to solve.

**Static musl — this is the sharp edge. [measured]:**

| Feature | Result on `x86_64-unknown-linux-musl` |
|---|---|
| `bundled` | `static-pie linked`, `ldd` shows nothing. Runs. SQLite **3.53.2**. Build 19s. |
| `bundled-sqlcipher` | **`dynamically linked`**, `ldd` → `libcrypto.so.3 => /lib/libcrypto.so.3`. **Segfaulted on first run in this environment.** |
| `bundled-sqlcipher-vendored-openssl` | `static-pie linked`, `ldd` shows nothing. Runs. Reports `sqlite=3.51.3 sqlcipher=4.14.0 community`. Build **1m18s** (vendored OpenSSL). |

`bundled-sqlcipher` is a non-starter for the static musl target: linking a system `libcrypto.so`
converts the artifact into a dynamically linked binary, which is precisely the property the map is
trying to keep. Only `bundled-sqlcipher-vendored-openssl` preserves it, at the cost of:

- Extra dependencies pulled in: `openssl-sys`, `openssl-src` (a full OpenSSL 3.6.3 source tree),
  `libc`.
- A **perl** and **make** requirement on the build host (OpenSSL's own build system).
- ~4× the build time in debug; considerably more in release.
- **A SQLite core two minor versions behind**: 3.51.3 under SQLCipher 4.14.0 vs 3.53.2 for plain
  `bundled`. Any SQLite fix in 3.52/3.53 is unavailable until Zetetic rebases.

**Mobile.** Zetetic maintains official Android packages
(`git clone https://github.com/sqlcipher/sqlcipher-android.git`,
[Zetetic open source](https://www.zetetic.net/sqlcipher/open-source/)). That is a real plus: the
Android reader does not have to build SQLCipher from scratch. iOS Community Edition means building
it yourself; prebuilt iOS artifacts are a Commercial/Enterprise Edition offering
([Zetetic open source](https://www.zetetic.net/sqlcipher/open-source/)).

**Format compatibility.** "SQLCipher maintains database format compatibility within the same major
version number ... However, major version updates (e.g. from 3.x to 4.x) often include changes to
default settings. This means that newer major versions of SQLCipher will not open databases created
by older versions without using special settings."
([README](https://github.com/sqlcipher/sqlcipher/blob/master/README.md)). For a file synced across
a desktop app and two mobile readers that may update on different schedules, this is a real
operational constraint: **all three must stay on the same SQLCipher major version**, or the store
becomes unopenable on the lagging device.

**Licensing — the actual terms.** The repository
[`LICENSE.txt`](https://github.com/sqlcipher/sqlcipher/blob/master/LICENSE.txt) is a standard
BSD-3-Clause:

> "Copyright (c) 2025, ZETETIC LLC. All rights reserved.
> Redistribution and use in source and binary forms, with or without modification, are permitted
> provided that the following conditions are met:
> * Redistributions of source code must retain the above copyright notice, this list of conditions
>   and the following disclaimer.
> * Redistributions in binary form must reproduce the above copyright notice, this list of
>   conditions and the following disclaimer in the documentation and/or other materials provided
>   with the distribution.
> * Neither the name of the ZETETIC LLC nor the names of its contributors may be used to endorse or
>   promote products derived from this software without specific prior written permission."

No advertising clause. Zetetic's own [open-source page](https://www.zetetic.net/sqlcipher/open-source/)
adds operational guidance on top:

> "SQLCipher Community Edition can be used it in both open source and closed source commercial
> software, but you must include our BSD-style license and copyright statements prominently in the
> application and documentation."

and specifies the notice text and placement:

> "The SQLCipher Community Edition license requires that you include the following in a
> user-accessible location: The full copyright notice: 'Copyright (c) 2008-2026, ZETETIC, LLC'; The
> complete license text from the SQLCipher Community Edition License; Any additional required
> notices for dependencies (SQLite, OpenSSL, or other cryptographic providers)"

Acceptable locations named: an About screen, an "Open Source Notices" settings section, linked
product documentation, or "README or NOTICE files included with the application distribution."
Note the copyright year range on the website (2008-2026) differs from the repo `LICENSE.txt`
(2025); reproduce the file as shipped in the version you vendor.

There is also a **trademark** condition: "SQLCipher is a registered trademark of Zetetic, LLC.
Forks, modified versions, or redistributions of SQLCipher by third parties should not use the name
'SQLCipher' directly as the primary product name." Irrelevant if you consume it as a dependency;
relevant if you ever ship a patched build.

For a TUI/CLI tool, a `NOTICE` file plus a `--licenses` subcommand discharges this. It is a small
but non-zero, permanent obligation. Note also that `bundled-sqlcipher-vendored-openssl` pulls in
OpenSSL, whose license notices must be reproduced too.

### 4.5 What SQLCipher does *not* fix

**SQLCipher does not change the journal-mode/sync problem at all. [measured]:**

```
  journal_mode set to: wal
  [SQLCipher WAL] files while connection open:
          4096  store.db
         32768  store.db-shm
         12392  store.db-wal
```

Same three files, same detachment hazard, same stale-copy failure. The only difference is that the
`-wal` contents are ciphertext. Everything in [§3](#3-journal-modes-what-is-on-disk-and-what-a-sync-tool-gets)
and [§5](#5-atomic-write-options) applies unchanged.

---

## 5. Atomic write options

SQLite names the safe approaches explicitly:

> "There are multiple safe approaches to making backup copies of SQLite databases - safe in the
> sense that they are generate a correct, uncorrupted backup. In no particular order: The
> `sqlite3_rsync` utility program ... The `VACUUM INTO filename` command ... The backup API ...
> Any of the above approaches will work even on a live database."
> — [How To Corrupt §1.2](https://sqlite.org/howtocorrupt.html)

### 5.1 `VACUUM INTO`

Syntax: `VACUUM [schema-name] INTO filename`
([lang_vacuum](https://sqlite.org/lang_vacuum.html)).

What it guarantees:

> "The VACUUM command with an INTO clause is an alternative to the backup API for generating backup
> copies of a live database. The advantage of using VACUUM INTO is that the resulting backup
> database is minimal in size and hence the amount of filesystem I/O may be reduced. Also, **all
> deleted content is purged from the backup, leaving behind no forensic traces.** On the other
> hand, the backup API uses fewer CPU cycles and can be executed incrementally."

> "The VACUUM INTO command is transactional in the sense that the generated output database is a
> consistent snapshot of the original database. However, **if the VACUUM INTO command is interrupted
> by an unplanned shutdown or power loss, then the generated output database might be incomplete and
> corrupt.** However, if the `PRAGMA synchronous` setting of the original database is NORMAL or FULL,
> then SQLite invokes `fsync()` ... after it has been written."

> "The file named by the INTO clause must not previously exist, or else it must be an empty file, or
> the VACUUM INTO command will fail with an error."

Constraints worth noting:

- Output must not exist → **you cannot `VACUUM INTO` over the live store.** You must go to a temp
  name and rename. That is a feature, not a limitation — see §5.3.
- "A VACUUM will fail if there is an open transaction on the database connection that is attempting
  to run the VACUUM. Unfinalized SQL statements typically hold a read transaction open."
- "`VACUUM` (but not `VACUUM INTO`) is a write operation" — so `VACUUM INTO` does not need a write
  lock on the source.
- "The VACUUM command may change the ROWIDs of entries in any tables that do not have an explicit
  INTEGER PRIMARY KEY." **Relevant to schema design**: if any table relies on implicit rowids as
  stable identity, `VACUUM INTO` breaks it. Use explicit `INTEGER PRIMARY KEY` or a UUID column.

**[measured] — two non-obvious results:**

1. **`VACUUM INTO` resets the journal mode.** Source header bytes 18/19 = `2 2` (WAL); output
   header = `1 1`, and `PRAGMA journal_mode` on the output reports `delete`. So a
   `VACUUM INTO` + rename cycle *converts a WAL store to a DELETE store as a side effect*. Useful,
   but it must be intentional rather than accidental.
2. **`VACUUM INTO` works under SQLCipher and produces an encrypted output.** The output did not
   begin with `SQLite format 3`, contained no plaintext, and reopened correctly with the same
   `PRAGMA key`, returning the expected row count. So the encrypted-snapshot path exists if
   SQLCipher is adopted.

### 5.2 Online backup API

`sqlite3_backup_init()` / `_step()` / `_finish()`
([Backup API](https://sqlite.org/backup.html)). Exposed by rusqlite behind the `backup` feature as
`rusqlite::backup::Backup` with `step`, `run_to_completion`, `Progress`, `StepResult`, and
`Connection::backup` ([rusqlite::backup](https://docs.rs/rusqlite/latest/rusqlite/backup/index.html)).

What it guarantees:

> "The effect of completing the backup call sequence is to make the destination a bit-wise identical
> copy of the source database as it was when the copying commenced. (The destination becomes a
> 'snapshot.')"
> — [Backup API](https://sqlite.org/backup.html)

The caveat that matters: if the source is written during the copy, SQLite **restarts the backup**.
"If writes happen frequently enough, the backup may never complete"
([Backup API](https://sqlite.org/backup.html)). For a single-user password manager with a
short-lived writer this is a non-issue, but it makes the API strictly more complex than
`VACUUM INTO` for no benefit here. Its advantages — incrementality, throttling via
`run_to_completion(pages, pause)` — matter for large or long-running databases, which this is not.

One WAL interaction: "It is not possible to change the page_size after entering WAL mode, either on
an empty database or by using VACUUM or by restoring from a backup using the backup API"
([WAL §1](https://sqlite.org/wal.html)).

### 5.3 Write-to-temp plus rename

Neither `VACUUM INTO` nor the backup API is crash-atomic by itself; both can leave a partial output
file. `rename(2)` supplies the missing atomicity. POSIX:

> "In this case, a directory entry named *new* shall remain visible to other threads throughout the
> renaming operation and refer either to the file referred to by *new* or *old* before the operation
> began."
> — [POSIX `rename()`](https://pubs.opengroup.org/onlinepubs/9799919799/functions/rename.html)

So an observer — including a sync daemon's inotify/FSEvents watcher — sees either the old complete
store or the new complete store, never a partial one. The composed recipe:

1. `VACUUM INTO 'store.db.tmp-<pid>'` (temp file **in the same directory**, so the rename stays
   within one filesystem).
2. `fsync` the temp file (or rely on `PRAGMA synchronous=NORMAL|FULL`, which per
   [lang_vacuum](https://sqlite.org/lang_vacuum.html) makes SQLite call `fsync()` on the output).
3. `rename("store.db.tmp-<pid>", "store.db")`.
4. `fsync` the containing directory so the rename itself is durable.

This yields a store that is never partially written *in place*, which neutralises Hazard B from
[§3.5](#35-two-independent-hazards-often-conflated). Combined with DELETE mode (no `-wal` to
detach) it neutralises Hazard A as well.

Caveats to carry into the safe-write ticket:

- Some sync clients dislike rename-over: they may treat it as delete + create and generate spurious
  conflict copies, or lose file-level version history. Behaviour differs per tool and is worth
  testing rather than assuming.
- `rename()` is atomic **within a filesystem**. `~/Dropbox` on a different mount than `/tmp` breaks
  it — hence "same directory".
- This rewrites the whole file each save. For a password store (kilobytes to a few megabytes) that
  is free. It also, per the `VACUUM INTO` docs, purges deleted content — which is a *security
  benefit* for a password manager: no freed pages holding old ciphertext or old plaintext names.

### 5.4 `sqlite3_rsync`

Available since SQLite 3.47.0 (2024-10-21)
([How To Corrupt §1.2](https://sqlite.org/howtocorrupt.html)). It "causes REPLICA to become a copy
of ORIGIN" and produces "a fully-consistent snapshot of ORIGIN at an instant in time", with both
databases live. WAL-mode and matching-page-size requirements were removed in 3.50.0. At least one
of ORIGIN or REPLICA must be local, and for remote use the binary must be installed on both ends in
the SSH PATH ([sqlite3_rsync](https://sqlite.org/rsync.html)).

**Not applicable to this project.** It requires SSH and a program on both ends, which is the server
model the map explicitly ruled out. Recorded only so it is not re-proposed.

### 5.5 Comparison

| Option | Consistent snapshot? | Crash-atomic on its own? | Needs the app to be the writer? | Fits this project |
|---|---|---|---|---|
| Plain `cp store.db` | Only if no txn in progress **and** all side files copied consistently | No | No | **No** |
| `VACUUM INTO` | Yes | No — "might be incomplete and corrupt" if interrupted | Yes (needs a connection) | **Yes**, with rename |
| Backup API | Yes ("bit-wise identical ... snapshot") | No | Yes | Yes, but more machinery for no gain |
| `VACUUM INTO` + `fsync` + `rename` | Yes | **Yes** | Yes | **Recommended shape** |
| `sqlite3_rsync` | Yes | Yes | No | No — needs SSH + remote binary |

---

## 6. Reading the same file from Android/iOS

### 6.1 SQLite availability

SQLite's own deployment page lists "Every Android device" and "Every iPhone and iOS device"
([Most Widely Deployed](https://sqlite.org/mostdeployed.html)).

**Android** exposes it as the platform `android.database.sqlite` package
([reference](https://developer.android.com/reference/android/database/sqlite/package-summary)),
with `SQLiteDatabase.openDatabase(...)` taking `OPEN_READONLY`
([SQLiteDatabase](https://developer.android.com/reference/android/database/sqlite/SQLiteDatabase)).

**iOS** ships `libsqlite3` in the SDK; you link `libsqlite3.tbd` in Xcode, and Core Data's
`NSPersistentStore.StoreType.sqlite` "reads from and writes to a persistent SQLite database"
([Apple docs](https://developer.apple.com/documentation/coredata/nspersistentstore/storetype/sqlite)).

**Or bundle your own on both.** AndroidX ships `androidx.sqlite:sqlite-bundled`, whose
`BundledSQLiteDriver` "includes the SQLite library compiled from source, offering the most
up-to-date version and consistency across all the supported KMP platforms" — Android, iOS, macOS,
Linux and JVM ([androidx.sqlite for KMP](https://developer.android.com/kotlin/multiplatform/sqlite)).
This is the version-pinning escape hatch: the platform SQLite version varies by OS release, the
bundled one does not.

### 6.2 The Android WAL trap

Android's own performance guidance actively pushes WAL:

> "Enable WAL unless you are using ATTACH DATABASE."
> — [SQLite performance best practices](https://developer.android.com/topic/performance/sqlite-performance-best-practices)

The platform default is the other way — `SQLiteDatabase.enableWriteAheadLogging()` documents
"Write-ahead logging is **not** enabled by default. However it is generally recommended for apps to
enable write-ahead logging"
([SQLiteDatabase](https://developer.android.com/reference/android/database/sqlite/SQLiteDatabase)) —
but note also `ENABLE_WRITE_AHEAD_LOGGING`, an open flag, and that Room and many helper libraries
turn it on for you.

**This is a live hazard for the reader.** Because WAL mode is recorded in the file header
([§3.3](#33-wal-mode-is-persistent-the-rollback-modes-are-not)), *an Android reader that
accidentally enables WAL permanently converts the synced store to WAL mode for every device.* The
reader must be built to open read-only and must not enable WAL. The same page notes
"Write-ahead logging cannot be used with read-only databases so the value of this flag is ignored
if the database is opened read-only"
([SQLiteDatabase](https://developer.android.com/reference/android/database/sqlite/SQLiteDatabase)),
which is the safety net — but it only works if `OPEN_READONLY` is actually used.

Second hazard: a read-only open of a WAL-mode file requires the `-shm`/`-wal` files to exist and be
readable, or write permission on the directory, or the `immutable` URI parameter
([WAL §5](https://sqlite.org/wal.html)). On a sandboxed mobile filesystem reading a
sync-provider-managed directory, none of those is guaranteed. **A DELETE-mode store has none of
these problems.**

### 6.3 Shared Rust core via UniFFI

UniFFI "automatically generates foreign-language bindings targeting Rust libraries", with full
support for **Kotlin, Swift and Python**, intended for "consolidating business logic in a single
Rust library while targeting multiple platforms"
([UniFFI manual](https://mozilla.github.io/uniffi-rs/latest/)).

Mechanics:

- You describe the interface via proc-macros or a UDL file; UniFFI generates, for Swift, "C header
  files", a "module map" defining a Swift module wrapping the C FFI, and a "Swift source file"
  containing the consumer-facing API
  ([Swift overview](https://mozilla.github.io/uniffi-rs/latest/swift/overview.html)).
- The Rust crate is built as a `cdylib` or `staticlib`
  ([Getting started](https://mozilla.github.io/uniffi-rs/latest/Getting_started.html)).
- Kotlin consumers need **JNA 5.12.0 or greater** (`net.java.dev.jna:jna:5.12.0@aar`) and, for
  async, kotlinx-coroutines 1.6+
  ([Gradle integration](https://mozilla.github.io/uniffi-rs/latest/kotlin/gradle.html)).
- Targets: `aarch64-linux-android` (Tier 2), `aarch64-apple-ios` and `aarch64-apple-ios-sim`
  (Tier 2) ([platform support](https://doc.rust-lang.org/rustc/platform-support.html)).

The manual is explicit about the limit: UniFFI "will not help you ship a Rust library to these
platforms" ([UniFFI manual](https://mozilla.github.io/uniffi-rs/latest/)). Packaging — NDK
toolchains, `jniLibs` per ABI, XCFrameworks, code signing, CI on macOS — is yours.

**The honest framing for this map:** the reader is *read-only* and the schema is deliberately
plaintext-name/encrypted-secret. So the two candidate designs are:

| | Reimplement per platform | Shared Rust core via UniFFI |
|---|---|---|
| SQL access | Platform SQLite (Android `SQLiteDatabase`, iOS `libsqlite3`/GRDB) — free | rusqlite in the core; must cross-compile the C for 4+ ABIs |
| Crypto | Reimplement the KDF + AEAD envelope in Kotlin and Swift, twice | Written once, in the audited Rust path |
| Divergence risk | **High** — a crypto envelope implemented three times is three chances to get it wrong | Low |
| Build/CI cost | Low | High — NDK, Xcode, per-ABI artifacts, release plumbing |
| Test vectors needed | Yes, mandatory | Yes, but they only guard one implementation |

The deciding variable is the complexity of the crypto envelope. If it is "Argon2id → HKDF →
XChaCha20-Poly1305 per field" with a versioned header, three independent implementations is the
larger risk and UniFFI is the sane path. If the envelope is a single AEAD with fixed parameters,
platform crypto libraries handle it and the NDK/Xcode tax buys little. Either way the map's
"prefer designs that survive a ... mobile reimplementation" standing preference argues for keeping
the envelope simple enough that *both* options stay open.

Note that adopting SQLCipher changes this calculation materially: it moves work *out* of the
per-platform crypto (SQLCipher handles it) but adds a native SQLCipher build to each platform, for
which Zetetic ships `sqlcipher-android` but not a free prebuilt iOS artifact
([Zetetic open source](https://www.zetetic.net/sqlcipher/open-source/)).

---

## 7. Things that would break the static musl build or the mobile reader

Explicit flag list, as the ticket asks.

### 7.1 Breaks the statically linked musl build

| # | Thing | Why | Evidence |
|---|---|---|---|
| M1 | **`rusqlite` feature `bundled-sqlcipher`** (without `-vendored-openssl`) | Links a system `libcrypto`; the output binary becomes dynamically linked. **[measured]**: `ldd` → `libcrypto.so.3 => /lib/libcrypto.so.3`, and it segfaulted on first run in this environment. | [build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs) |
| M2 | **`rusqlite` feature `sqlcipher`** (system SQLCipher) | "This feature overrides `bundled`" and requires a SQLCipher shared/static library on the target system. Kills reproducibility and, in the shared case, static linkage. | [README](https://github.com/rusqlite/rusqlite/blob/master/README.md) |
| M3 | **Omitting `bundled`** (system libsqlite3) | Requires a musl `libsqlite3.a` plus headers plus `SQLITE3_STATIC=1` in the cross environment. Every one of those is a way to fail. | [README](https://github.com/rusqlite/rusqlite/blob/master/README.md) |
| M4 | **`buildtime_bindgen`** — pulled in transitively by the **`session`** feature | Reintroduces a libclang dependency that `libsqlite3-sys` deliberately removed, and it must find the *target's* headers when cross-compiling. | [README](https://github.com/rusqlite/rusqlite/blob/master/README.md) |
| M5 | **No musl C compiler on a glibc build host** | `cc` probes `x86_64-linux-musl-gcc` then `musl-gcc`, and on failure **silently falls back to the host `cc`**, compiling SQLite against glibc headers. Fails quietly, not loudly. | [cc-rs source](https://github.com/rust-lang/cc-rs/blob/main/src/lib.rs) |
| M6 | **`bundled-sqlcipher-vendored-openssl` build-host requirements** | Not a *breakage* but a hard dependency add: perl + make for OpenSSL's build system, ~4× build time, and a SQLite core at 3.51.3 vs 3.53.2. **[measured]** | [build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs), measured |
| M7 | **Any crate that shells out to `getaddrinfo`/NSS at runtime** | musl static binaries do not do glibc NSS. Not triggered by rusqlite (no networking), but a constraint on the wider dependency set — and the map already forbids app networking, so this stays clean *by design*. | [Rust Reference, Linkage](https://doc.rust-lang.org/reference/linkage.html) |

**Not a problem:** `bundled` alone. **[measured]** static-pie, zero dynamic dependencies, 19-second
build, SQLite 3.53.2.

### 7.2 Breaks the mobile read-only reader

| # | Thing | Why | Evidence |
|---|---|---|---|
| R1 | **Shipping the store in WAL mode** | The mode is in the file header and travels with the file. Read-only opening then requires `-shm`/`-wal` to exist and be readable, **or** write permission on the containing directory, **or** the `immutable` URI parameter. On a sandboxed mobile filesystem inside a sync provider's directory, none is guaranteed. SQLite's own advice for read-only media is to convert to `journal_mode=DELETE` first. | [WAL §1, §5](https://sqlite.org/wal.html), [File Format](https://sqlite.org/fileformat2.html) |
| R2 | **An Android reader that enables WAL** | Android's guidance is "Enable WAL unless you are using ATTACH DATABASE", and Room/helpers turn it on by default. Doing so **permanently rewrites the shared file's header** and inflicts WAL on every synced device. Mitigation: open with `OPEN_READONLY` — the WAL open flag "is ignored if the database is opened read-only". | [Android perf guidance](https://developer.android.com/topic/performance/sqlite-performance-best-practices), [SQLiteDatabase](https://developer.android.com/reference/android/database/sqlite/SQLiteDatabase) |
| R3 | **Depending on the platform SQLite version** | Android's SQLite version tracks the OS release; iOS's tracks the SDK. Any newer-SQLite feature in the schema (recent JSON functions, `STRICT` tables, generated columns, `RETURNING`) may be unavailable on an older device. Mitigation: `androidx.sqlite:sqlite-bundled` / bundle SQLite in the reader. | [androidx.sqlite for KMP](https://developer.android.com/kotlin/multiplatform/sqlite) |
| R4 | **Adopting SQLCipher without budgeting mobile builds** | The reader must link SQLCipher, not stock SQLite. Zetetic ships `sqlcipher-android`; iOS Community Edition is build-it-yourself. Prebuilt iOS artifacts are a paid-edition offering. | [Zetetic open source](https://www.zetetic.net/sqlcipher/open-source/) |
| R5 | **SQLCipher major-version skew across devices** | "newer major versions of SQLCipher will not open databases created by older versions without using special settings." A desktop that updates ahead of a phone renders the store unopenable on the phone. | [SQLCipher README](https://github.com/sqlcipher/sqlcipher/blob/master/README.md) |
| R6 | **Relying on implicit rowids for entry identity** | If the safe-write path uses `VACUUM INTO`, "The VACUUM command may change the ROWIDs of entries in any tables that do not have an explicit INTEGER PRIMARY KEY." A reader that caches rowids, or a sync-conflict merge keyed on rowid, silently breaks. Use explicit `INTEGER PRIMARY KEY` or opaque IDs. | [lang_vacuum](https://sqlite.org/lang_vacuum.html) |
| R7 | **`SQLITE_ENABLE_LOAD_EXTENSION=1`** in the bundled build | On by default in `libsqlite3-sys`. An arbitrary-code-load path reachable from SQL, inside a secrets store. Disable with `LIBSQLITE3_FLAGS="-USQLITE_ENABLE_LOAD_EXTENSION"` if not needed. Flagged, not decided. | [build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs) |
| R8 | **A shared UniFFI core assumed to be free** | UniFFI "will not help you ship a Rust library to these platforms." NDK toolchains, per-ABI `jniLibs`, JNA ≥ 5.12.0, XCFrameworks, and macOS CI are all yours. Costed, not blocked. | [UniFFI manual](https://mozilla.github.io/uniffi-rs/latest/), [Gradle integration](https://mozilla.github.io/uniffi-rs/latest/kotlin/gradle.html) |

### 7.3 The one fact that decides the sync design

In WAL mode, `store.db` alone can be a structurally valid database that is missing every committed
transaction since the last checkpoint, and `PRAGMA integrity_check` will return `ok` on it. There
is no way for a reader — desktop or mobile — to detect that it has a stale file. Under
last-writer-wins, that stale file then propagates and overwrites the good one on other devices.
**That is the total-data-loss path the ticket is worried about, and DELETE mode plus
`VACUUM INTO` + `rename(2)` is the shape that closes it.**

---

## Appendix A: measurement environment

All **[measured]** results were produced on:

- Chimera Linux, `x86_64`, kernel 7.1.2 — **musl-based host** (`gcc -dumpmachine` →
  `x86_64-chimera-linux-musl`).
- `rustc` 1.96.0, default host toolchain `stable-x86_64-unknown-linux-musl`.
- `sqlite3` CLI 3.53.3 for the journal-mode file-layout probes.
- `rusqlite` 0.40.1 / `libsqlite3-sys` 0.38.1 / `cc` 1.4.0 for the build probes.
- SQLCipher probes reported `sqlite=3.51.3 sqlcipher=4.14.0 community`.

**Read the musl results with that host in mind.** The host being musl-native is why `bundled`
worked with no cross toolchain; it does *not* demonstrate that a glibc host needs nothing. The
`cc` prefix-probe behaviour in [§2.2](#22-statically-linked-musl) is read from the `cc-rs` source,
not measured.

Probes performed: per-journal-mode directory listings at four lifecycle points; database header
bytes 18/19 per mode; WAL + `locking_mode=EXCLUSIVE` `-shm` suppression; stale-copy reproduction in
WAL mode with and without an unclean writer exit; hot-journal reproduction in DELETE mode with a
forced page-cache spill; `bundled` / `bundled-sqlcipher` / `bundled-sqlcipher-vendored-openssl`
builds for `x86_64-unknown-linux-musl` with `file`/`ldd` inspection; SQLCipher `-wal` plaintext
scan; `VACUUM INTO` under SQLCipher with key round-trip.

One negative result worth recording: an attempt to produce a *corrupt* DELETE-mode partial copy —
`SIGKILL` mid-transaction with `cache_size=10` to force dirty-page spill into `store.db` (file grew
to 4.3 MB), then copying `store.db` without its `-journal` — yielded a copy that passed
`integrity_check` and read correctly. The documented hazard
([How To Corrupt §1.2, §1.4](https://sqlite.org/howtocorrupt.html)) is real and is the
specification; it was simply not reproducible with this workload. **Do not read this as "DELETE
mode partial copies are safe."** Read it as: DELETE mode's failure window is narrow and
crash-correlated, while WAL's is wide, silent, and reproducible on the first try.

---

## Sources

sqlite.org:
- [Write-Ahead Logging](https://sqlite.org/wal.html)
- [PRAGMA journal_mode](https://sqlite.org/pragma.html#pragma_journal_mode)
- [Atomic Commit In SQLite](https://sqlite.org/atomiccommit.html)
- [Temporary Files Used By SQLite](https://sqlite.org/tempfiles.html)
- [How To Corrupt An SQLite Database File](https://sqlite.org/howtocorrupt.html)
- [Database File Format](https://sqlite.org/fileformat2.html)
- [VACUUM](https://sqlite.org/lang_vacuum.html)
- [Online Backup API](https://sqlite.org/backup.html)
- [sqlite3_rsync](https://sqlite.org/rsync.html)
- [Most Widely Deployed SQL Database Engine](https://sqlite.org/mostdeployed.html)

Rust / rusqlite:
- [rusqlite README](https://github.com/rusqlite/rusqlite/blob/master/README.md)
- [libsqlite3-sys build.rs](https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs)
- [rusqlite feature flags (docs.rs)](https://docs.rs/crate/rusqlite/latest/features)
- [rusqlite::backup (docs.rs)](https://docs.rs/rusqlite/latest/rusqlite/backup/index.html)
- [cc crate docs](https://docs.rs/cc/latest/cc/)
- [cc-rs source](https://github.com/rust-lang/cc-rs/blob/main/src/lib.rs)
- [Rust Reference: Linkage](https://doc.rust-lang.org/reference/linkage.html)
- [rustc platform support](https://doc.rust-lang.org/rustc/platform-support.html)
- [cross-rs](https://github.com/cross-rs/cross)

SQLCipher:
- [SQLCipher README](https://github.com/sqlcipher/sqlcipher/blob/master/README.md)
- [SQLCipher LICENSE.txt](https://github.com/sqlcipher/sqlcipher/blob/master/LICENSE.txt)
- [SQLCipher design](https://www.zetetic.net/sqlcipher/design/)
- [SQLCipher Community Edition / licensing](https://www.zetetic.net/sqlcipher/open-source/)

Mobile:
- [android.database.sqlite package](https://developer.android.com/reference/android/database/sqlite/package-summary)
- [SQLiteDatabase reference](https://developer.android.com/reference/android/database/sqlite/SQLiteDatabase)
- [Android SQLite performance best practices](https://developer.android.com/topic/performance/sqlite-performance-best-practices)
- [androidx.sqlite for Kotlin Multiplatform](https://developer.android.com/kotlin/multiplatform/sqlite)
- [Apple: NSPersistentStore.StoreType.sqlite](https://developer.apple.com/documentation/coredata/nspersistentstore/storetype/sqlite)
- [UniFFI manual](https://mozilla.github.io/uniffi-rs/latest/)
- [UniFFI: getting started](https://mozilla.github.io/uniffi-rs/latest/Getting_started.html)
- [UniFFI: Swift overview](https://mozilla.github.io/uniffi-rs/latest/swift/overview.html)
- [UniFFI: Gradle integration](https://mozilla.github.io/uniffi-rs/latest/kotlin/gradle.html)

Other:
- [POSIX rename()](https://pubs.opengroup.org/onlinepubs/9799919799/functions/rename.html)

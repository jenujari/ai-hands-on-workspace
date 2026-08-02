# argon2-bench (throwaway)

Prototype for wayfinder ticket #8. Results: `docs/benchmarks/argon2-parameters.md`.

- `cargo run --release --bin argon2-bench` — m/t/p grid, CSV to stdout
- `cargo run --release --bin alloc` — allocation strategies, warm-buffer costs, fine grid
- `cargo run --release --bin oneshot -- <m_mib> <t> <p> [vec_clone|calloc]` — one unlock,
  one process; wrap in a shell timing loop for the real one-shot CLI number

Not production code. Do not build with `-C target-cpu=native` — it is 57% slower.

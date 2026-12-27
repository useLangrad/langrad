# Langrad

AI workers you own, that learn and prove it. (Product working name: Nightshift.)

Early Phase 1. Today a Mac can run Qwen3 0.6B locally with our own Rust engine.
Correcting, overnight training, evaluation and rollback are **not built yet**.
See [docs/BUILD_STATE.md](docs/BUILD_STATE.md) for exactly what works.

```sh
cargo run --release -p nightshift -- doctor
cargo run --release -p nightshift -- models import --manifest fixtures/qwen3-0.6b.json  # 1.5 GB, once
cargo run --release -p nightshift -- ask "Explain Rust ownership in two sentences."      # works offline
```

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # no model needed
cargo test -p engine --test reference -- --ignored   # needs the imported model
```


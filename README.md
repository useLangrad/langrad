# Langrad

AI workers you own, that learn and prove it.

Early Phase 1. A Mac can run Qwen3 locally with our own Rust engine, save corrections,
train on them, compare versions and undo. Correcting, overnight training and undo have
only been tested on a tiny throwaway model so far.

```sh
cargo run --release -p langrad -- doctor
cargo run --release -p langrad -- models import --manifest fixtures/qwen3-0.6b.json  # 1.5 GB, once
cargo run --release -p langrad -- ask "Explain Rust ownership in two sentences."      # works offline
```

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # no model needed
cargo test -p engine --test reference -- --ignored   # needs the imported model
```


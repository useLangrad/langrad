<img src="apps/cli/src/app/icon.svg" width="88" alt="Langrad logo">

# Langrad

AI workers you own, that learn and prove it.

Early development. On a Mac with Rust installed, a worker can repair a small Rust bug
with our own engine, ask before changing your project, and undo it. In our first test,
training raised Qwen3 1.7B from 30 to 41, 45 and 46 of 60 unseen small bugs over three
runs ([report and limits](docs/evidence/2026-12-28-learning-test.md)). Part of that gain is the form
of the answers: scored less strictly, the untrained model fixes 33 and one run misses our pass rule.

```sh
cargo run --release -p langrad -- doctor
cargo run --release -p langrad -- models import --manifest fixtures/qwen3-0.6b.json  # 1.5 GB, once
cargo run --release -p langrad -- ask "Explain Rust ownership in two sentences."      # works offline
cargo run --release -p langrad -- models import --manifest fixtures/qwen3-1.7b.json  # 4 GB, once
cargo run --release -p langrad -- worker create developer
cargo run --release -p langrad -- run developer --workspace fixtures/project         # proposes a fix
cargo run --release -p langrad -- changes apply 1                                    # asks first
```

To chat, open Langrad in your browser. Everything stays on your computer:

```sh
cargo run --release -p langrad -- app
```

On a Mac, `tools/mac-app.sh FOLDER` puts the same window into Langrad.app. It is not yet signed with an Apple
certificate, so it is only meant for the Mac it was built on.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # no model needed
cargo test -p engine --test reference -- --ignored   # needs the imported model
```


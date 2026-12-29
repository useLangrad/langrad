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

## Models

| Model | Download | With 8 bits | With 4 bits |
|---|---|---|---|
| `smollm2-135m` | 269 MB | 145 MB | 92 MB |
| `smollm2-360m` | 724 MB | 386 MB | 229 MB |
| `qwen2.5-coder-0.5b` | 988 MB | 532 MB | 353 MB |
| `qwen3-0.6b` | 1.5 GB | 645 MB | 424 MB |
| `qwen3-1.7b` | 4.1 GB | 1.8 GB | 1.1 GB |

```sh
langrad models import --manifest fixtures/smollm2-360m.json   # download, every file checked
langrad models shrink smollm2-360m --bits 4                   # a smaller copy: smollm2-360m-4bit
langrad export --model smollm2-360m --bits 4 --out my-model   # GGUF file and Modelfile
langrad export --worker developer --bits 8 --out my-worker    # with what the worker learned
langrad grow --data pairs.jsonl --work my-run --vocab 1024     # train a small model from nothing
cd my-model && ollama create my-model -f Modelfile            # use it in Ollama
```

Our engine and Ollama give the same answers for an exported model without a trained add-on
(checked with four exports and three questions each). Training needs the 16 bit model.

## Chat

To chat, open Langrad in your browser. Everything stays on your computer:

```sh
cargo run --release -p langrad -- app
```

The Models page lists every model Langrad offers, with its size and what it is good for.
Download one there, then choose it at the top of the window.

`tools/web.sh FOLDER` builds a page that runs a small model inside the browser itself, without
any program on the computer. The first visit downloads the model.

## Crypto watch

Langrad can watch public addresses on Robinhood Chain and tell you about transfers, permissions
to spend and changed contracts. It only looks: it needs no key and cannot move money
([what it does and its limits](docs/crypto-watch.md)).

## More for your workers

- [Drafts, invoices, holdings and answers from documents](docs/office.md), offline
- [An API and MCP](docs/api.md) for other programs on your computer
- [Workflows](docs/automation.md) that ask before anything reaches outside
- [An encrypted backup](docs/backup.md) in a folder you choose

## Other systems

| | Mac | Linux | Windows | Browser |
|---|---|---|---|---|
| Chat, smaller copies, export | yes | yes | builds, not tried on a real PC yet | chat only |
| Graphics card | yes | through Vulkan, not tried yet | not tried yet | no |
| Repairing code | yes | no: needs a sandbox we do not have there | no | no |
| Learning at night by itself | yes | no | no | no |

## Downloads

`tools/installers.sh FOLDER` makes what users install: `Langrad-mac.dmg`, `Langrad-windows-setup.exe`, or
`Langrad-linux.AppImage` and `.deb`, on the system it runs on. The workflow in `.github/workflows/installers.yml`
does this on all three, installs the result there, lets a model answer and opens the window.
`site` is the page where users choose their system.

A push to `main` that raises the version in `Cargo.toml` becomes a release with these files, if all of them work.
`tools/publish.sh VERSION` then puts the files and the page into the public repository `langrad-app`.

The files are not signed with an Apple or Windows certificate yet, so both systems warn at the first start.
`tools/mac-app.sh FOLDER` makes only the app, for the Mac it is built on.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                      # no model needed
cargo test -p engine --test reference -- --ignored   # needs the imported model
```


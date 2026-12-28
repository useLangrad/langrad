#!/bin/bash
# Runs on the rented machine, inside the unpacked source folder. Safe to run
# again: finished runs are skipped and an interrupted one continues.
set -euo pipefail
trap 'echo "JOB FAILED at line $LINENO"' ERR

apt-get update -qq
apt-get install -y -qq libegl1 libgl1 libx11-6 libxext6 build-essential >/dev/null
if [ ! -f "$HOME/.cargo/env" ]; then
    curl -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain 1.96.0
fi
. "$HOME/.cargo/env"
cargo build --release -q -p langrad
app=./target/release/langrad
[ -d "$HOME/.langrad/models/qwen3-1.7b" ] || $app models import --manifest fixtures/qwen3-1.7b.json

# One run per line of the settings file: name, passes, learning rate, rank, seed
while read -r name passes rate rank seed; do
    case "$name" in ""|"#"*) continue ;; esac
    out="runs/$name"
    [ -f "$out/adapter.safetensors" ] && continue
    echo "RUN $name"
    $app train --suite fixtures/learning/practice.jsonl --model qwen3-1.7b --out "$out" \
        --passes "$passes" --batch 4 --learning-rate "$rate" --rank "$rank" --seed "$seed" --device gpu </dev/null
done < "tools/cloud/${1:?name of a settings file}.txt"
(cd runs && sha256sum */adapter.safetensors > SHA256SUMS)
echo "JOB FINISHED"

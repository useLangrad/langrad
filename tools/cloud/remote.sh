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
cargo build --release -q -p nightshift
app=./target/release/nightshift
[ -d "$HOME/.nightshift/models/qwen3-1.7b" ] || $app models import --manifest fixtures/qwen3-1.7b.json

# These settings are fixed by docs/learning-test.md.
for seed in 1 2 3; do
    out="runs/seed-$seed"
    [ -f "$out/adapter.safetensors" ] && continue
    echo "RUN $seed"
    $app train --suite fixtures/learning/practice.jsonl --model qwen3-1.7b --out "$out" \
        --passes 3 --batch 4 --learning-rate 0.0001 --rank 16 --seed "$seed" --device gpu
done
(cd runs && sha256sum seed-*/adapter.safetensors > SHA256SUMS)
echo "JOB FINISHED"

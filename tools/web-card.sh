#!/bin/sh
# Build the engine for the graphics card of a browser.
# usage: tools/web-card.sh FOLDER    needs: cargo install wasm-bindgen-cli
set -eu
out=${1:?usage: tools/web-card.sh FOLDER}
root=$(cd "$(dirname "$0")/.." && pwd)
# Folder names of this computer stay out of the public file. The flags are
# split by this character, since a folder name may have a space.
x=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+simd128${x}--remap-path-prefix=$HOME=/build${x}--remap-path-prefix=$root=/langrad" cargo build --locked --manifest-path "$root/Cargo.toml" \
    -p web --features webgpu --profile web --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-name langrad --out-dir "$out" \
    "${CARGO_TARGET_DIR:-$root/target}/wasm32-unknown-unknown/web/web.wasm"

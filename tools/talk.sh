#!/bin/sh
# Build the page where visitors talk to workers that people share.
# usage: tools/talk.sh FOLDER
set -eu
out=${1:?usage: tools/talk.sh FOLDER}
root=$(cd "$(dirname "$0")/.." && pwd)
# Folder names of this computer stay out of the public file.
x=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/build${x}--remap-path-prefix=$root=/langrad" cargo build --locked --manifest-path "$root/Cargo.toml" \
    -p talk --profile web --target wasm32-unknown-unknown
mkdir -p "$out"
cp "$root"/apps/talk/page/* "$root/apps/cli/src/app/icon.svg" "$out/"
cp "$root/site/fonts/geist-latin-wght-normal.woff2" "$out/text.woff2"
cp "$root/site/fonts/geist-mono-latin-wght-normal.woff2" "$out/code.woff2"
cp "${CARGO_TARGET_DIR:-$root/target}/wasm32-unknown-unknown/web/talk.wasm" "$out/talk.wasm"
echo "built $out; to try it: python3 -m http.server --bind 127.0.0.1 --directory $out"

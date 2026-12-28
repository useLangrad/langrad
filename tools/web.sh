#!/bin/sh
# Build the page that runs a small model inside a browser.
# usage: tools/web.sh FOLDER [MODEL]    MODEL is an installed model
set -eu
out=${1:?usage: tools/web.sh FOLDER [MODEL]}
model=${LANGRAD_HOME:-$HOME/.langrad}/models/${2:-smollm2-135m-4bit}
root=$(cd "$(dirname "$0")/.." && pwd)
[ -f "$model/model.safetensors" ] || { echo "$model is not an installed model in one file" >&2; exit 1; }
RUSTFLAGS="-C target-feature=+simd128" cargo build --locked --manifest-path "$root/Cargo.toml" \
    -p web --profile web --target wasm32-unknown-unknown
mkdir -p "$out/model"
cp "$root"/apps/web/page/* "$root/apps/cli/src/app/icon.svg" "$out/"
cp "${CARGO_TARGET_DIR:-$root/target}/wasm32-unknown-unknown/web/web.wasm" "$out/langrad.wasm"
for f in config.json tokenizer.json tokenizer_config.json model.safetensors; do
    cp "$model/$f" "$out/model/"
done
[ ! -f "$model/LICENSE" ] || cp "$model/LICENSE" "$out/model/"
echo "built $out; to try it: python3 -m http.server --directory $out"

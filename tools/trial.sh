#!/bin/sh
# Build the page that runs a small model inside a browser, as plain files for
# any web server.
# usage: tools/trial.sh FOLDER [MODEL...]
# Each MODEL is an installed model, or one that this repository holds.
set -eu
out=${1:?usage: tools/trial.sh FOLDER [MODEL...]}
shift
[ $# -gt 0 ] || set -- smollm2-135m-4bit
root=$(cd "$(dirname "$0")/.." && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
models=${LANGRAD_HOME:-$HOME/.langrad}/models
[ ! -e "$out" ] || [ -f "$out/build.json" ] || [ -z "$(ls -A "$out")" ] ||
    { echo "$out holds other files; name a new folder" >&2; exit 1; }

# Folder names of this computer stay out of the public file. The flags are
# split by this character, since a folder name may have a space.
x=$(printf '\037')
wasm() {
    CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+simd128${x}--remap-path-prefix=$HOME=/build${x}--remap-path-prefix=$root=/langrad" cargo build --locked --manifest-path "$root/Cargo.toml" \
        -p trial --lib --profile web --target wasm32-unknown-unknown "$@"
}
made="$target/wasm32-unknown-unknown/web/trial.wasm"

rm -rf "$out"
mkdir -p "$out"
cp "$root"/apps/trial/page/* "$root/apps/cli/src/app/icon.svg" "$out/"
cp "$root/site/fonts/geist-latin-wght-normal.woff2" "$out/text.woff2"
cp "$root/site/fonts/geist-mono-latin-wght-normal.woff2" "$out/code.woff2"
cp "$root/site/fonts/OFL.txt" "$out/fonts-licence.txt"
wasm
cp "$made" "$out/langrad.wasm"
card=false
if grep -q '^webgpu = ' "$root/apps/trial/Cargo.toml"; then
    # The tool must have the version of the library in Cargo.lock.
    want=$(sed -n '/^name = "wasm-bindgen"$/{n;s/version = "\(.*\)"/\1/p;}' "$root/Cargo.lock")
    tool=${WASM_BINDGEN:-wasm-bindgen}
    [ "$("$tool" --version 2>/dev/null)" = "wasm-bindgen $want" ] ||
        { echo "the graphics card needs: cargo install --locked wasm-bindgen-cli --version $want" >&2; exit 1; }
    wasm --features webgpu
    "$tool" --target web --no-typescript --out-name langrad --out-dir "$out/card" "$made"
    card=true
fi
echo "{\"card\":$card}" > "$out/build.json"
for m in "$@"; do
    shift
    from=$models/$m
    if [ ! -d "$from" ] && [ -d "$root/models/$m" ]; then
        from=$target/trial-models/$m
        rm -rf "$from"
        mkdir -p "$from"
        cp "$root/models/$m"/* "$from/"
        cp "$root/fixtures/$m.json" "$from/manifest.json"
    fi
    set -- "$@" "$from"
done
cargo run --locked --release --manifest-path "$root/Cargo.toml" -p trial --bin web-files -- "$out" "$@"
echo "built $out (graphics card: $card); to try it: python3 -m http.server --bind 127.0.0.1 --directory $out"

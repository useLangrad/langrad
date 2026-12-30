#!/bin/sh
# Build the page where a small model learns inside a browser.
# usage: tools/teach.sh FOLDER [MODEL]    MODEL is an installed model
set -eu
out=${1:?usage: tools/teach.sh FOLDER [MODEL]}
model=${LANGRAD_HOME:-$HOME/.langrad}/models/${2:-langrad-tiny}
root=$(cd "$(dirname "$0")/.." && pwd)
[ -f "$model/model.safetensors" ] || { echo "$model is not an installed model in one file" >&2; exit 1; }
# Folder names of this computer stay out of the public file.
x=$(printf "\037")
CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+simd128${x}--remap-path-prefix=$HOME=/build${x}--remap-path-prefix=$root=/langrad" cargo build --locked --manifest-path "$root/Cargo.toml" \
    -p teach --profile web --target wasm32-unknown-unknown
rm -rf "$out/model" "$out/card"
mkdir -p "$out/model"
# The same engine with the graphics card of the browser, for lessons there.
# Without wasm-bindgen the page is built for the CPU only.
want=$(sed -n '/^name = "wasm-bindgen"$/{n;s/version = "\(.*\)"/\1/p;}' "$root/Cargo.lock")
tool=${WASM_BINDGEN:-wasm-bindgen}
if [ "$("$tool" --version 2>/dev/null)" = "wasm-bindgen $want" ]; then
    CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+simd128${x}--remap-path-prefix=$HOME=/build${x}--remap-path-prefix=$root=/langrad" cargo build --locked --manifest-path "$root/Cargo.toml" \
        -p teach --features webgpu --profile web --target wasm32-unknown-unknown --target-dir "${CARGO_TARGET_DIR:-$root/target}/card"
    "$tool" --target web --no-typescript --out-name teach --out-dir "$out/card" \
        "${CARGO_TARGET_DIR:-$root/target}/card/wasm32-unknown-unknown/web/teach.wasm"
else
    echo "no graphics card in this build; for it: cargo install --locked wasm-bindgen-cli --version $want" >&2
fi
cp "$root"/apps/teach/page/* "$root/apps/cli/src/app/icon.svg" "$out/"
cp "$root/site/fonts/geist-latin-wght-normal.woff2" "$out/text.woff2"
cp "$root/site/fonts/geist-mono-latin-wght-normal.woff2" "$out/code.woff2"
cp "${CARGO_TARGET_DIR:-$root/target}/wasm32-unknown-unknown/web/teach.wasm" "$out/teach.wasm"
[ ! -f "$model/LICENSE" ] || cp "$model/LICENSE" "$out/model/"
# In parts, because many servers refuse files above 25 MB.
node - "$model" "$out/model" <<'JS'
const fs = require("fs"), path = require("path"), { createHash } = require("crypto");
const [from, to] = process.argv.slice(2);
const files = {}, all = createHash("sha256");
for (const file of ["config.json", "tokenizer.json", "tokenizer_config.json", "model.safetensors"]) {
  const raw = fs.readFileSync(path.join(from, file));
  all.update(raw);
  files[file] = [];
  for (let at = 0, n = 0; at < raw.length; at += 20e6, n += 1) {
    const part = raw.subarray(at, at + 20e6);
    // The weights always get a number: tools that send a website leave out
    // what the repository ignores, and that is every *.safetensors.
    const name = raw.length > 20e6 || file.endsWith(".safetensors") ? `${file}.${n}` : file;
    fs.writeFileSync(path.join(to, name), part);
    files[file].push({ name, size: part.length });
  }
}
// Another model gives another id. First fix the known issue in
// docs/teaching-in-the-browser.md, or people lose their copy and their lessons.
fs.writeFileSync(path.join(to, "files.json"), JSON.stringify({ id: all.digest("hex").slice(0, 12), files }));
JS
echo "built $out; to try it: python3 -m http.server --bind 127.0.0.1 --directory $out"

#!/usr/bin/env bash
# Builds the newer pages of the window and the trial inside them. The program
# holds them when it is built with LANGRAD_PAGES set to the same folder.
# Needs: rustup target add wasm32-unknown-unknown
#
# usage: tools/pages.sh FOLDER
set -euo pipefail
out=${1:?usage: tools/pages.sh FOLDER}
root=$(cd "$(dirname "$0")/.." && pwd)
[ ! -e "$out" ] || [ -f "$out/index.html" ] || [ -z "$(ls -A "$out")" ] ||
  { echo "$out holds other files; name a new folder" >&2; exit 1; }
cargo run --locked --manifest-path "$root/Cargo.toml" -p xtask -- ui "$out"
"$root/tools/trial.sh" "$out/trial" langrad-tiny

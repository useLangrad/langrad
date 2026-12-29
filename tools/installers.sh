#!/usr/bin/env bash
# Builds what users download: a .dmg on a Mac, a setup .exe on Windows (in Git
# Bash), an .AppImage and a .deb on Linux. Needs Rust and Node.
#
# usage: tools/installers.sh FOLDER [universal]
# `universal` makes a Mac app for both Apple and Intel chips.
set -euo pipefail
[ $# -ge 1 ] || { sed -n '5,6p' "$0"; exit 2; }
mkdir -p "$1"; out=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."
host=$(rustc -vV | sed -n 's/^host: //p')
target=$host; [ "${2:-}" != universal ] || target=universal-apple-darwin
case $host in
  *apple*) bundles=app,dmg exe= ;;
  *windows*) bundles=nsis exe=.exe ;;
  *linux*) bundles=appimage,deb exe= ;;
  *) echo "no installer for $host" >&2; exit 1 ;;
esac
# Smaller downloads: without what only a debugger needs.
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=true
built=${CARGO_TARGET_DIR:-$PWD/target}
side=apps/desktop/binaries; mkdir -p "$side"

# The newer pages become part of the engine.
rustup target add wasm32-unknown-unknown
tools/pages.sh "$built/pages"
export LANGRAD_PAGES=$built/pages

# The engine goes next to the window, under the name the bundler expects.
if [ "$target" = universal-apple-darwin ]; then
  parts=()
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked -p langrad --target $t
    cp "$built/$t/release/langrad" "$side/langrad-$t"
    parts+=("$side/langrad-$t")
  done
  lipo -create "${parts[@]}" -output "$side/langrad-$target"
else
  cargo build --release --locked -p langrad --target "$target"
  cp "$built/$target/release/langrad$exe" "$side/langrad-$target$exe"
fi

(cd apps/desktop && npx --yes @tauri-apps/cli@2.13.1 build --ci --config bundle.json \
  --target "$target" --bundles $bundles -- --locked)

# Names without a version, so that links to the newest release never change.
from=$built/$target/release/bundle
case $host in
  *apple*) cp "$from"/dmg/*.dmg "$out/Langrad-mac.dmg" ;;
  *windows*) cp "$from"/nsis/*-setup.exe "$out/Langrad-windows-setup.exe" ;;
  *linux*)
    cp "$from"/appimage/*.AppImage "$out/Langrad-linux.AppImage"
    cp "$from"/deb/*.deb "$out/Langrad-linux.deb" ;;
esac
ls -l "$out"

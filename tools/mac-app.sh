#!/bin/bash
# Builds Langrad.app. It is signed for this Mac only: other Macs will warn
# about it until it is signed with an Apple developer certificate.
#
# usage: tools/mac-app.sh FOLDER_FOR_THE_APP
set -euo pipefail
[ $# = 1 ] || { sed -n '5p' "$0"; exit 2; }
mkdir -p "$1"; to=$(cd "$1" && pwd)/Langrad.app
cd "$(dirname "$0")/.."
[ ! -e "$to" ] || { echo "$to already exists; move it away first" >&2; exit 1; }
cargo build --release --locked -p langrad -p desktop
built=${CARGO_TARGET_DIR:-target}/release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
app=$work/Langrad.app/Contents; mkdir -p "$app/MacOS" "$app/Resources" "$work/icon.iconset"
cp "$built/langrad-window" "$app/MacOS/langrad-window"
cp "$built/langrad" "$app/MacOS/langrad"
for s in 16 32 128 256 512; do
  sips -z $s $s apps/desktop/icons/icon.png --out "$work/icon.iconset/icon_${s}x$s.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) apps/desktop/icons/icon.png --out "$work/icon.iconset/icon_${s}x$s@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Resources/icon.icns"
cp docs/rights.md "$app/Resources/"
cat > "$app/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Langrad</string>
<key>CFBundleIdentifier</key><string>sh.accuard.langrad</string>
<key>CFBundleExecutable</key><string>langrad-window</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSMicrophoneUsageDescription</key><string>Langrad listens only after you press Dictate. What you say is written down on this computer.</string>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
P
codesign --force --sign - "$app/MacOS/langrad"
codesign --force --sign - "$work/Langrad.app"
codesign --verify --deep --strict "$work/Langrad.app"
mv "$work/Langrad.app" "$to"
echo "made $to"

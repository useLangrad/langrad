#!/bin/bash
# Builds Langrad.app. Normally it is signed for this Mac only, and others warn.
#
# usage: tools/mac-app.sh FOLDER_FOR_THE_APP
#
# LANGRAD_APPLE_IDENTITY, the name of a "Developer ID Application" certificate in
# the keychain, signs it for all Macs. To have Apple notarise it, also set
# LANGRAD_NOTARY_KEY (path of a .p8 file outside this repository),
# LANGRAD_NOTARY_KEY_ID and LANGRAD_NOTARY_ISSUER.
set -euo pipefail
[ $# = 1 ] || { sed -n '4p' "$0"; exit 2; }
identity=${LANGRAD_APPLE_IDENTITY:-} notary=${LANGRAD_NOTARY_KEY:-}
if [ -n "$notary" ]; then
  [ -n "$identity" ] && [ -f "$notary" ] && [ -n "${LANGRAD_NOTARY_KEY_ID:-}" ] && [ -n "${LANGRAD_NOTARY_ISSUER:-}" ] ||
    { echo "notarising needs all four names at the top of this script, and the key file" >&2; exit 1; }
fi
mkdir -p "$1"; to=$(cd "$1" && pwd)/Langrad.app
cd "$(dirname "$0")/.."
[ ! -e "$to" ] || { echo "$to already exists; move it away first" >&2; exit 1; }
pages=${CARGO_TARGET_DIR:-$PWD/target}/pages
tools/pages.sh "$pages"
LANGRAD_PAGES=$pages cargo build --release --locked -p langrad -p desktop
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
for part in "$app/MacOS/langrad" "$work/Langrad.app"; do
  if [ -n "$identity" ]; then
    codesign --force --timestamp --options runtime --entitlements apps/desktop/entitlements.plist --sign "$identity" "$part"
  else
    codesign --force --sign - "$part"
  fi
done
codesign --verify --deep --strict "$work/Langrad.app"
if [ -n "$notary" ]; then
  ditto -c -k --keepParent "$work/Langrad.app" "$work/app.zip"
  xcrun notarytool submit "$work/app.zip" --wait --key "$notary" \
    --key-id "$LANGRAD_NOTARY_KEY_ID" --issuer "$LANGRAD_NOTARY_ISSUER" | tee "$work/answer"
  grep -q 'status: Accepted' "$work/answer" || { echo "Apple did not accept the app" >&2; exit 1; }
  xcrun stapler staple "$work/Langrad.app"
fi
mv "$work/Langrad.app" "$to"
echo "made $to"
if [ -z "$identity" ]; then echo "It is signed for this Mac only; other Macs will warn about it."
elif [ -z "$notary" ]; then echo "It is signed, but not notarised; other Macs will still warn about it."; fi

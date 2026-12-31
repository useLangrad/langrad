#!/bin/sh
# Draw the picture of the learning test, to post: site/img/proof.png, 1200 x 675.
# usage: tools/proof-card.sh    needs: Google Chrome (or CHROME=/path/to/a/chromium)
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
chrome=${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
"$chrome" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 --window-size=1200,675 \
    --user-data-dir="$work/profile" --virtual-time-budget=3000 --screenshot="$work/proof.png" "file://$root/tools/proof-card/card.html" 2>/dev/null
mv "$work/proof.png" "$root/site/img/proof.png"
echo "site/img/proof.png"

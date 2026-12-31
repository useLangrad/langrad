#!/bin/sh
# Draw the pictures to post, 1200 x 675: the learning test (site/img/proof.png)
# and the size of a model (site/img/size.png).
# usage: tools/proof-card.sh    needs: Google Chrome (or CHROME=/path/to/a/chromium)
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
chrome=${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
for name in card:proof size:size; do
    "$chrome" --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=2 --window-size=1200,675 \
        --user-data-dir="$work/profile" --virtual-time-budget=3000 --screenshot="$work/out.png" "file://$root/tools/proof-card/${name%%:*}.html" 2>/dev/null
    mv "$work/out.png" "$root/site/img/${name##*:}.png"
    echo "site/img/${name##*:}.png"
done

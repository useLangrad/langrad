#!/usr/bin/env bash
# Makes a finished release public: its installers and the page in `site` go to
# the public repository. Nothing else of this repository is sent.
#
# usage: tools/publish.sh v0.7.0
set -euo pipefail
[ $# = 1 ] || { sed -n '5p' "$0"; exit 2; }
cd "$(dirname "$0")/.."
from=useLangrad/langrad to=useLangrad/langrad-app version=$1
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
files=(Langrad-mac.dmg Langrad-windows-setup.exe Langrad-linux.AppImage Langrad-linux.deb)
gh release download "$version" -R $from -D "$work/files"
# For install.sh, install.ps1 and updates, if the release was signed.
if [ -s "$work/files/langrad-files.txt" ]; then
  for f in "$work/files"/{install.sh,install.ps1,langrad-*}; do files+=("${f##*/}"); done
else
  echo "not signed: no install scripts, updates or list of parts" >&2
fi
(cd "$work/files" && for f in "${files[@]}"; do [ -s "$f" ]; done && shasum -a 256 "${files[@]}" > SHA256SUMS && cat SHA256SUMS)

git clone --quiet "https://github.com/$to.git" "$work/repo"
git show "$version:site/index.html" >/dev/null # the page of this version, not of the working folder
rm -rf "$work/repo"/*.{html,css,js,svg} "$work/repo"/{img,fonts}
git archive "$version" site | tar -x -C "$work" && cp -R "$work"/site/* "$work/repo/"
touch "$work/repo/.nojekyll"
git show "$version:SECURITY.md" > "$work/repo/SECURITY.md"
git show "$version:LICENSE" > "$work/repo/LICENSE"
cat > "$work/repo/README.md" <<R
# Langrad

AI that runs on your own computer, also without internet.

**[Download for Mac, Windows or Linux](https://uselangrad.github.io/langrad-app/)**

This repository holds the download page and the installers.

Security problems: [SECURITY.md](SECURITY.md). Licence: [Apache 2.0](LICENSE); fonts, libraries and models keep their own.
R
for who in user.name user.email; do git -C "$work/repo" config $who "$(git config $who)"; done
git -C "$work/repo" add -A
git -C "$work/repo" diff --cached --quiet || git -C "$work/repo" commit --quiet -m "Page for ${version#v}"
git -C "$work/repo" push --quiet origin HEAD:main
gh release create "$version" "${files[@]/#/$work/files/}" "$work/files/SHA256SUMS" -R $to --target main \
  --title "Langrad ${version#v}" --notes "Choose your system on the [download page](https://uselangrad.github.io/langrad-app/)."

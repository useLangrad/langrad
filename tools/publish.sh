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
# The paid tasks need their server on langrad.com, which the copy on GitHub does not have.
rm -rf "$work/repo/earn"
touch "$work/repo/.nojekyll"
mkdir -p "$work/repo/readme"
# The pictures of its README are the ones here, which may be newer than the version.
for p in chat-email:chat workers:workers market:market; do cp "docs/images/${p%%:*}.png" "$work/repo/readme/${p##*:}.png"; done
git show "$version:SECURITY.md" > "$work/repo/SECURITY.md"
git show "$version:LICENSE" > "$work/repo/LICENSE"
cat > "$work/repo/README.md" <<R
# Langrad

AI that runs on your own computer, also without internet.

**[Download for Mac, Windows or Linux](https://langrad.com/#download)** · [Docs](https://langrad.com/docs/) · [Market](https://market.langrad.com) · [X](https://x.com/useLangrad) · [GitHub](https://github.com/useLangrad)

![A chat in Langrad: the worker writes an email and then makes it more formal](readme/chat.png)

Langrad gives you a worker: a small AI model on your own computer. It answers without internet, learns from the answers you correct, and is tested before you use a new version. You can go back at any time.

- **Chat** with a model that runs on your computer. What you type stays there.
- **Teach** it by correcting answers, or with a file of your own questions and answers.
- **Bring your own model** from Hugging Face, Ollama or a GGUF file.
- **Offer or get** taught workers on the [market](https://market.langrad.com). It is a test version, and every worker is free.

![The Workers page with a trained version in use and a button to undo the choice](readme/workers.png)

![The market: workers with their results before and after teaching](readme/market.png)

It is an early version: the models are small and make mistakes, and [the docs say what does not work yet](https://langrad.com/docs/#limits).

This repository holds the download page and the installers.

Security problems: [SECURITY.md](SECURITY.md). Licence: [Apache 2.0](LICENSE); fonts, libraries and models keep their own.
R
for who in user.name user.email; do git -C "$work/repo" config $who "$(git config $who)"; done
git -C "$work/repo" add -A
git -C "$work/repo" diff --cached --quiet || git -C "$work/repo" commit --quiet -m "Page for ${version#v}"
git -C "$work/repo" push --quiet origin HEAD:main
gh release create "$version" "${files[@]/#/$work/files/}" "$work/files/SHA256SUMS" -R $to --target main \
  --title "Langrad ${version#v}" --notes "Choose your system on the [download page](https://uselangrad.github.io/langrad-app/)."

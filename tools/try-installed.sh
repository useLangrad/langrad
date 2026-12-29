#!/usr/bin/env bash
# Tries an installed Langrad on this system: a real model answers, a worker
# learns from a file of examples and is used and exported, and the window opens
# and loads its page. Downloads a small model (270 MB).
#
# usage: tools/try-installed.sh ENGINE WINDOW [COMMAND_BEFORE_WINDOW...]
set -euo pipefail
[ $# -ge 2 ] || { sed -n '6p' "$0"; exit 2; }
engine=$1 window=$2; shift 2
manifest=$(cd "$(dirname "$0")/.." && pwd)/fixtures/smollm2-135m.json
LANGRAD_HOME=$(mktemp -d); made=$LANGRAD_HOME
trap 'rm -rf "$made" || true' EXIT
if command -v cygpath >/dev/null; then
  LANGRAD_HOME=$(cygpath -m "$LANGRAD_HOME"); manifest=$(cygpath -m "$manifest")
fi
export LANGRAD_HOME
"$engine" doctor
"$engine" models import --manifest "$manifest"
answer=$("$engine" ask "What is the capital of France?" --model smollm2-135m --max-tokens 40)
echo "answer: $answer"
grep -qi paris <<<"$answer"

# The built-in model is small enough to learn on any processor in short time.
here=$(dirname "$manifest")
"$engine" models import --manifest "$here/langrad-tiny.json"
"$engine" worker create pupil --model langrad-tiny
taught=$("$engine" --json teach pupil --from "$here/examples.csv")
echo "taught: $taught"
node -e 'const u = JSON.parse(process.argv[1]).unseen; if (!(u.after < u.before / 2)) process.exit(1)' "$taught"
"$engine" keep pupil 1
"$engine" ask "Sort this ticket: the app is very slow." --worker pupil
"$engine" export --worker pupil --out "$LANGRAD_HOME/taken"
[ -s "$LANGRAD_HOME/taken/model.gguf" ]
"$engine" models add "$LANGRAD_HOME/taken/model.gguf" --name back
rm "$LANGRAD_HOME/workers.db"

# The page asks for the workers as soon as it runs, which makes this file.
[ ! -e "$LANGRAD_HOME/workers.db" ]
"$@" "$window" & shown=$!
for _ in $(seq 60); do [ -e "$LANGRAD_HOME/workers.db" ] && break; sleep 1; done
[ -e "$LANGRAD_HOME/workers.db" ] || { echo "the window did not load its page" >&2; exit 1; }
sleep 3
kill -0 $shown || { echo "the window closed by itself" >&2; exit 1; }
kill $shown
echo "the window works"

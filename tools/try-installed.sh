#!/usr/bin/env bash
# Tries an installed Langrad on this system: a real model answers, and the
# window opens and loads its page. Downloads a small model (270 MB).
#
# usage: tools/try-installed.sh ENGINE WINDOW [COMMAND_BEFORE_WINDOW...]
set -euo pipefail
[ $# -ge 2 ] || { sed -n '5p' "$0"; exit 2; }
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

# The page asks for the workers as soon as it runs, which makes this file.
[ ! -e "$LANGRAD_HOME/workers.db" ]
"$@" "$window" & shown=$!
for _ in $(seq 60); do [ -e "$LANGRAD_HOME/workers.db" ] && break; sleep 1; done
[ -e "$LANGRAD_HOME/workers.db" ] || { echo "the window did not load its page" >&2; exit 1; }
sleep 3
kill -0 $shown || { echo "the window closed by itself" >&2; exit 1; }
kill $shown
echo "the window works"

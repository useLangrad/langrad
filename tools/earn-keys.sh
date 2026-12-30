#!/bin/bash
# Asks for the values of Cloudflare that Earn needs, in the terminal.
#
#   tools/earn-keys.sh          the three public values, into settings.js
#   tools/earn-keys.sh secret   the secret key of Turnstile, to Cloudflare
#
# The public values are written into apps/earn/src/settings.js and nothing is
# sent anywhere. The secret key is typed without being shown, is written to no
# file and goes only to Cloudflare; it can be set only after the server
# (langrad-earn) was deployed once. An empty answer keeps what is there.
set -euo pipefail
cd "$(dirname "$0")/../apps/earn"

if [ "${1:-}" = "secret" ]; then
  [ -x node_modules/.bin/cf ] || { echo "Run 'npm ci' in apps/earn first."; exit 1; }
  if ! node_modules/.bin/cf workers secrets list --worker langrad-earn >/dev/null 2>&1; then
    echo "The server langrad-earn is not on Cloudflare yet (or you are not signed in: cf auth login)."
    echo "Deploy it first, then run this again."
    exit 1
  fi
  printf "Secret key of the Turnstile widget (not shown while you type or paste): "
  IFS= read -rs secret; echo
  secret="$(printf %s "$secret" | tr -d '[:space:]')"
  [ -n "$secret" ] || { echo "Nothing entered, nothing changed."; exit 1; }
  if node_modules/.bin/cf workers secrets update TURNSTILE --worker langrad-earn --type secret_text --text "$secret" >/dev/null; then
    echo "Stored at Cloudflare as TURNSTILE for langrad-earn."
  else
    echo "Cloudflare refused it. Nothing was stored."; exit 1
  fi
  exit 0
fi

echo "Three public values. Press Enter to keep what is already set."
echo "Do NOT type the secret key of Turnstile here: it has its own step (tools/earn-keys.sh secret)."
echo
read -rp "1. Turnstile site key: " site
read -rp "2. Access team domain (like name.cloudflareaccess.com): " team
read -rp "3. Access audience (AUD) tag of the application for /earn-review: " audience

SITE="$site" TEAM="$team" AUDIENCE="$audience" node --input-type=module -e '
import { readFileSync, writeFileSync } from "node:fs";
const file = "src/settings.js", stop = (why) => { console.error("\nNothing was changed: " + why); process.exit(1); };
const site = process.env.SITE.trim(), audience = process.env.AUDIENCE.trim().toLowerCase();
const team = process.env.TEAM.trim().toLowerCase().replace(/^https?:\/\//, "").replace(/\/.*$/, "");
if (site && !/^[0-9]x[A-Za-z0-9_-]{15,}$/.test(site)) stop("the site key does not look like one (it starts with 0x4…).");
if (site && site.length > 30) stop("this is too long for a site key. It looks like the SECRET key. If it is, it was only typed here and stored nowhere.");
if (team && !/^[a-z0-9-]+\.cloudflareaccess\.com$/.test(team)) stop("the team domain must look like name.cloudflareaccess.com.");
if (audience && !/^[0-9a-f]{64}$/.test(audience)) stop("the audience tag must be 64 characters of 0-9 and a-f.");
let text = readFileSync(file, "utf8");
const now = /export const ACCESS = \{ team: "([^"]*)", audience: "([^"]*)" \};/.exec(text), key = /export const TURNSTILE_SITE = "([^"]*)";/.exec(text);
if (!now || !key) stop("settings.js does not have the expected lines.");
text = text.replace(key[0], `export const TURNSTILE_SITE = "${site || key[1]}";`).replace(now[0], `export const ACCESS = { team: "${team || now[1]}", audience: "${audience || now[2]}" };`);
writeFileSync(file, text);
const say = (v) => (v ? "set" : "STILL EMPTY");
console.log(`\nTurnstile site key: ${say(site || key[1])}\nAccess team domain: ${say(team || now[1])}\nAccess audience tag: ${say(audience || now[2])}\n\nWritten to apps/earn/src/settings.js. Nothing was sent anywhere.`);
'

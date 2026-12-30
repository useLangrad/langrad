// Writes the version and the check sums of the phone app into site/app. Run it
// after every change there; a test fails if it was forgotten.
//   node tools/app-version.mjs [--check]
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

const home = new URL("../site/app/", import.meta.url);
// What the app needs to open without internet, seen from site/app/.
const FILES = {
  "./": "text/html",
  "page.css": "text/css",
  "page.js": "text/javascript",
  "where.js": "text/javascript",
  "lessons.js": "text/javascript",
  "save.js": "text/javascript",
  "teacher.js": "text/javascript",
  "teach.js": "text/javascript",
  "chat.js": "text/javascript",
  "chats.js": "text/javascript",
  "models.js": "text/javascript",
  "words.js": "text/javascript",
  "device.js": "text/javascript",
  "../try/address.js": "text/javascript",
  "../try/words.js": "text/javascript", // the list of recovery words, also without internet
  "../try/limit.js": "text/javascript",
  "../try/market.js": "text/javascript",
  "../try/models.js": "text/javascript",
  "../try/vault.js": "text/javascript",
  "qr.svg": "image/svg+xml",
  "../icon.svg": "image/svg+xml",
  "../fonts/geist-latin-wght-normal.woff2": "font/woff2",
  "../fonts/geist-mono-latin-wght-normal.woff2": "font/woff2",
};
// The engines of /teach/ and /try/, each kept once somebody uses it in the app.
const ENGINES = {
  teach: {
    "../teach/worker.js": "text/javascript",
    "../teach/teach.wasm": "application/wasm",
    "../teach/card/teach.js": "text/javascript",
    "../teach/card/teach_bg.wasm": "application/wasm",
    "../teach/model/files.json": "application/json",
  },
  chat: {
    "../try/device.js": "text/javascript",
    "../try/card/langrad.js": "text/javascript",
    "../try/card/langrad_bg.wasm": "application/wasm",
  },
};
const read = (file) => readFileSync(new URL(file, home));
const sum = (bytes, form) => createHash("sha256").update(bytes).digest(form);

const page = read("index.html").toString().replace(/(<meta name="version" content=")[^"]*/, "$1");
const worker = read("sw.js").toString().replace(/^const VERSION = .*$/m, 'const VERSION = "";').replace(/^const FILES = .*$/m, "const FILES = {};").replace(/^const ENGINES = .*$/m, "const ENGINES = {};");
const signed = (all) => Object.fromEntries(Object.entries(all).map(([file, type]) => [file, file === "./" ? [type] : [type, `sha256-${sum(read(file), "base64")}`]]));
const files = signed(FILES);
const engines = Object.fromEntries(Object.entries(ENGINES).map(([name, all]) => [name, { id: sum(JSON.stringify(signed(all)), "hex").slice(0, 8), files: signed(all) }]));
const version = sum(page + worker + JSON.stringify([files, engines]), "hex").slice(0, 8);
const wanted = {
  "index.html": page.replace('name="version" content="', `$&${version}`),
  "sw.js": worker.replace('const VERSION = "";', `const VERSION = "${version}";`).replace("const FILES = {};", () => `const FILES = ${JSON.stringify(files)};`).replace("const ENGINES = {};", () => `const ENGINES = ${JSON.stringify(engines)};`),
};
for (const [file, text] of Object.entries(wanted)) {
  if (read(file).toString() === text) continue;
  if (process.argv.includes("--check")) { console.error(`site/app/${file} is out of date: run node tools/app-version.mjs`); process.exit(1); }
  writeFileSync(new URL(file, home), text);
}
console.log(version);

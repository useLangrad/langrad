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
  "qr.svg": "image/svg+xml",
  "../icon.svg": "image/svg+xml",
  "../fonts/geist-latin-wght-normal.woff2": "font/woff2",
  "../fonts/geist-mono-latin-wght-normal.woff2": "font/woff2",
};
const read = (file) => readFileSync(new URL(file, home));
const sum = (bytes, form) => createHash("sha256").update(bytes).digest(form);

const page = read("index.html").toString().replace(/(<meta name="version" content=")[^"]*/, "$1");
const worker = read("sw.js").toString().replace(/^const VERSION = .*$/m, 'const VERSION = "";').replace(/^const FILES = .*$/m, "const FILES = {};");
const files = Object.fromEntries(Object.entries(FILES).map(([file, type]) => [file, file === "./" ? [type] : [type, `sha256-${sum(read(file), "base64")}`]]));
const version = sum(page + worker + JSON.stringify(files), "hex").slice(0, 8);
const wanted = {
  "index.html": page.replace('name="version" content="', `$&${version}`),
  "sw.js": worker.replace('const VERSION = "";', `const VERSION = "${version}";`).replace("const FILES = {};", () => `const FILES = ${JSON.stringify(files)};`),
};
for (const [file, text] of Object.entries(wanted)) {
  if (read(file).toString() === text) continue;
  if (process.argv.includes("--check")) { console.error(`site/app/${file} is out of date: run node tools/app-version.mjs`); process.exit(1); }
  writeFileSync(new URL(file, home), text);
}
console.log(version);

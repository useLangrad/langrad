// The website with the away desk, on this computer, to try a shared worker
// whose computer is off.
//   tools/talk.sh /tmp/talk && node tools/try-away.mjs /tmp/talk [port]
// Then share with LANGRAD_AWAY=http://127.0.0.1:PORT/api/away langrad share NAME --away
// and open http://127.0.0.1:PORT/talk/#KEY. Quick answers are pretended here.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";
import { extname, join, normalize } from "node:path";
import { Desk, away } from "../apps/answers/src/away.js";

const [talk, port = "4795"] = process.argv.slice(2);
if (!talk) { console.error("usage: node tools/try-away.mjs FOLDER_OF_TALK [port]"); process.exit(2); }
const site = new URL("../site/", import.meta.url).pathname;
const db = new DatabaseSync(":memory:");
const desk = new Desk((text, ...values) => db.prepare(text).all(...values));
const kinds = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".json": "application/json", ".svg": "image/svg+xml", ".woff2": "font/woff2" };

createServer(async (q, r) => {
  const url = new URL(q.url, `http://127.0.0.1:${port}`);
  const chunks = [];
  for await (const c of q) chunks.push(c);
  if (url.pathname.startsWith("/api/away/")) {
    const answer = await away(new Request(url, { method: q.method, body: q.method === "POST" ? Buffer.concat(chunks) : undefined }), desk, "here");
    console.log(q.method, url.pathname, answer.status);
    r.writeHead(answer.status, { "content-type": "application/json", "cache-control": "no-store" });
    return r.end(await answer.text());
  }
  if (url.pathname === "/api/ask") {
    r.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
    for (const word of "This is a pretended quick answer, written by tools/try-away.mjs.".split(" ")) { r.write(word + " "); await new Promise((f) => setTimeout(f, 60)); }
    return r.end();
  }
  let path = normalize(url.pathname).replace(/\/$/, "/index.html");
  const file = path.startsWith("/talk/") ? join(talk, path.slice(6)) : join(site, path);
  try {
    const body = await readFile(file);
    r.writeHead(200, { "content-type": kinds[extname(file)] ?? "application/octet-stream" });
    r.end(body);
  } catch { r.writeHead(404); r.end("Not found"); }
}).listen(Number(port), "127.0.0.1", () => console.log(`http://127.0.0.1:${port}/talk/`));

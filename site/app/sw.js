// Written by tools/app-version.mjs: the version, and every file with its type and check sum.
const VERSION = "41d81c22";
const FILES = {"./":["text/html"],"page.css":["text/css","sha256-RwhLHps8G11XkUPFuVwTHIyWDyOCLIxk5zaTKERCKSs="],"page.js":["text/javascript","sha256-DzzqK7aXiQnXf+dc3vStkHG9Egbgghxn8Uo5QDPlBoA="],"where.js":["text/javascript","sha256-hyVPY0Gx0au+0c3YmB5eG/qKGAryzIql9T/y1Fzaj+c="],"qr.svg":["image/svg+xml","sha256-XVQ+KQzzE7X/yn2WiQ7/VafLa1JkOvX1XU7b4Dnp2ts="],"../icon.svg":["image/svg+xml","sha256-cLanUAkjRVdqFbqVVYdJwD0t4CU0sTSnYK5ZvbSSAdQ="],"../fonts/geist-latin-wght-normal.woff2":["font/woff2","sha256-GfnJJUaqMAwxIjXjElrxuBOU2NuaS8SkJc1bZB0tVOE="],"../fonts/geist-mono-latin-wght-normal.woff2":["font/woff2","sha256-aErVtTH4HUPB6McDgmLV23zcH2gAbgTWx3ae+o0zyMw="]};
// Keeps the app's own files, so that it opens without internet. Models stay
// where their engines put them; answers and lessons are never stored here.
const NAME = `langrad-app-${VERSION}`;
const HOME = self.registration.scope;
const at = (file) => new URL(file, HOME).href;
const OWN = new Set(Object.keys(FILES).map(at));

// Only the real file is kept: not a sign-in page or Cloudflare's question
// instead of it, and not a file of another version.
async function get(file) {
  const [type, sum] = FILES[file];
  const reply = await fetch(at(file), { cache: "reload", ...(sum && { integrity: sum }) });
  const got = reply.headers.get("content-type") ?? "";
  if (!reply.ok || reply.redirected || reply.headers.has("cf-mitigated") || got.split(";")[0].trim() !== type) throw new Error(`${file}: ${reply.status} ${got}`);
  // The page itself carries the version instead of a check sum.
  if (!sum && !(await reply.clone().text()).includes(`<meta name="version" content="${VERSION}">`)) throw new Error(`${file}: another version`);
  return reply;
}

self.addEventListener("install", (e) => e.waitUntil((async () => {
  const files = Object.keys(FILES);
  const replies = await Promise.all(files.map(get));
  const kept = await caches.open(NAME);
  await Promise.all(files.map((file, i) => kept.put(at(file), replies[i])));
})()));
// Waits here until the person presses Restart.
self.addEventListener("message", (e) => { if (e.data === "restart") self.skipWaiting(); });
self.addEventListener("activate", (e) => e.waitUntil((async () => {
  for (const name of await caches.keys()) if (name.startsWith("langrad-app-") && name !== NAME) await caches.delete(name);
  await self.clients.claim();
})()));
self.addEventListener("fetch", (e) => {
  const asked = e.request.url.split(/[?#]/)[0];
  const file = asked === at("index.html") ? HOME : asked;
  if (e.request.method !== "GET" || !OWN.has(file)) return;
  e.respondWith(caches.open(NAME).then((c) => c.match(file)).then((kept) => kept ?? fetch(e.request)));
});

// Written by tools/app-version.mjs: the version, and every file with its type and check sum.
const VERSION = "2041fba1";
const FILES = {"./":["text/html"],"page.css":["text/css","sha256-upQwZCyhTqGMjSdo6R1Vm+wspuIDGgb+z5MfJRUvFZI="],"page.js":["text/javascript","sha256-41ycMxawbyyhXuJez+8JKZ/hryOIBvDfXaFPas6HZPI="],"where.js":["text/javascript","sha256-hyVPY0Gx0au+0c3YmB5eG/qKGAryzIql9T/y1Fzaj+c="],"lessons.js":["text/javascript","sha256-MISFTLYsonlAn3mZEn6vMwkyFA1dFkVL3vyVnk3iUpU="],"save.js":["text/javascript","sha256-JEr20k/mwSmpnG+BJY3sSZXeEcnVXxBQ7g35SnV4RxQ="],"teacher.js":["text/javascript","sha256-WMtXsVpR5NfTFnmyU5wuVgjpzC2Dhe1l0U4f7+3J514="],"teach.js":["text/javascript","sha256-d7LhuOQ6nbErvGAr2YDqM2ZYOHjP6wgR9B0SUNgmrXw="],"qr.svg":["image/svg+xml","sha256-XVQ+KQzzE7X/yn2WiQ7/VafLa1JkOvX1XU7b4Dnp2ts="],"../icon.svg":["image/svg+xml","sha256-cLanUAkjRVdqFbqVVYdJwD0t4CU0sTSnYK5ZvbSSAdQ="],"../fonts/geist-latin-wght-normal.woff2":["font/woff2","sha256-GfnJJUaqMAwxIjXjElrxuBOU2NuaS8SkJc1bZB0tVOE="],"../fonts/geist-mono-latin-wght-normal.woff2":["font/woff2","sha256-aErVtTH4HUPB6McDgmLV23zcH2gAbgTWx3ae+o0zyMw="]};
// The engine that teaches. It is kept from the first time it is used.
const ENGINE = {"id":"2d09c21c","files":{"../teach/worker.js":["text/javascript","sha256-meI0Ln1jmwGKN4ZBcRFV+GvBBPt85ciTKp+p3pqIjos="],"../teach/teach.wasm":["application/wasm","sha256-Da1fK2GdIGdrhXVRx9Z6g6HhlMJ5Gp6fLOkun6O6cAY="],"../teach/card/teach.js":["text/javascript","sha256-ZuZ60rG7PCTayQsI/EUPaDgZyliAdweBKBxOafH9v58="],"../teach/card/teach_bg.wasm":["application/wasm","sha256-diYLhPjlDjIe+DVV+/B34n2ceILHzVAVgkIiE0HWrwU="],"../teach/model/files.json":["application/json","sha256-a/3Dzl3/7GXijCNYQJzdgflYi1etRCcXTlhkHHNk60s="]}};
// Keeps the app's own files, so that it opens without internet. Models stay
// where their engines put them; answers and lessons are never stored here.
const NAME = `langrad-app-${VERSION}`;
const TEACHER = `langrad-app-teach-${ENGINE.id}`; // apart, so that a new page needs no new engine
const HOME = self.registration.scope;
const at = (file) => new URL(file, HOME).href;
const OWN = new Set(Object.keys(FILES).map(at));
const USED = new Map(Object.keys(ENGINE.files).map((file) => [at(file), file]));

// Only the real file is kept: not a sign-in page or Cloudflare's question
// instead of it, and not a file of another version.
async function get(file) {
  const [type, sum] = FILES[file] ?? ENGINE.files[file];
  const reply = await fetch(at(file), { cache: "reload", ...(sum && { integrity: sum }) });
  const got = reply.headers.get("content-type") ?? "";
  if (!reply.ok || reply.redirected || reply.headers.has("cf-mitigated") || got.split(";")[0].trim() !== type) throw new Error(`${file}: ${reply.status} ${got}`);
  // The page itself carries the version instead of a check sum.
  if (!sum && !(await reply.clone().text()).includes(`<meta name="version" content="${VERSION}">`)) throw new Error(`${file}: another version`);
  return reply;
}

async function used(url) {
  const kept = await caches.open(TEACHER);
  const old = await kept.match(url);
  if (old) return old;
  const reply = await get(USED.get(url));
  await kept.put(url, reply.clone()).catch(() => {}); // a full phone still teaches online
  return reply;
}

self.addEventListener("install", (e) => e.waitUntil((async () => {
  const files = Object.keys(FILES);
  const replies = await Promise.all(files.map(get));
  const kept = await caches.open(NAME);
  await Promise.all(files.map((file, i) => kept.put(at(file), replies[i])));
  // Whoever teaches already also gets the new engine now, and not when offline.
  for (const name of (await caches.keys()).filter((n) => n.startsWith("langrad-app-teach-") && n !== TEACHER)) {
    for (const { url } of await (await caches.open(name)).keys()) if (USED.has(url)) await used(url);
  }
})()));
// Waits here until the person presses Restart. An old copy goes only when the
// page says that the new one works: the page itself, or the engine.
self.addEventListener("message", (e) => {
  if (e.data === "restart") return self.skipWaiting();
  if (e.data?.version === VERSION) e.waitUntil(tidy(e.data.works));
});
async function tidy(works) {
  // A newer version is on its way: its files are not old ones.
  if (self.registration.waiting || self.registration.installing) return;
  for (const name of await caches.keys()) {
    if (!name.startsWith("langrad-app-") || name === NAME || name === TEACHER) continue;
    if (name.startsWith("langrad-app-teach-") === (works === "engine")) await caches.delete(name);
  }
}
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));
self.addEventListener("fetch", (e) => {
  const asked = e.request.url.split(/[?#]/)[0];
  const file = asked === at("index.html") ? HOME : asked;
  if (e.request.method === "GET" && USED.has(asked)) return e.respondWith(used(asked).catch(() => fetch(e.request)));
  if (e.request.method !== "GET" || !OWN.has(file)) return;
  e.respondWith(caches.open(NAME).then((c) => c.match(file)).then((kept) => kept ?? fetch(e.request)));
});

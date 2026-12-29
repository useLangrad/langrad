const KEPT = { version: "", files: [] };
// The build wrote the line above.
// Keeps the page's own files, so that it opens without a network. Models are
// kept elsewhere, by store.js.
const NAME = `langrad-page-${KEPT.version}`;
const here = (file) => new URL(file, self.registration.scope).href;
const OWN = new Set(KEPT.files.map(here));

self.addEventListener("install", (e) => {
  const files = [...OWN].map((url) => new Request(url, { cache: "reload" }));
  e.waitUntil(caches.open(NAME).then((c) => c.addAll(files)));
});
self.addEventListener("activate", (e) => {
  const old = (names) => names.filter((n) => n.startsWith("langrad-page-") && n !== NAME);
  e.waitUntil(caches.keys().then((names) => Promise.all(old(names).map((n) => caches.delete(n)))).then(() => self.clients.claim()));
});
self.addEventListener("fetch", (e) => {
  const url = e.request.url.split(/[?#]/)[0];
  const file = url === here("") ? here("index.html") : url;
  if (e.request.method !== "GET" || !OWN.has(file)) return;
  e.respondWith(caches.open(NAME).then((c) => c.match(file)).then((kept) => kept ?? fetch(e.request)));
});

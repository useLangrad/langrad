// Damaged, cut off, stopped and repeated downloads. Run: node --test apps/trial/tests
import assert from "node:assert/strict";
import { test } from "node:test";
import { store } from "../page/store.js";
import { folder, server, sha } from "./fakes.mjs";

const bytes = (n, seed) => Uint8Array.from({ length: n }, (_, i) => (i * 31 + seed) % 251);
const FILES = { "a.bin": bytes(20, 1), "b.bin": bytes(100, 2) };
const PARTS = Object.entries(FILES).map(([path, b]) => ({ path, size: b.length, sha256: sha(b) }));
const MODEL = {
  name: "test", parts: PARTS,
  files: [{ name: "config.json", size: 20, parts: 1 }, { name: "model.safetensors", size: 100, parts: 1 }],
};
const digest = () => {
  let parts = [];
  return {
    add: (b) => parts.push(Buffer.from(b)),
    end: () => { const d = sha(Buffer.concat(parts)); parts = []; return d; },
  };
};
const setup = (options = {}, root = folder(options)) => {
  const net = server(FILES, options);
  return { root, net, store: store({ root, fetch: net.fetch, digest: digest(), base: "http://test/" }) };
};
const kind = (k) => (e) => (assert.equal(e.kind, k, e.stack), true);
const none = () => {};
const content = async (s) => Promise.all((await s.files(MODEL)).map(async (b) => new Uint8Array(await b.arrayBuffer())));

test("a model is downloaded once and then needs no network", async () => {
  const { root, net, store: s } = setup();
  assert.deepEqual(await s.look(MODEL), { got: 0, whole: false });
  await assert.rejects(s.files(MODEL), kind("missing"));
  const seen = [];
  await s.get(MODEL, (n) => seen.push(n));
  assert.equal(seen.at(-1), 120);
  assert.deepEqual(seen, [...seen].sort((a, b) => a - b));
  assert.deepEqual(await content(s), Object.values(FILES));
  const later = setup({ act: () => { throw new TypeError("offline"); } }, root);
  assert.deepEqual(await later.store.look(MODEL), { got: 120, whole: true });
  await later.store.get(MODEL, none);
  assert.deepEqual(await content(later.store), Object.values(FILES));
  assert.equal(later.net.asked.length, 0);
  assert.equal(net.asked.length, 2);
  await later.store.remove(MODEL);
  await later.store.remove(MODEL);
  assert.deepEqual(await later.store.look(MODEL), { got: 0, whole: false });
});

for (const broken of [true, false]) {
  test(`a download that ends early goes on where it ended (${broken ? "error" : "silent end"})`, async () => {
    const { root, store: s } = setup({ act: (url) => (url.endsWith("b.bin") ? { cut: 35, broken } : null) });
    await assert.rejects(s.get(MODEL, none), kind(broken ? "network" : "cut"));
    assert.deepEqual(await s.look(MODEL), { got: 55, whole: false });
    await assert.rejects(s.files(MODEL), kind("missing"));
    const next = setup({}, root);
    await next.store.get(MODEL, none);
    assert.deepEqual(next.net.asked, [["http://test/models/test/b.bin", 35]]);
    assert.deepEqual(await content(next.store), Object.values(FILES));
  });
}

test("a file in parts is one file again, and only the missing part is fetched", async () => {
  const joined = { ...MODEL, files: [{ name: "model.safetensors", size: 120, parts: 2 }] };
  const { root, store: s } = setup({ act: (url) => (url.endsWith("b.bin") ? { status: 500 } : null) });
  await assert.rejects(s.get(joined, none), kind("server"));
  const next = setup({}, root);
  await next.store.get(joined, none);
  assert.deepEqual(next.net.asked, [["http://test/models/test/b.bin", 0]]);
  const all = await next.store.files(joined);
  assert.equal(all.length, 1);
  assert.deepEqual(new Uint8Array(await all[0].arrayBuffer()), Uint8Array.from([...FILES["a.bin"], ...FILES["b.bin"]]));
});

test("a server that cannot continue sends the file again", async () => {
  const { root, store: s } = setup({ act: (url) => (url.endsWith("b.bin") ? { cut: 35 } : null) });
  await assert.rejects(s.get(MODEL, none), kind("cut"));
  const next = setup({ ranges: false }, root);
  await next.store.get(MODEL, none);
  assert.deepEqual(await content(next.store), Object.values(FILES));
});

test("a changed file is refused and erased", async () => {
  const other = FILES["b.bin"].slice();
  other[50] ^= 1;
  const { root, store: s } = setup({ act: (url) => (url.endsWith("b.bin") ? { bytes: other } : null) });
  await assert.rejects(s.get(MODEL, none), kind("damaged"));
  assert.deepEqual(await s.look(MODEL), { got: 20, whole: false });
  await assert.rejects(s.files(MODEL), kind("missing"));
  const next = setup({}, root);
  await next.store.get(MODEL, none);
  assert.deepEqual(await content(next.store), Object.values(FILES));
});

test("damage to the kept first part is found when the rest arrives", async () => {
  const { root, store: s } = setup({ act: (url) => (url.endsWith("b.bin") ? { cut: 35 } : null) });
  await assert.rejects(s.get(MODEL, none), kind("cut"));
  const kept = root.folders.get("langrad-models").folders.get("test").files.get(PARTS[1].sha256);
  kept.bytes[3] ^= 1;
  await assert.rejects(setup({}, root).store.get(MODEL, none), kind("damaged"));
  await setup({}, root).store.get(MODEL, none);
});

test("more bytes than were announced are refused", async () => {
  const long = { act: (url) => (url.endsWith("b.bin") ? { bytes: bytes(5000, 2) } : null) };
  const { net, store: s } = setup(long);
  await assert.rejects(s.get(MODEL, none), kind("damaged"));
  assert.equal(net.asked.length, 2);
  await assert.rejects(setup(long, null).store.get(MODEL, none), kind("damaged"));
});

test("wrong replies are refused", async () => {
  const { root, store: s } = setup({ act: () => ({ status: 500 }) });
  await assert.rejects(s.get(MODEL, none), kind("server"));
  await assert.rejects(setup({ act: () => ({ status: 206 }) }, root).store.get(MODEL, none), kind("server"));
  await assert.rejects(setup({ act: (url) => (url.endsWith("b.bin") ? { cut: 35 } : null) }, root).store.get(MODEL, none), kind("cut"));
  for (const range of ["bytes 0-99/100", "bytes 35-98/100", "bytes 35-99/900", ""]) {
    const odd = setup({ act: () => ({ status: 206, headers: { "Content-Range": range } }) }, root);
    await assert.rejects(odd.store.get(MODEL, none), kind("server"));
  }
});

test("stopping keeps what is here", async () => {
  const { root, store: s } = setup();
  await assert.rejects(s.get(MODEL, (n) => { if (n > 60) s.pause(); }), kind("paused"));
  const { got, whole } = await s.look(MODEL);
  assert.ok(got > 60 && got < 120 && !whole);
  await setup({}, root).store.get(MODEL, none);
});

test("two downloads at once: the second is refused", async () => {
  const { root, store: s } = setup();
  const first = s.get(MODEL, none);
  await assert.rejects(s.get(MODEL, none), kind("busy"));
  await assert.rejects(s.remove(MODEL), kind("busy"));
  await first;
  // In another tab.
  const kept = root.folders.get("langrad-models").folders.get("test").files;
  kept.delete(`${PARTS[1].sha256}.ok`);
  kept.get(PARTS[1].sha256).open = true;
  await assert.rejects(setup({}, root).store.get(MODEL, none), kind("elsewhere"));
});

test("a file that is whole and was never checked is checked, not fetched", async () => {
  const { root, store: s } = setup();
  await s.get(MODEL, none);
  root.folders.get("langrad-models").folders.get("test").files.delete(`${PARTS[1].sha256}.ok`);
  const next = setup({}, root);
  assert.equal((await next.store.look(MODEL)).whole, false);
  await next.store.get(MODEL, none);
  assert.equal(next.net.asked.length, 0);
});

test("without room or a private folder", async () => {
  const { store: s } = setup({ room: 60 });
  await assert.rejects(s.get(MODEL, none), kind("full"));
  assert.equal((await s.look(MODEL)).whole, false);
  const kept = setup({}, null);
  await kept.store.get(MODEL, none);
  assert.deepEqual(await content(kept.store), Object.values(FILES));
  assert.equal((await kept.store.look(MODEL)).whole, true);
  await kept.store.remove(MODEL);
  assert.equal((await kept.store.look(MODEL)).whole, false);
});

test("files of older versions are erased, those in use stay", async () => {
  const { root, store: s } = setup();
  await s.tidy([MODEL]);
  await s.get(MODEL, none);
  const all = root.folders.get("langrad-models");
  await (await all.getDirectoryHandle("gone", { create: true })).getFileHandle("x", { create: true });
  await all.folders.get("test").getFileHandle("0".repeat(64), { create: true });
  await s.tidy([MODEL]);
  assert.deepEqual([...all.folders.keys()], ["test"]);
  assert.equal(all.folders.get("test").files.size, 4);
  assert.equal((await s.look(MODEL)).whole, true);
  await setup({}, null).store.tidy([MODEL]);
});

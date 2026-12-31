import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { schnorr } from "@noble/curves/secp256k1.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { answer } from "../src/answer.js";
import { A_DAY, CARD, DONE, Desk, FROM_ONE, KEPT, LEFT, WAITING, away, wrong } from "../src/away.js";

const NOW = 1_800_000_000;
const to16 = (b) => [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
const secret = (n) => new Uint8Array(32).fill(n);
const key = (n) => to16(schnorr.getPublicKey(secret(n)));
const signed = (n, kind, to, content, at = NOW) => {
  const e = { pubkey: key(n), created_at: at, kind, tags: [["p", to]], content };
  const digest = sha256(new TextEncoder().encode(JSON.stringify([0, e.pubkey, e.created_at, e.kind, e.tags, e.content])));
  return { ...e, id: to16(digest), sig: to16(schnorr.sign(digest, secret(n))) };
};
const card = (n, at = NOW, content = '{"name":"Rust helper"}') => signed(n, CARD, key(n), content, at);
const desk = () => {
  const db = new DatabaseSync(":memory:");
  return new Desk((text, ...values) => db.prepare(text).all(...values));
};
const put = (d, event, who = "ann", now = NOW) =>
  away(new Request("https://langrad.com/api/away/put", { method: "POST", body: JSON.stringify(event) }), d, who, now);
const box = async (d, k, now = NOW) => (await away(new Request(`https://langrad.com/api/away/box?key=${k}`), d, "ann", now)).json();

test("only events as their writer signed them are taken", async () => {
  const good = signed(2, LEFT, key(1), "aa");
  assert.equal(wrong(good, NOW), undefined);
  for (const bad of [
    null, {}, { ...good, content: "ab" }, { ...good, sig: good.sig.replace(/.$/, (c) => (c === "0" ? "1" : "0")) },
    { ...good, pubkey: key(3) }, { ...good, kind: 1 }, signed(2, LEFT, "x", "aa"), signed(2, LEFT, key(1), "aa", NOW - 601),
    signed(2, LEFT, key(1), "a".repeat(100_001)), signed(2, CARD, key(1), "{}"), signed(2, DONE, key(1), "[]"),
    { ...good, tags: [["p", key(1)], ["x", 1]] },
  ]) assert.ok(wrong(bad, NOW), JSON.stringify(bad)?.slice(0, 80));
  const d = desk();
  assert.equal((await put(d, { ...good, content: "ab" })).status, 400);
  assert.equal((await put(d, "no")).status, 400);
  assert.equal((await away(new Request("https://langrad.com/api/away/put", { method: "POST", body: "x".repeat(220_001) }), d, "a", NOW)).status, 413);
  assert.equal((await away(new Request("https://langrad.com/api/away/box?key=zz"), d, "a", NOW)).status, 400);
  assert.equal((await away(new Request("https://langrad.com/api/away/other"), d, "a", NOW)).status, 404);
  assert.equal((await away(new Request("https://langrad.com/api/away/box?key=" + key(1)), undefined, "a", NOW)).status, 503);
});

test("a question waits for a worker that left its card, and the answer for the visitor", async () => {
  const d = desk();
  const question = signed(2, LEFT, key(1), "sealed question");
  // Without a card the worker takes nothing.
  assert.equal((await put(d, question)).status, 404);
  assert.equal((await put(d, card(1))).status, 200);
  assert.equal((await put(d, question)).status, 200);
  assert.equal((await put(d, question)).status, 200, "twice is once");
  const mine = await box(d, key(1));
  assert.equal(mine.card.id, card(1).id);
  assert.deepEqual(mine.left, [question]);
  // The worker answers the visitor, who has no card, and erases what it read.
  const reply = signed(1, LEFT, key(2), "sealed answer");
  assert.equal((await put(d, reply)).status, 200);
  assert.deepEqual((await box(d, key(2))).left, [reply]);
  // Nobody else can erase it.
  assert.equal((await put(d, signed(3, DONE, key(3), JSON.stringify([question.id])))).status, 200);
  assert.equal((await box(d, key(1))).left.length, 1);
  assert.equal((await put(d, signed(1, DONE, key(1), JSON.stringify([question.id])))).status, 200);
  assert.deepEqual((await box(d, key(1))).left, []);
  assert.equal((await put(d, signed(1, DONE, key(1), "no list"))).status, 400);
});

test("a newer card replaces the older one, and an empty one takes everything away", async () => {
  const d = desk();
  await put(d, card(1, NOW, '{"name":"Old"}'));
  await put(d, card(1, NOW + 5, '{"name":"New"}'));
  await put(d, card(1, NOW + 2, '{"name":"Between"}'));
  assert.equal((await box(d, key(1))).card.content, '{"name":"New"}');
  // Nobody else can write the card of a worker.
  assert.equal((await put(d, signed(2, CARD, key(1), '{"name":"Forged"}'))).status, 400);
  await put(d, signed(2, LEFT, key(1), "q"));
  assert.equal((await put(d, card(1, NOW + 9, ""))).status, 200);
  assert.deepEqual(await box(d, key(1)), { card: null, left: [] });
});

test("everything ends by itself", async () => {
  const d = desk();
  await put(d, card(1));
  await put(d, signed(2, LEFT, key(1), "q"));
  assert.equal((await box(d, key(1), NOW + KEPT[LEFT])).left.length, 1);
  assert.equal((await box(d, key(1), NOW + KEPT[LEFT] + 1)).left.length, 0);
  assert.ok((await box(d, key(1), NOW + KEPT[CARD])).card);
  assert.equal((await box(d, key(1), NOW + KEPT[CARD] + 1)).card, null);
  // The rows are erased, not only hidden.
  const later = NOW + KEPT[CARD] + 2;
  await put(d, card(3, later), "ann", later);
  assert.equal(d.sql("SELECT count(*) AS n FROM left")[0].n, 0);
  assert.equal(d.sql("SELECT count(*) AS n FROM cards")[0].n, 1);
});

test("nobody can fill the desk", async () => {
  const d = desk();
  await put(d, card(1));
  for (let i = 0; i < FROM_ONE; i++) assert.equal((await put(d, signed(2, LEFT, key(1), `q${i}`))).status, 200);
  const more = await put(d, signed(2, LEFT, key(1), "one more"));
  assert.equal(more.status, 429);
  assert.match((await more.json()).why, /still waiting/);
  // Many writers: the worker has room for a fixed number.
  let n = FROM_ONE;
  for (let w = 3; n < WAITING; w++, n++) assert.equal((await put(d, signed(w, LEFT, key(1), "q"), `v${w}`)).status, 200);
  assert.match((await (await put(d, signed(90, LEFT, key(1), "q"), "late")).json()).why, /Many questions/);
  // One visitor of the site, with many keys and many workers
  const e = desk();
  for (let w = 100; w < 100 + A_DAY / 4; w++) {
    await put(e, card(w), "bob");
    for (let v = 0; v < 4; v++) assert.equal((await put(e, signed(v + 2, LEFT, key(w), "q"), "bob")).status, 200);
  }
  await put(e, card(99), "bob");
  assert.match((await (await put(e, signed(2, LEFT, key(99), "q"), "bob")).json()).why, /enough messages for today/);
  assert.equal((await put(e, signed(2, LEFT, key(99), "q"), "eve")).status, 200);
  assert.equal((await put(e, signed(3, LEFT, key(99), "q", NOW + 86_400), "bob", NOW + 86_400)).status, 200, "a new day");
});

test("the website passes it on", async () => {
  const d = desk();
  const post = (event) => new Request("https://langrad.com/api/away/put", { method: "POST", headers: { "cf-connecting-ip": "1.2.3.4" }, body: JSON.stringify(event) });
  const now = Math.floor(Date.now() / 1000);
  const run = (request) => answer(request, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, d);
  assert.equal((await run(post(card(1, now)))).status, 200);
  const r = await run(new Request(`https://langrad.com/api/away/box?key=${key(1)}`));
  assert.equal((await r.json()).card.pubkey, key(1));
  assert.equal(r.headers.get("cache-control"), "no-store");
  // The second address of the server is only for the machines that build.
  assert.equal((await run(new Request(`https://langrad-answers.accuard.workers.dev/api/away/box?key=${key(1)}`))).status, 404);
});

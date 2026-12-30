import assert from "node:assert/strict";
import test from "node:test";
import { DatabaseSync } from "node:sqlite";
import { secp256k1 } from "@noble/curves/secp256k1.js";
import { keccak_256 } from "@noble/hashes/sha3.js";
import { BUILDER, GROUPS, LANGUAGES, SIZES, STYLES, builderText, findText } from "../../../site/own-model/order.js";
import { BASE, BATCHES, about, ask, job, read } from "../../builder/recipe.mjs";
import { answer } from "../src/answer.js";
import { MACHINES_A_DAY, machine, tick } from "../src/build.js";
import { Counter } from "../src/limits.js";
import { online } from "../src/online.js";
import { Kept, Pieces, file, mine, orders, place, state } from "../src/order.js";
import { WRITER, gateway } from "../src/gateway.js";
import { DEAREST, offers, runpod } from "../src/runpod.js";

const NOW = Date.UTC(2026, 11, 30, 12), MIN = 60_000;
const KEY = new Uint8Array(32).fill(7);
const hex = (b) => [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
const WALLET = "0x" + hex(keccak_256(secp256k1.getPublicKey(KEY, false).slice(1)).slice(12));
const signed = (text) => {
  const raw = new TextEncoder().encode(text), all = new Uint8Array([...new TextEncoder().encode(`\x19Ethereum Signed Message:\n${raw.length}`), ...raw]);
  const s = secp256k1.sign(keccak_256(all), KEY, { prehash: false, format: "recovered" });
  return "0x" + hex(s.slice(1)) + (27 + s[0]).toString(16);
};
const rows = (db) => (q, ...v) => { const s = db.prepare(q); if (/^\s*SELECT/i.test(q)) return s.all(...v); s.run(...v); return []; };
const word = (n) => BigInt(n).toString(16).padStart(64, "0");
const web = (body) => new Request("https://langrad.com/api/own-model/x", { method: "POST", headers: { origin: "https://langrad.com" }, body: JSON.stringify(body) });

/// A whole small world: `paid` says what the chain answers.
const world = () => {
  const w = { now: NOW, paid: { amount: 500n * 10n ** 12n, state: 0, token: 0 }, pods: new Map(), rents: 0, ended: [], refuse: null, silent: false, said: 0 };
  w.kept = new Kept(rows(new DatabaseSync(":memory:")));
  w.budget = new Counter(rows(new DatabaseSync(":memory:")));
  w.pieces = new Pieces(rows(new DatabaseSync(":memory:")));
  w.files = { getByName: () => w.pieces };
  w.chain = async () => ({ result: "0x" + word(w.paid.amount) + word(Math.floor(NOW / 1000)) + word(w.paid.token) + word(w.paid.state) });
  w.ai = { run: async (_, { messages, max_tokens }) => {
    if (w.silent) throw new Error("down");
    w.said++;
    const n = w.said, text = max_tokens === 160 ? "Fine.\nVerdict: pass" : JSON.stringify([...Array(8).keys()].map((i) => ({ q: `Question ${n} ${i}?`, a: `Answer ${n} ${i}.` })));
    assert.ok(messages.length);
    return { choices: [{ message: { content: text } }], usage: { neurons: 100 } };
  } };
  w.runpod = {
    offers: async () => [{ id: "card", name: "RTX A5000", price: 0.27 }],
    rent: async (name, offer, server, secret) => { if (w.refuse) throw w.refuse; w.rents++; w.secret = secret; const id = `pod${w.rents}`; w.pods.set(id, name); return id; },
    there: async (id) => w.pods.has(id),
    end: async (m) => { w.ended.push(m.id ?? m.name); w.pods.delete(m.id); },
  };
  w.tick = (more = 0) => { w.now += more; return tick({ kept: w.kept, budget: w.budget, ai: w.ai, writer: w.writer, chain: w.chain, runpod: w.runpod, server: "https://s.example", now: w.now }); };
  w.order = async (more = {}) => (await place(web({ type: "strategy-code", name: "desk-helper", style: "plain", size: "small", language: "en", purpose: "Explain order types to new traders.", wallet: WALLET, pay: "eth", ...more }), w.kept, "me", w.now)).json();
  w.ask = async (method, path, body, headers = {}, secret = w.secret) => {
    const r = await machine(new Request(`https://s.example/api/builder/${path}`, { method, headers: { "x-langrad-job": secret, ...headers }, body: body && (body instanceof Uint8Array ? body : JSON.stringify(body)) }), { kept: w.kept, files: w.files, ai: w.ai, writer: w.writer, budget: w.budget, program: "print(1)", now: w.now });
    return { status: r.status, body: r.headers.get("content-type")?.includes("json") ? await r.json() : await r.text() };
  };
  return w;
};
const report = { passed: true, trained: true, good: 9, tested: 10, untrained: 5, examples: 46, base: "qwen3-0.6b", bits: 4, general: { before: 18, after: 18, total: 25 } };

test("every kind, style, language and size has a recipe", () => {
  for (const g of GROUPS) for (const [type] of g.types) for (const s of SIZES) {
    const o = { type, name: "a-b", style: STYLES[0][0], size: s.id, language: LANGUAGES[0][0], purpose: 'Say """ hello.' };
    assert.ok(BASE[s.id] && about(o).length > 60 && !about(o).includes('"""'), type);
    assert.equal(about(o).includes("Limits:"), !!g.warning);
    for (let n = 0; n < BATCHES; n++) assert.equal(ask(o, n).length, 2);
  }
  const all = [...Array(56).keys()].map((n) => ({ question: `q${n}`, answer: "a" })), j = job({ type: "emails", name: "a-b", style: STYLES[0][0], size: "medium", language: "en", purpose: "x" }, all);
  assert.deepEqual([j.tests.length, j.lessons.length, j.model, j.bits], [10, 46, "qwen3-1.7b", 8]);
  assert.ok(!j.lessons.some((x) => j.tests.includes(x.question)));
});

test("broken, repeated and too long examples are left out", () => {
  const text = 'Sure:\n[{"q":"What is A?","a":"One."},{"q":"what is a","a":"Two."},{"q":"","a":"x"},{"q":"Long?","a":"' + "x".repeat(1501) + '"},{"q":"何ですか?","a":"はい"},7]';
  assert.deepEqual(read(text), [{ question: "What is A?", answer: "One." }, { question: "何ですか?", answer: "はい" }]);
  assert.deepEqual(read("no list"), []);
});

test("a paid order goes from the payment to the download, and the machine ends", async () => {
  const w = world(), { id, key } = await w.order();
  await w.tick();
  assert.equal(w.kept.work(id), null); // not paid: nothing happens
  w.paid.state = 1;
  await w.tick(MIN); // seen as paid, and half of the examples are written
  assert.equal(w.kept.work(id).step, "queued");
  await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.kept.work(id).examples.length], ["waiting", 112]);
  await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.rents], ["starting", 1]);
  assert.equal(w.kept.work(id).machine.id, "pod1");

  assert.equal((await w.ask("GET", "program")).body, "print(1)");
  const j = (await w.ask("GET", "job")).body;
  assert.deepEqual([j.name, j.model, j.manifest.name, j.tests.length], ["desk-helper", "qwen3-1.7b", "qwen3-1.7b", 10]);
  assert.equal(JSON.stringify(j).includes(WALLET.slice(2)), false);
  await w.ask("POST", "step", { step: "training" });
  const look = async (k = key) => (await state(web({ id, wallet: WALLET, key: k }), w.kept, w.chain)).json();
  assert.deepEqual((await look()).work.step, "training");
  assert.match((await look("0".repeat(64))).why, /no key/);
  // Neither the secret of the machine nor the examples reach the customer.
  assert.deepEqual(Object.keys((await look()).work).sort(), ["at", "file", "report", "step"]);
  assert.deepEqual((await w.ask("POST", "judge", { answers: Array(10).fill("yes") })).body, { good: 10 });
  assert.equal((await w.ask("POST", "judge", { answers: ["one"] })).status, 400);

  const parts = [new Uint8Array(1000).fill(1), new Uint8Array(500).fill(2)];
  for (const [n, p] of parts.entries()) assert.equal((await w.ask("PUT", "part", p, { "x-part": String(n) })).status, 200);
  const get = (k) => { const f = new FormData(); f.set("id", id); f.set("key", k); return file(new Request("https://langrad.com/api/own-model/file", { method: "POST", body: f }), w.kept, w.files, w.chain); };
  assert.equal((await get(key)).status, 404); // not ready
  const done = { step: "ready", report, parts: 2, size: 1500, sha256: "ab".repeat(32) };
  assert.equal((await w.ask("POST", "step", { ...done, size: 1499 })).status, 409);
  assert.equal((await w.ask("POST", "step", { ...done, report: { ...report, passed: false } })).status, 400);
  assert.equal((await w.ask("POST", "step", done)).status, 200);
  assert.equal((await w.ask("GET", "job")).status, 403); // its work is over
  await w.tick(MIN);
  assert.deepEqual([w.ended, w.kept.work(id).machine, w.kept.work(id).examples], [["pod1"], null, null]);
  const got = await get(key);
  assert.equal(got.status, 200);
  assert.deepEqual(new Uint8Array(await got.arrayBuffer()), new Uint8Array([...parts[0], ...parts[1]]));
  assert.equal((await get("1".repeat(64))).status, 404);
  w.paid.state = 3;
  assert.equal((await get(key)).status, 410); // paid back
  await w.tick(MIN);
  assert.equal(w.rents, 1);
});

test("too little money, the wrong money and an old order start nothing", async () => {
  for (const paid of [{ amount: 1n, state: 1, token: 0 }, { amount: 10n ** 30n, state: 1, token: 1 }]) {
    const w = world(), { id } = await w.order();
    w.paid = paid;
    await w.tick(MIN);
    assert.equal(w.kept.work(id), null);
  }
  const w = world(), { id } = await w.order();
  w.paid.state = 1;
  await w.tick(3 * 3600_000);
  assert.equal(w.kept.work(id), null);
  await state(web({}), w.kept, w.chain);
});

test("an order paid long ago starts when its customer looks", async () => {
  const w = world(), { id, key } = await w.order();
  w.paid.state = 1;
  const said = await (await state(web({ id, wallet: WALLET, key }), w.kept, w.chain)).json();
  assert.equal(said.work.step, "queued");
  assert.equal(w.kept.work(id).step, "queued");
});

test("many unpaid orders do not hide a paid one", async () => {
  const w = world(), ids = [];
  for (let n = 0; n < 19; n++) ids.push((await w.order()).id);
  const plain = w.chain, asked = new Set();
  w.chain = async (b) => { asked.add(b.params[0].data.slice(-64)); return plain(b); };
  for (let n = 0; n < 3; n++) await w.tick(MIN);
  assert.equal(asked.size, 19);
});

test("a machine that breaks is replaced once, then the order fails", async () => {
  const w = world(), { id } = await w.order();
  w.paid.state = 1;
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  w.pods.clear(); // gone by itself
  await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.kept.work(id).tries], ["waiting", 1]);
  const old = w.secret;
  await w.tick(MIN);
  assert.equal(w.rents, 2);
  assert.equal((await w.ask("GET", "job", undefined, {}, old)).status, 403);
  await w.ask("POST", "step", { step: "broken", why: "no graphics card" });
  await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.kept.work(id).why, w.kept.work(id).machine], ["failed", "no graphics card", null]);
  assert.equal(w.pods.size, 0);
  await w.tick(MIN);
  assert.equal(w.rents, 2);
});

test("a machine that hangs is ended when its time is over", async () => {
  const w = world(), { id } = await w.order();
  w.paid.state = 1;
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  await w.tick(60 * MIN);
  assert.equal(w.ended.length, 0);
  await w.tick(36 * MIN);
  assert.deepEqual([w.ended, w.kept.work(id).step], [["pod1"], "waiting"]);
  assert.equal((await w.ask("GET", "job")).status, 403);
});

test("when nobody knows whether a machine was rented, it is ended by its name", async () => {
  const w = world(), { id } = await w.order();
  w.paid.state = 1;
  w.refuse = new Error("timeout");
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  const { name } = w.kept.work(id).machine;
  await w.tick(4 * MIN);
  assert.deepEqual(w.ended, [name]);
  // A clear no rents nothing, and the order waits.
  const v = world(), other = await v.order();
  v.paid.state = 1;
  v.refuse = Object.assign(new Error("no money"), { status: 402 });
  await v.tick(MIN); await v.tick(MIN); await v.tick(MIN);
  assert.deepEqual([v.kept.work(other.id).step, v.kept.work(other.id).machine, v.kept.work(other.id).tries], ["waiting", null, undefined]);
});

test("one machine at a time, and not more than the most in a day", async () => {
  const w = world(), a = await w.order(), b = await w.order({ name: "other-one" });
  w.paid.state = 1;
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  assert.equal(w.rents, 1);
  assert.deepEqual([a, b].map(({ id }) => w.kept.work(id).step).sort(), ["starting", "waiting"]);
  for (let n = 1; n < MACHINES_A_DAY; n++) w.kept.rented(a.id, "2026-12-30", {});
  w.pods.clear();
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  assert.equal(w.rents, 1);
});

test("no machine is rented for an order that was paid back, or without a key", async () => {
  const w = world(), { id } = await w.order();
  w.paid.state = 1;
  const { runpod: r } = w;
  w.runpod = null;
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  assert.equal(w.kept.work(id).step, "waiting");
  w.runpod = r;
  w.paid.state = 3;
  await w.tick(MIN);
  assert.deepEqual([w.rents, w.kept.work(id).step], [0, "failed"]);
});

test("when the larger model is silent, the order waits and loses nothing", async () => {
  const w = world(), { id } = await w.order();
  w.paid.state = 1; w.silent = true;
  await w.tick(MIN);
  assert.equal(w.kept.work(id).step, "queued");
  w.silent = false;
  await w.tick(MIN);
  assert.equal(w.kept.work(id).step, "queued"); // not every minute
  await w.tick(10 * MIN); await w.tick(MIN);
  assert.equal(w.kept.work(id).step, "waiting");
});

test("a wallet finds its orders again, and only the builder sees all of them", async () => {
  const w = world(), { id, key } = await w.order();
  const real = new Date(Date.now() + 86_400_000).toISOString().slice(0, 10);
  const found = await (await mine(web({ pass: { wallet: WALLET, until: real, signature: signed(findText(WALLET, real)) } }), w.kept)).json();
  assert.deepEqual(found.orders.map((o) => [o.id, o.key]), [[id, key]]);
  // A signature for another text opens nothing.
  assert.equal((await mine(web({ pass: { wallet: WALLET, until: real, signature: signed(builderText(WALLET, real)) } }), w.kept)).status, 400);
  assert.equal((await orders(web({ pass: { wallet: WALLET, until: real, signature: signed(builderText(WALLET, real)) } }), w.kept, w.chain)).status, 403);
  assert.equal((await orders(web({ pass: { wallet: BUILDER, until: real, signature: signed(builderText(BUILDER, real)) } }), w.kept, w.chain)).status, 403);
});

test("the second address is only for machines, and the website has no way to them", async () => {
  const hit = (url) => answer(new Request(url), null, null, null, null, null, null, async () => new Response("machine"));
  assert.equal(await (await hit("https://x.workers.dev/api/builder/job")).text(), "machine");
  assert.equal((await hit("https://x.workers.dev/api/ask")).status, 404);
  assert.equal((await hit("https://langrad.com/api/builder/job")).status, 404);
});

test("the cheapest fitting card is taken, and the machine is told to end", async () => {
  const card = (more) => ({ id: "a", name: "RTX A5000", manufacturer: "NVIDIA", secure: true, availability: "LOW", memory: 24, price: { secure: 0.27 }, ...more });
  assert.deepEqual(offers({ gpus: [card(), card({ id: "b", price: { secure: 0.24 } }), card({ id: "c", availability: "NONE" }), card({ id: "d", memory: 8 }), card({ id: "e", price: { secure: DEAREST + 0.01 } }), card({ id: "f", name: "H100" })] }).map((o) => o.id), ["b", "a"]);
  assert.deepEqual(offers(null), []);
  const sent = [];
  const r = runpod("secret-key", async (url, o) => { sent.push([o.method, url, o.body && JSON.parse(o.body), o.headers.authorization]); return Response.json(o.method === "POST" ? { id: "abc123" } : { pods: [{ id: "x1", name: "mine" }, { id: "x2", name: "other" }] }); });
  assert.equal(await r.rent("mine", { id: "b" }, "https://s", "job", NOW), "abc123");
  const body = sent[0][2];
  assert.deepEqual([body.restarts, body.stopAt, body.cmd.slice(0, 2), body.gpu], [{ policy: "NEVER", terminateOnExit: true }, "2026-12-30T13:35:00Z", ["timeout", "90m"], { id: "b", count: 1 }]);
  assert.ok(!JSON.stringify(body).includes("secret-key"));
  await r.end({ name: "mine" });
  assert.deepEqual(sent.filter(([m]) => m === "DELETE").map(([, u]) => u.split("/").pop()), ["x1"]);
  const no = runpod("k", async () => Response.json({ detail: "no funds" }, { status: 402 }));
  await assert.rejects(no.offers(), /402: no funds/);
});

test("the gateway writes and judges, and Cloudflare steps in when it fails", async () => {
  const w = world(), { id } = await w.order(), sent = [];
  let up = true, n = 0;
  w.writer = gateway("gateway-key", async (url, o) => {
    if (!up) return Response.json({ error: { message: "no credit" } }, { status: 402 });
    const body = JSON.parse(o.body); sent.push([url, body.model, o.headers.authorization]); n++;
    return Response.json({ choices: [{ message: { content: body.max_tokens === 160 ? "Wrong.\nVerdict: fail" : JSON.stringify([...Array(8).keys()].map((i) => ({ q: `Asked ${n} ${i}?`, a: "Yes." }))) } }] });
  });
  w.paid.state = 1;
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.kept.work(id).examples.length, w.said, sent.length], ["starting", 112, 0, 14]);
  assert.deepEqual(sent[0], ["https://ai-gateway.vercel.sh/v1/chat/completions", WRITER, "Bearer gateway-key"]);
  const answers = Array(10).fill("x");
  assert.deepEqual((await w.ask("POST", "judge", { answers })).body, { good: 0 });
  up = false;
  assert.deepEqual((await w.ask("POST", "judge", { answers })).body, { good: 10 });
  assert.equal(w.said, 10);
});

test("a paid order answers online within its number, and says what answers", async () => {
  const w = world(), { id, key } = await w.order(), seen = [];
  let up = true;
  const writer = async (b) => { seen.push(b); if (!up) throw new Error("down"); return "An answer."; };
  const go = async (more = {}, by = writer) => { const r = await online(web({ id, key, question: "What is a limit order?", ...more }), w.kept, by, w.chain); return [r.status, await r.json()]; };
  assert.equal((await go())[0], 402);
  w.paid.state = 1;
  assert.deepEqual(await go({ turns: [["a", "b"], ["", "x"], 7] }), [200, { answer: "An answer.", left: 199 }]);
  assert.match(seen[0].messages[0].content, /DeepSeek V3\.2/);
  assert.equal(seen[0].messages.length, 4);
  assert.equal((await go({ key: "0".repeat(64) }))[0], 404);
  assert.equal((await go({ question: "x".repeat(2001) }))[0], 400);
  assert.equal((await go({}, null))[0], 503);
  up = false;
  assert.equal((await go())[0], 502);
  assert.equal(w.kept.used(id), 1); // a failed one is not counted
  up = true;
  for (let n = 1; n < 200; n++) w.kept.use(id, 200);
  assert.equal((await go())[0], 429);
  w.paid.state = 2;
  w.kept.unuse(id);
  assert.equal((await go())[0], 200);
  w.paid.state = 3;
  assert.equal((await go())[0], 410);
  w.paid = { amount: 1n, state: 1, token: 0 };
  assert.equal((await go())[0], 402);
});

test("when Runpod refuses the key, the owner reads why and the order tries again", async () => {
  const w = world(), { id } = await w.order(), good = w.runpod.offers;
  w.paid.state = 1;
  w.runpod.offers = async () => { throw new Error("Runpod answers 401: no such key"); };
  await w.tick(MIN); await w.tick(MIN); await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.kept.work(id).why], ["waiting", "Runpod answers 401: no such key"]);
  w.runpod.offers = good;
  await w.tick(2 * MIN + 1);
  assert.equal(w.kept.work(id).step, "starting");
});

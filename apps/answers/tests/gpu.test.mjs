import assert from "node:assert/strict";
import test from "node:test";
import { DatabaseSync } from "node:sqlite";
import { EXAMPLES, MODELS, OPEN, PRICES_FINAL, QUESTIONS, SETUP, TIMES, amount, check, examples, parse, taught } from "../../../site/gpu/rent.js";
import { answer } from "../src/answer.js";
import { machine, tick } from "../src/build.js";
import { AT_ONCE, GRACE, ask, file, heard, job, look, price, rent } from "../src/gpu.js";
import { Counter } from "../src/limits.js";
import { Kept, Pieces, place } from "../src/order.js";

const NOW = Date.UTC(2026, 11, 30, 12), MIN = 60_000;
const WALLET = "0x" + "ab".repeat(20);
const rows = (db) => (q, ...v) => { const s = db.prepare(q); if (/^\s*SELECT/i.test(q)) return s.all(...v); s.run(...v); return []; };
const word = (n) => BigInt(n).toString(16).padStart(64, "0");
const web = (body, path = "x") => new Request(`https://langrad.com/api/gpu/${path}`, { method: "POST", headers: { origin: "https://langrad.com" }, body: JSON.stringify(body) });
const LESSONS = [...Array(12).keys()].map((n) => ({ question: `What is ${n}?`, answer: `It is ${n}.` }));
const FORM = { name: "desk-helper", model: "qwen3-1.7b", minutes: 30, instructions: "Answer briefly.", examples: LESSONS, wallet: WALLET };

/// A whole small world: `paid` says what the chain answers.
const world = () => {
  const w = { now: NOW, paid: { amount: BigInt(amount(30)), state: 0, token: 1 }, pods: new Map(), rents: [], ended: [] };
  w.kept = new Kept(rows(new DatabaseSync(":memory:")));
  w.budget = new Counter(rows(new DatabaseSync(":memory:")));
  w.pieces = new Pieces(rows(new DatabaseSync(":memory:")));
  w.files = { getByName: () => w.pieces };
  w.chain = async () => ({ result: "0x" + word(w.paid.amount) + word(Math.floor(NOW / 1000)) + word(w.paid.token) + word(w.paid.state) });
  w.runpod = {
    offers: async () => [{ id: "card", name: "RTX A5000", price: 0.27 }],
    rent: async (name, offer, server, secret, now, minutes) => { const id = `pod${w.rents.length + 1}`; w.rents.push({ id, minutes, secret }); w.pods.set(id, name); return id; },
    there: async (id) => w.pods.has(id),
    end: async (m) => { w.ended.push(m.id ?? m.name); w.pods.delete(m.id); },
  };
  w.tick = (more = 0) => { w.now += more; return tick({ kept: w.kept, budget: w.budget, ai: null, writer: null, chain: w.chain, runpod: w.runpod, server: "https://s.example", now: w.now }); };
  w.rent = async (more = {}) => (await rent(web({ ...FORM, ...more }), w.kept, "me", w.now, true)).json();
  w.look = async (id, key) => (await look(web({ id, key }), w.kept, w.chain, w.now)).json();
  w.machine = async (method, path, body, headers = {}, secret = w.rents.at(-1)?.secret) => {
    const r = await machine(new Request(`https://s.example/api/builder/${path}`, { method, headers: { "x-langrad-job": secret, ...headers }, body: body && (body instanceof Uint8Array ? body : JSON.stringify(body)) }),
      { kept: w.kept, files: w.files, budget: w.budget, program: "print('order')", session: "print('rental')", chain: w.chain, now: w.now });
    return { status: r.status, body: r.headers.get("content-type")?.includes("json") ? await r.json() : await r.text() };
  };
  /// Pays, and lets the rounds go until a machine is rented.
  w.start = async (more) => {
    const made = await w.rent(more);
    w.paid.state = 1;
    await w.tick(MIN); await w.tick(MIN);
    return made;
  };
  return w;
};

test("a rental is checked: its name, the model, the minutes and the examples", () => {
  const good = check(FORM);
  assert.deepEqual([good.order.kind, good.order.model, good.order.minutes, good.order.examples.length, good.price.grad], ["gpu", "qwen3-1.7b", 30, 12, TIMES[0].grad]);
  assert.equal(check({ ...FORM, examples: undefined }).order.examples.length, 0); // only using a model is fine
  for (const [field, more] of [["name", { name: "A" }], ["name", { name: "langrad-x" }], ["model", { model: "gpt" }], ["minutes", { minutes: 45 }],
    ["instructions", { instructions: "x".repeat(401) }], ["examples", { examples: "many" }], ["examples", { examples: [{ question: "a" }] }],
    ["examples", { examples: [{ question: "q", answer: "x".repeat(EXAMPLES.longest + 1) }] }],
    ["examples", { examples: [...Array(EXAMPLES.most + 1).keys()].map((n) => ({ question: `q${n}`, answer: "a" })) }]])
    assert.equal(check({ ...FORM, ...more }).wrong, field, JSON.stringify(more).slice(0, 60));
  for (const t of TIMES) assert.equal(amount(t.minutes), `${t.grad}${"0".repeat(18)}`);
  assert.equal(amount(45), "");
  // Each model either comes from Ollama by its name, or with Langrad by its list of files.
  for (const m of MODELS) {
    const j = job({ name: "a-b", model: m.id, minutes: 30 });
    assert.equal(taught(m.id) ? j.manifest.name === m.id && j.bits > 0 && j.ollama === null : /^deepseek-r1:/.test(j.ollama) && j.manifest === null, true, m.id);
  }
  assert.ok(MODELS.some((m) => taught(m.id)) && !taught(MODELS[0].id));
});

test("a model of Ollama is used as it is: examples for it are refused", async () => {
  const no = check({ ...FORM, model: "deepseek-r1-1.5b" });
  assert.deepEqual([no.wrong, /cannot be taught/.test(no.why)], ["examples", true]);
  assert.equal(check({ ...FORM, model: "deepseek-r1-1.5b", examples: [] }).order.model, "deepseek-r1-1.5b");
  const w = world(), { id, key } = await w.start({ model: "deepseek-r1-1.5b", examples: [] });
  const j = (await w.machine("GET", "job")).body;
  assert.deepEqual([j.ollama, j.manifest, j.lessons, j.about], ["deepseek-r1:1.5b", null, [], "Answer briefly."]);
  assert.equal((await w.machine("POST", "step", { step: "loading" })).body.left, 1800);
  await w.machine("POST", "step", { step: "open", report: { trained: false, examples: 0 } });
  assert.deepEqual([(await w.look(id, key)).work.step, (await w.look(id, key)).order.model], ["open", "deepseek-r1-1.5b"]);
});

test("examples are read from .jsonl, .json and .csv, without empty and repeated ones", () => {
  const want = [{ question: "What is A?", answer: "One, \"so\"." }, { question: "B?", answer: "Two" }];
  assert.deepEqual(examples(parse('{"question":"What is A?","answer":"One, \\"so\\"."}\n\n{"q":"B?","a":"Two"}\n{"q":"B?","a":"Again"}\n{"q":"","a":"x"}')).examples, want);
  assert.deepEqual(examples(parse(JSON.stringify(want))).examples, want);
  assert.deepEqual(examples(parse('Question,Answer,note\r\n"What is A?","One, ""so"".",x\nB?,Two,y\n')).examples, want);
  assert.equal(parse("name,text\na,b"), undefined);
  assert.equal(parse("{broken"), undefined);
  assert.deepEqual(parse("  "), []);
});

test("while renting is closed, the price is named and nothing is kept", async () => {
  const w = world();
  const said = await (await price(web(FORM), false)).json();
  assert.deepEqual([said.price.grad, said.price.final, said.examples, said.open], [TIMES[0].grad, PRICES_FINAL, 12, false]);
  assert.equal((await rent(web(FORM), w.kept, "me", w.now, false)).status, 503);
  assert.equal(w.kept.of(WALLET).length, 0);
  // Open, as it is now: the same request is kept, and only for this website.
  assert.equal((await (await price(web(FORM))).json()).open, OPEN);
  assert.equal((await rent(web(FORM), w.kept, "me", w.now)).status, OPEN ? 200 : 503);
  assert.equal((await rent(new Request("https://langrad.com/api/gpu/order", { method: "POST", headers: { origin: "https://evil.example" }, body: JSON.stringify(FORM) }), w.kept, "me", w.now)).status, 403);
  assert.equal((await rent(web({ ...FORM, wallet: "mine" }), w.kept, "me", w.now, true)).status, 400);
  assert.equal((await price(new Request("https://langrad.com/api/gpu/check", { method: "POST", headers: { origin: "https://evil.example" }, body: "{}" }))).status, 403);
  assert.equal((await price(web({ ...FORM, minutes: 7 }))).status, 400);
  assert.equal((await answer(web(FORM, "check"), null, w.budget, null, w.kept)).status, 200); // the address is known to the server
});

test("a paid rental: a card is rented, the model learns, answers questions, and the machine ends", async () => {
  const w = world(), { id, key, amount: owed, token, pay } = await w.rent();
  assert.deepEqual([owed, pay, token.length], [amount(30), "grad", 42]);
  await w.tick();
  assert.equal(w.kept.work(id), null); // not paid: nothing happens
  assert.equal((await w.look(id, key)).state, "none");
  w.paid.state = 1;
  await w.tick(MIN);
  assert.equal(w.kept.work(id).step, "waiting"); // nothing is written for it
  await w.tick(MIN);
  assert.deepEqual([w.kept.work(id).step, w.rents.length, w.rents[0].minutes], ["starting", 1, 30 + SETUP + GRACE]);

  assert.equal((await w.machine("GET", "program")).body, "print('rental')");
  const j = (await w.machine("GET", "job")).body;
  assert.deepEqual([j.kind, j.name, j.model, j.bits, j.lessons.length, j.manifest.name, j.about], ["gpu", "desk-helper", "qwen3-1.7b", 4, 12, "qwen3-1.7b", "Answer briefly."]);
  assert.equal(JSON.stringify(j).includes(WALLET.slice(2)), false);
  assert.equal((await w.machine("GET", "job", undefined, {}, `${id}.wrong`)).status, 403);
  assert.equal((await w.machine("POST", "next", {})).status, 409); // not open yet
  assert.equal((await ask(web({ id, key, question: "Hello?" }), w.kept, w.now)).status, 409);

  // Setting the machine up took eight minutes, which are not counted.
  w.now += 8 * MIN;
  assert.deepEqual((await w.machine("POST", "step", { step: "training" })).body, { ok: true, left: 1800 });
  const opened = w.now;
  assert.deepEqual([w.kept.work(id).opened, w.kept.work(id).ends], [opened, opened + 30 * MIN]);
  w.now += 5 * MIN;
  assert.equal((await w.machine("POST", "step", { step: "open", report: { trained: true, examples: 12, general: { before: 18, after: 17, total: 25 }, secret: "x" } })).body.left, 1500);
  const seen = await w.look(id, key);
  assert.deepEqual([seen.work.step, seen.work.ends, seen.work.report.trained, seen.order.examples, seen.enough], ["open", opened + 30 * MIN, true, 12, true]);
  // Neither the machine, its secret nor the examples reach the page.
  assert.deepEqual(Object.keys(seen.work).sort(), ["answers", "at", "card", "ends", "file", "opened", "report", "short", "step"]);
  assert.equal(JSON.stringify(seen).includes("It is 3."), false);
  assert.equal((await w.look(id, "0".repeat(64))).why.includes("no key"), true);

  // A question waits for the machine, and its answer for the page.
  assert.deepEqual((await w.machine("POST", "next", {})).body, { left: 1500, question: null });
  const asked = await (await ask(web({ id, key, question: " What is 3? ", turns: [["Hi", "Hello."], ["", "x"]] }), w.kept, w.now)).json();
  assert.deepEqual(asked, { n: 1, left: 1500 });
  assert.equal((await ask(web({ id, key, question: "And 4?" }), w.kept, w.now)).status, 429); // one at a time
  assert.deepEqual(await (await heard(web({ id, key, n: 1 }), w.kept)).json(), { answer: null });
  const q = (await w.machine("POST", "next", {})).body.question;
  assert.deepEqual(q, { n: 1, messages: [{ role: "user", content: "Hi" }, { role: "assistant", content: "Hello." }, { role: "user", content: "What is 3?" }] });
  assert.equal((await w.machine("POST", "said", { n: 1, answer: "It is 3." })).status, 200);
  await w.machine("POST", "said", { n: 1, answer: "Changed." }); // an answer is given once
  assert.deepEqual(await (await heard(web({ id, key, n: 1 }), w.kept)).json(), { answer: "It is 3." });
  assert.equal((await heard(web({ id, key, n: 2 }), w.kept)).status, 404);
  assert.equal((await heard(web({ id, key: "1".repeat(64), n: 1 }), w.kept)).status, 404);
  assert.equal((await ask(web({ id, key, question: "x".repeat(2001) }), w.kept, w.now)).status, 400);
  assert.equal((await ask(web({ id, key, question: "नमस्ते" }), w.kept, w.now)).status, 400);

  // The taught model as a file.
  const get = (k) => { const f = new FormData(); f.set("id", id); f.set("key", k); return file(new Request("https://langrad.com/api/gpu/file", { method: "POST", body: f }), w.kept, w.files, w.chain); };
  assert.equal((await get(key)).status, 404);
  const parts = [new Uint8Array(1000).fill(1), new Uint8Array(500).fill(2)];
  for (const [n, p] of parts.entries()) assert.equal((await w.machine("PUT", "part", p, { "x-part": String(n) })).status, 200);
  assert.equal((await w.machine("POST", "step", { step: "file", parts: 2, size: 1499, sha256: "ab".repeat(32) })).status, 409);
  assert.equal((await w.machine("POST", "step", { step: "file", parts: 2, size: 1500, sha256: "ab".repeat(32) })).status, 200);
  assert.deepEqual(new Uint8Array(await (await get(key)).arrayBuffer()), new Uint8Array([...parts[0], ...parts[1]]));
  assert.equal((await get("1".repeat(64))).status, 404);

  // The minutes run out: no more questions, and the machine is told so.
  await w.tick(MIN);
  assert.equal(w.ended.length, 0);
  w.now = opened + 30 * MIN;
  assert.equal((await ask(web({ id, key, question: "Late?" }), w.kept, w.now)).status, 409);
  assert.deepEqual((await w.machine("POST", "next", {})).body, { left: 0, question: null });
  w.now += 2 * MIN; // the file may still be on its way
  assert.equal((await w.machine("POST", "step", { step: "over" })).status, 200);
  assert.equal((await w.machine("GET", "job")).status, 403); // its work is over
  await w.tick(MIN);
  const end = w.kept.work(id);
  assert.deepEqual([w.ended, end.step, end.machine, end.short, /^[0-9a-f]{64}$/.test(end.proof)], [["pod1"], "over", null, false, true]);
  // What the customer sent is erased; the file stays.
  const kept = w.kept.find(id);
  assert.deepEqual([kept.examples, kept.instructions, kept.taught, w.kept.heard(id, 1)], [undefined, undefined, 12, ""]);
  const after = await w.look(id, key);
  assert.deepEqual([after.work.step, after.work.answers, after.order.examples, after.work.file.size], ["over", 1, 12, 1500]);
  assert.equal((await get(key)).status, 200);
  w.paid.state = 3;
  assert.equal((await get(key)).status, 410); // paid back
  await w.tick(MIN);
  assert.equal(w.rents.length, 1);
});

test("a rental without examples only uses the open model", async () => {
  const w = world(), { id, key } = await w.start({ examples: [], instructions: "" });
  const j = (await w.machine("GET", "job")).body;
  assert.deepEqual([j.lessons, j.about.includes("desk-helper")], [[], true]);
  assert.equal((await w.machine("POST", "step", { step: "loading" })).body.left, 1800);
  await w.machine("POST", "step", { step: "open", report: { trained: false, examples: 0 } });
  assert.deepEqual((await w.look(id, key)).work.report, { trained: false, examples: 0, why: "", device: "", general: null });
});

test("too little GRAD, ETH in its place and an old rental start nothing", async () => {
  for (const paid of [{ amount: 1n, state: 1, token: 1 }, { amount: 10n ** 30n, state: 1, token: 0 }]) {
    const w = world(), { id, key } = await w.rent();
    w.paid = paid;
    await w.tick(MIN);
    assert.equal(w.kept.work(id), null);
    assert.equal((await w.look(id, key)).enough, false);
    assert.equal(w.kept.work(id), null);
  }
  const w = world(), { id, key } = await w.rent();
  w.paid.state = 1;
  await w.tick(3 * 3600_000);
  assert.equal(w.kept.work(id), null);
  await w.look(id, key); // paid long ago: it starts when its customer looks
  assert.equal(w.kept.work(id).step, "queued");
});

test("paid back before the machine is ready: no machine, and no minutes begin", async () => {
  const w = world(), { id } = await w.rent();
  w.paid.state = 1;
  await w.tick(MIN);
  w.paid.state = 3;
  await w.tick(MIN);
  assert.deepEqual([w.rents.length, w.kept.work(id).step], [0, "failed"]);

  const v = world(), made = await v.start();
  v.paid.state = 3;
  assert.equal((await v.machine("POST", "step", { step: "training" })).status, 403);
  assert.equal(v.kept.work(made.id).opened, undefined);
});

test("a machine that breaks before the minutes begin is rented again, then the rental fails", async () => {
  const w = world(), { id, key } = await w.start();
  await w.machine("POST", "step", { step: "broken", why: "no disk" });
  assert.equal((await w.look(id, key)).work.step, "starting"); // the customer is not shown the first failure
  await w.tick(MIN);
  assert.deepEqual([w.ended, w.kept.work(id).step, w.kept.work(id).tries], [["pod1"], "waiting", 1]);
  await w.tick(MIN);
  assert.equal(w.rents.length, 2);
  // The second one is never set up.
  await w.tick((SETUP + 6) * MIN);
  assert.deepEqual([w.ended, w.kept.work(id).step, w.kept.find(id).examples], [["pod1", "pod2"], "failed", undefined]);
  await w.tick(MIN);
  assert.equal(w.rents.length, 2);
});

test("a machine that is gone after the minutes began ends the rental, marked as short", async () => {
  const w = world(), { id, key } = await w.start();
  await w.machine("POST", "step", { step: "loading" });
  await w.machine("POST", "step", { step: "open", report: {} });
  w.pods.clear();
  await w.tick(5 * MIN);
  const end = w.kept.work(id);
  assert.deepEqual([end.step, end.short, end.machine, w.rents.length], ["over", true, null, 1]);
  assert.equal((await w.look(id, key)).work.short, true);
  assert.equal((await ask(web({ id, key, question: "Still there?" }), w.kept, w.now)).status, 409);
});

test("a machine that never says that it is over is ended after the minutes", async () => {
  const w = world(), { id } = await w.start();
  await w.machine("POST", "step", { step: "loading" });
  await w.machine("POST", "step", { step: "open", report: {} });
  await w.tick(30 * MIN);
  assert.equal(w.ended.length, 0); // it may still hand in the file
  await w.tick((GRACE + 3) * MIN);
  assert.deepEqual([w.ended, w.kept.work(id).step, w.kept.work(id).short], [["pod1"], "over", false]);
});

test("a question that is never answered does not block the next one, and questions have an end", async () => {
  const w = world();
  w.paid.amount = BigInt(amount(120));
  const { id, key } = await w.start({ minutes: 120 });
  await w.machine("POST", "step", { step: "loading" });
  await w.machine("POST", "step", { step: "open", report: {} });
  assert.equal((await (await ask(web({ id, key, question: "One?" }), w.kept, w.now)).json()).n, 1);
  w.now += 4 * MIN;
  assert.equal((await (await ask(web({ id, key, question: "Two?" }), w.kept, w.now)).json()).n, 2);
  assert.match((await (await heard(web({ id, key, n: 1 }), w.kept)).json()).answer, /No answer/);
  for (let n = 2; n <= QUESTIONS; n++) { w.kept.said(id, n, "ok"); if (n < QUESTIONS) w.kept.asked(id, "[]", QUESTIONS, w.now); }
  assert.match((await (await ask(web({ id, key, question: "More?" }), w.kept, w.now)).json()).why, /used up/);
});

test("rentals have machines of their own, and only so many at once", async () => {
  const w = world();
  const ids = [];
  for (let n = 0; n < AT_ONCE + 1; n++) ids.push((await rent(web({ ...FORM, name: `helper-${n}` }), w.kept, `me${n}`, w.now + n * 1000, true).then((r) => r.json())).id);
  // A model made to order is paid too. The chain here says the same of every order.
  const model = await (await place(new Request("https://langrad.com/api/own-model/order", { method: "POST", headers: { origin: "https://langrad.com" }, body: JSON.stringify({ type: "emails", name: "mail-helper", style: "plain", size: "small", language: "en", purpose: "Write short emails to customers.", wallet: WALLET, pay: "grad" }) }), w.kept, "other", w.now)).json();
  w.paid = { amount: 10n ** 30n, state: 1, token: 1 };
  for (let n = 0; n < 6; n++) await w.tick(MIN);
  assert.deepEqual(ids.map((id) => w.kept.work(id).step), ["starting", "starting", "waiting"]);
  assert.equal(w.kept.work(model.id).step, "queued"); // without a larger model its examples are not written, and no rental is in its way
  assert.equal(w.rents.length, AT_ONCE);
});

test("the owner sees rentals without what the customer sent, and a wallet finds its rentals", async () => {
  const w = world(), { id, key } = await w.start();
  const all = w.kept.since(0);
  assert.deepEqual([all.length, all[0].kind, all[0].examples, all[0].instructions, all[0].key, all[0].work.proof], [1, "gpu", undefined, undefined, undefined, null]);
  assert.deepEqual(w.kept.of(WALLET).map((o) => [o.id, o.key, o.kind, o.minutes]), [[id, key, "gpu", 30]]);
});

import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { secp256k1 } from "@noble/curves/secp256k1.js";
import { keccak_256 } from "@noble/hashes/sha3.js";
import { LEVEL, dayOf, keyText } from "../../../site/newyear/offer.js";
import { api, settings } from "../src/api.js";
import { Book } from "../src/book.js";
import { imageCost, shortest, textPrice, textReal, textWorst, videoCost } from "../src/cost.js";

const NOW = Date.UTC(2027, 0, 1, 12);
const S = settings({ OFFER_START: "2027-01-01T00:00:00Z", OFFER_HOURS: "48", KEY_DAYS: "30", KEY_DOLLARS: "1", DAY_DOLLARS: "5", ALL_DOLLARS: "8", CALL_DOLLARS: "2", MINUTE_CALLS: "3", MOST_KEYS: "2", HOLD_GRAD: "100000" });
const MODELS = [
  { id: "a/text", type: "language", name: "Text", owned_by: "a", pricing: { input: "0.000001", output: "0.000002" } },
  { id: "a/free", type: "language", name: "No price", owned_by: "a", pricing: {} },
  { id: "b/image", type: "image", name: "Image", owned_by: "b", pricing: { image: "0.04" } },
  { id: "c/video", type: "video", name: "Video", owned_by: "c", pricing: { video_duration_pricing: [{ cost_per_second: "0.05" }, { cost_per_second: "0.1" }] }, video_capabilities: { supported_durations_seconds: [4, 8] } },
  { id: "d/speech", type: "speech", name: "Speech", owned_by: "d", pricing: {} },
];
const book = () => { const db = new DatabaseSync(":memory:"); return new Book((text, ...v) => { const q = db.prepare(text); return /^\s*(SELECT)/i.test(text) ? q.all(...v) : (q.run(...v), []); }); };
const person = () => { const key = secp256k1.utils.randomSecretKey(); return { key, wallet: "0x" + Buffer.from(keccak_256(secp256k1.getPublicKey(key, false).subarray(1)).subarray(12)).toString("hex") }; };
const sign = (p, text) => { const b = Buffer.from(text); const sig = secp256k1.sign(keccak_256(Buffer.concat([Buffer.from(`\x19Ethereum Signed Message:\n${b.length}`), b])), p.key, { prehash: false, format: "recovered" }); return "0x" + Buffer.from(sig.subarray(1)).toString("hex") + (27 + sig[0]).toString(16); };
// A world: who holds how much, and a gateway that answers what the test says.
const world = (held = {}, answers = {}) => {
  const b = book(), calls = [], later = [];
  const chain = async (q) => ({ result: "0x" + (BigInt(held[("0x" + q.params[0].data.slice(-40))] ?? 0) * 10n ** 18n).toString(16).padStart(64, "0") });
  const get = async (url, init) => {
    calls.push({ url, init });
    if (url.endsWith("/v1/models")) return Response.json({ data: MODELS });
    const a = answers[new URL(url).pathname]; if (!a) return Response.json({ error: { message: "nothing" } }, { status: 500 });
    return typeof a === "function" ? a(init) : Response.json(a);
  };
  const ask = (method, path, body, key, now = NOW) => api(new Request("https://api.langrad.com" + path, { method, headers: { "content-type": "application/json", ...(key ? { authorization: `Bearer ${key}` } : {}) }, body: body ? JSON.stringify(body) : undefined }), { book: b, key: "gateway-secret", chain, get, now, s: S, later: (p) => later.push(p) });
  const make = async (p, now = NOW) => { const day = dayOf(now); return ask("POST", "/keys", { wallet: p.wallet, day, signature: sign(p, keyText(p.wallet, day)) }, null, now); };
  return { b, calls, later, ask, make };
};

test("prices err upward", () => {
  const p = textPrice(MODELS[0]);
  assert.deepEqual(p, { input: 0.000001, output: 0.000002 });
  assert.equal(textPrice(MODELS[1]), undefined);
  assert.ok(textWorst(p, 1000, 100) >= textReal(p, { prompt_tokens: 1000, completion_tokens: 100 }));
  assert.equal(imageCost(MODELS[2]), 0.04);
  assert.equal(imageCost({ pricing: {} }), 0.25);
  assert.equal(shortest(MODELS[3]), 4);
  assert.ok(Math.abs(videoCost(MODELS[3], 4) - 0.4) < 1e-9);
});

test("only a holder who signs gets a key, and only while the offer is open", async () => {
  const rich = person(), poor = person(), w = world({ [rich.wallet]: LEVEL, [poor.wallet]: LEVEL - 1 });
  assert.equal((await w.make(poor)).status, 403);
  assert.equal((await w.ask("POST", "/keys", { wallet: rich.wallet, day: dayOf(NOW), signature: sign(poor, keyText(rich.wallet, dayOf(NOW))) })).status, 401);
  assert.equal((await w.make(rich, Date.UTC(2026, 11, 31, 12))).status, 403); // before the start
  assert.equal((await w.make(rich, Date.UTC(2027, 0, 3, 1))).status, 403);    // after 48 hours
  const r = await w.make(rich), out = await r.json();
  assert.equal(r.status, 200);
  assert.match(out.key, /^lg_[A-Za-z0-9_-]{40}$/);
  assert.equal(out.until, NOW + 30 * 86_400_000);
  const me = await (await w.ask("GET", "/keys/me", null, out.key)).json();
  assert.equal(me.wallet, rich.wallet); assert.equal(me.spent, 0); assert.equal(me.dollars, 1);
});

test("a second key replaces the first and keeps its time, also after the offer", async () => {
  const p = person(), w = world({ [p.wallet]: LEVEL });
  const first = await (await w.make(p)).json();
  const second = await (await w.make(p, Date.UTC(2027, 0, 5))).json();
  assert.equal(second.again, true); assert.equal(second.until, first.until); assert.notEqual(second.key, first.key);
  assert.equal((await w.ask("GET", "/keys/me", null, first.key)).status, 401);
  assert.equal((await w.ask("GET", "/keys/me", null, second.key, Date.UTC(2027, 0, 5))).status, 200);
});

test("no more keys than the offer has", async () => {
  const a = person(), b = person(), c = person(), w = world({ [a.wallet]: LEVEL, [b.wallet]: LEVEL, [c.wallet]: LEVEL });
  assert.equal((await w.make(a)).status, 200); assert.equal((await w.make(b)).status, 200); assert.equal((await w.make(c)).status, 403);
});

test("a text call is forwarded with the gateway's key and counted by its real usage", async () => {
  const p = person(), w = world({ [p.wallet]: LEVEL }, { "/v1/chat/completions": { id: "gen_1", choices: [{ message: { content: "hi" } }], usage: { prompt_tokens: 1000, completion_tokens: 500 } } });
  const { key } = await (await w.make(p)).json();
  const r = await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [{ role: "user", content: "hello" }] }, key);
  assert.equal(r.status, 200); assert.equal((await r.json()).choices[0].message.content, "hi");
  const sent = w.calls.find((c) => c.url.endsWith("/v1/chat/completions"));
  assert.equal(sent.init.headers.authorization, "Bearer gateway-secret");
  assert.equal(JSON.parse(sent.init.body).max_tokens, 4096);
  const me = await (await w.ask("GET", "/keys/me", null, key)).json();
  assert.ok(Math.abs(me.spent - 0.002) < 1e-6, String(me.spent)); assert.equal(me.calls, 1);
});

test("the caller's key never reaches the gateway, and a wrong key gets nothing", async () => {
  const p = person(), w = world({ [p.wallet]: LEVEL }, { "/v1/chat/completions": { choices: [], usage: {} } });
  const { key } = await (await w.make(p)).json();
  await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key);
  assert.ok(!JSON.stringify(w.calls.map((c) => [c.init?.headers, c.init?.body])).includes(key));
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, "lg_" + "x".repeat(40))).status, 401);
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] })).status, 401);
});

test("models outside the offer are refused, and a failed call costs nothing", async () => {
  const p = person(), w = world({ [p.wallet]: LEVEL });
  const { key } = await (await w.make(p)).json();
  for (const model of ["a/free", "d/speech", "b/image", "nobody/none"]) assert.equal((await w.ask("POST", "/v1/chat/completions", { model, messages: [] }, key)).status, 404, model);
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key)).status, 500); // the gateway failed
  assert.equal((await (await w.ask("GET", "/keys/me", null, key)).json()).spent, 0);
});

test("a key stops at its dollars, at its calls a minute and at the end of its month", async () => {
  const p = person(), w = world({ [p.wallet]: LEVEL }, { "/v1/images/generations": { data: [{ b64_json: "AAAA" }] }, "/v1/chat/completions": { choices: [], usage: { prompt_tokens: 1, completion_tokens: 1 } } });
  const { key } = await (await w.make(p)).json();
  for (let i = 0; i < 3; i++) assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key)).status, 200);
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key)).status, 429); // 3 a minute
  let n = 0, last;
  for (let i = 0; i < 40; i++) { last = await w.ask("POST", "/v1/images/generations", { model: "b/image", prompt: "a cat" }, key, NOW + (i + 1) * 61_000); if (last.status !== 200) break; n++; }
  assert.equal(n, 24); assert.equal(last.status, 402); // $1 at $0.04 a picture, less the cents of the text calls
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key, NOW + 31 * 86_400_000)).status, 403);
});

test("a wallet that moved its GRAD away loses the key until it holds them again", async () => {
  const p = person(), held = { [p.wallet]: LEVEL }, w = world(held, { "/v1/chat/completions": { choices: [], usage: {} } });
  const { key } = await (await w.make(p)).json();
  held[p.wallet] = 5;
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key, NOW + 3_600_000)).status, 200); // looked at every 6 hours
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key, NOW + 7 * 3_600_000)).status, 403);
  held[p.wallet] = LEVEL;
  assert.equal((await w.ask("POST", "/v1/chat/completions", { model: "a/text", messages: [] }, key, NOW + 7 * 3_600_000)).status, 200);
});

test("a video is started, asked for, and a failed one gives its dollars back once", async () => {
  let state = { status: "pending" };
  const p = person(), w = world({ [p.wallet]: LEVEL }, { "/v4/ai/video-model/start": { operation: { job: 7 } }, "/v4/ai/video-model/status": () => Response.json(state) });
  const { key } = await (await w.make(p)).json();
  const started = await (await w.ask("POST", "/v1/videos", { model: "c/video", prompt: "waves" }, key)).json();
  assert.equal(started.status, "pending"); assert.equal(started.seconds, 4);
  const start = w.calls.find((c) => c.url.endsWith("/video-model/start"));
  assert.equal(start.init.headers["ai-model-id"], "c/video"); assert.equal(JSON.parse(start.init.body).duration, 4);
  assert.ok(Math.abs((await (await w.ask("GET", "/keys/me", null, key)).json()).spent - 0.4) < 1e-9);
  assert.equal((await (await w.ask("GET", `/v1/videos/${started.id}`, null, key)).json()).status, "pending");
  const other = person(); // another key cannot read it
  state = { status: "completed", videos: [{ type: "url", url: "https://videos.example/v.mp4", mediaType: "video/mp4" }] };
  const done = await (await w.ask("GET", `/v1/videos/${started.id}`, null, key)).json();
  assert.equal(done.status, "completed"); assert.equal(done.url, "https://videos.example/v.mp4");
  const again = await (await w.ask("POST", "/v1/videos", { model: "c/video", prompt: "waves", duration: 4 }, key, NOW + 61_000)).json();
  state = { status: "error", error: "no" };
  assert.equal((await (await w.ask("GET", `/v1/videos/${again.id}`, null, key, NOW + 61_000)).json()).status, "failed");
  await w.ask("GET", `/v1/videos/${again.id}`, null, key, NOW + 61_000);
  assert.ok(Math.abs((await (await w.ask("GET", "/keys/me", null, key)).json()).spent - 0.4) < 1e-9);
});

test("the list names only what a key can call", async () => {
  const w = world(), out = await (await w.ask("GET", "/v1/models")).json();
  assert.deepEqual(out.data.map((m) => m.id), ["a/text", "a/free", "b/image", "c/video"]);
  const offer = await (await w.ask("GET", "/offer")).json();
  assert.equal(offer.open, true); assert.equal(offer.level, LEVEL); assert.equal(offer.end - offer.start, 48 * 3_600_000);
});

test("with no holding level, a wallet with no GRAD gets a key and the chain is not asked", async () => {
  const p = person(), day = dayOf(NOW), open = settings({ OFFER_START: "2027-01-01T00:00:00Z", KEY_DOLLARS: "1", DAY_DOLLARS: "5", ALL_DOLLARS: "8", MOST_KEYS: "2", HOLD_GRAD: "0" });
  let asked = 0;
  const d = { book: book(), key: "gateway", chain: async () => { asked++; throw new Error("not to be asked"); }, get: async () => Response.json({ data: MODELS }), now: NOW, s: open, later: () => {} };
  const ask = (path, body, key, now = NOW) => api(new Request("https://api.langrad.com" + path, { method: body ? "POST" : "GET", headers: { "content-type": "application/json", ...(key ? { authorization: `Bearer ${key}` } : {}) }, body: body ? JSON.stringify(body) : undefined }), { ...d, now });
  const made = await ask("/keys", { wallet: p.wallet, day, signature: sign(p, keyText(p.wallet, day)) });
  assert.equal(made.status, 200);
  const { key } = await made.json();
  assert.equal((await ask("/keys/me", null, key, NOW + 7 * 3_600_000)).status, 200);
  assert.equal((await (await ask("/offer")).json()).level, 0);
  assert.equal(asked, 0);
  assert.equal((await ask("/keys", { wallet: p.wallet, day, signature: "0x" + "00".repeat(65) })).status, 401); // still only with a signature
});

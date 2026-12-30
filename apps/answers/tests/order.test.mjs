import assert from "node:assert/strict";
import test from "node:test";
import { DatabaseSync } from "node:sqlite";
import { GROUPS, LANGUAGES, NAME, OPEN, ORDERS, PRICES_FINAL, QUOTE, SIZES, STYLES, TOKEN, amount, check, eth, type } from "../../../site/own-model/order.js";
import { A_DAY, Kept, place, state } from "../src/order.js";
import { answer } from "../src/answer.js";

const good = { type: "trading-terms", name: "Desk-Helper", style: "plain", size: "medium", language: "en", purpose: "Explain order types to new traders in short answers." };
const send = (body, more = {}) =>
  new Request("https://langrad.com/api/own-model/check", {
    method: "POST",
    headers: { origin: "https://langrad.com", ...more },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });

test("there are more than 100 types, each with its own id, a name and a use", () => {
  const all = GROUPS.flatMap((g) => g.types);
  assert.ok(all.length > 100, String(all.length));
  assert.equal(new Set(all.map(([id]) => id)).size, all.length);
  assert.equal(new Set(all.map(([, name]) => name)).size, all.length);
  assert.equal(new Set(GROUPS.map((g) => g.id)).size, GROUPS.length);
  for (const [id, name, about] of all) {
    assert.match(id, /^[a-z][a-z0-9-]+$/);
    assert.ok(name.length > 3 && about.length > 20 && about.endsWith("."), id);
    assert.equal(type(id).name, name);
  }
});

test("types that people could take as advice carry a warning", () => {
  for (const id of ["trading", "money", "health", "law"]) assert.ok(GROUPS.find((g) => g.id === id).warning, id);
  assert.match(type("strategy-code").warning, /does not tell you what to buy or sell/);
  assert.equal(type("emails").warning, "");
  assert.equal(type("nothing"), undefined);
  // No type promises gains or signals.
  for (const [, name, about] of GROUPS.flatMap((g) => g.types)) assert.doesNotMatch(`${name} ${about}`, /\b(signals?|profit|predict\w*|guarantee\w*|win\w*)\b/i);
});

test("a valid order is cleaned and priced by its size", () => {
  const { order, price, wrong } = check({ ...good, purpose: "  Explain order   types to new traders\nin short answers. " });
  assert.equal(wrong, undefined);
  assert.deepEqual(order, { ...good, name: "desk-helper" });
  assert.deepEqual(price, { eth: "0.001", grad: 130000, final: PRICES_FINAL });
  assert.deepEqual(SIZES.map((s) => check({ ...good, size: s.id }).price.eth), ["0.0005", "0.001"]);
  assert.equal(eth(1_000_000), "1");
  for (const [style] of STYLES) for (const [language] of LANGUAGES) assert.ok(check({ ...good, style, language }).order);
});

test("what is not valid is refused, with the field it is about", () => {
  const field = (change) => check({ ...good, ...change }).wrong;
  assert.equal(check(undefined).wrong, "type");
  assert.equal(check("x").wrong, "type");
  assert.equal(field({ type: "get-rich" }), "type");
  for (const name of ["", "ab", "-desk", "desk-", "my desk", "desk--one", "dësk", "a".repeat(31), "langrad-pro", 7]) assert.equal(field({ name }), "name", String(name));
  for (const name of ["abc", "desk-1", "a".repeat(30), "9lives"]) assert.ok(NAME.test(name) && !field({ name }), name);
  assert.equal(field({ style: "rude" }), "style");
  assert.equal(field({ size: "huge" }), "size");
  assert.equal(field({ size: "large" }), "size");
  assert.equal(field({ language: "xx" }), "language");
  assert.equal(field({ purpose: "too short" }), "purpose");
  assert.equal(field({ purpose: "a".repeat(401) }), "purpose");
  assert.equal(field({ purpose: "ट्रेडिंग के बारे में समझाओ, छोटे जवाब में" }), "purpose");
  // A price sent by the page counts for nothing.
  assert.equal(check({ ...good, price: { eth: "0" }, size: "small" }).price.eth, "0.0005");
});

test("the server checks an order, names the price and says that orders are open", async () => {
  const r = await answer(send(good));
  assert.equal(r.status, 200);
  assert.equal(r.headers.get("cache-control"), "no-store");
  assert.deepEqual(await r.json(), { order: { ...good, name: "desk-helper" }, price: { eth: "0.001", grad: 130000, final: PRICES_FINAL }, open: OPEN });
  assert.equal(OPEN, true);

  const bad = await answer(send({ ...good, name: "x" }));
  assert.equal(bad.status, 400);
  assert.equal((await bad.json()).wrong, "name");
  assert.equal((await answer(send("{not json"))).status, 400);
  assert.equal((await answer(send("x".repeat(4001)))).status, 413);
  assert.equal((await answer(send(good, { origin: "https://example.com" }))).status, 403);
  assert.equal((await answer(new Request("https://langrad.com/api/own-model/check"))).status, 405);
});

const WALLET = "0x00000000000000000000000000000000000000Aa";
let db;
const fresh = () => { db = new DatabaseSync(":memory:"); return new Kept((text, ...values) => db.prepare(text).all(...values)); };
const start = (body, more) =>
  new Request("https://langrad.com/api/own-model/order", { method: "POST", headers: { origin: "https://langrad.com", ...more }, body: JSON.stringify(body) });
const NOW = Date.UTC(2026, 11, 30, 12);

test("the amount to pay follows from the size, and GRAD is closed while it has no price", () => {
  assert.equal(amount("small", "eth"), "500000000000000");
  assert.equal(amount("medium", "eth"), "1000000000000000");
  for (const s of SIZES) assert.equal(amount(s.id, "grad"), s.grad ? (BigInt(s.grad) * 10n ** 18n).toString() : "");
  assert.equal(amount("huge", "eth"), "");
  assert.equal(amount("small", "card"), "");
});

test("an order is kept with the price the server named, and only for a wallet", async () => {
  const kept = fresh();
  const r = await place(start({ ...good, wallet: WALLET, pay: "eth", amount: "1" }), kept, "visitor", NOW);
  assert.equal(r.status, 200);
  const said = await r.json();
  assert.match(said.id, /^0x[0-9a-f]{64}$/);
  assert.match(said.key, /^[0-9a-f]{64}$/);
  assert.deepEqual({ ...said, id: "", key: "" }, { id: "", key: "", pay: "eth", amount: "1000000000000000", expiry: NOW / 1000 + QUOTE, chain: 4663, orders: ORDERS, token: "", wait: 604800 });
  const made = kept.find(said.id);
  assert.equal(made.wallet, WALLET.toLowerCase());
  assert.equal(made.name, "desk-helper");
  assert.equal(made.amount, "1000000000000000");

  assert.equal((await place(start({ ...good, pay: "eth" }), kept, "visitor", NOW)).status, 400);
  assert.equal((await place(start({ ...good, wallet: "0x12", pay: "eth" }), kept, "visitor", NOW)).status, 400);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "card" }), kept, "visitor", NOW)).status, 400);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth", name: "x" }), kept, "visitor", NOW)).status, 400);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth" }, { origin: "https://example.com" }), kept, "visitor", NOW)).status, 403);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth" }), undefined, "visitor", NOW)).status, 503);
  if (SIZES.every((s) => s.grad)) {
    const g = await (await place(start({ ...good, wallet: WALLET, pay: "grad" }), kept, "visitor", NOW)).json();
    assert.deepEqual([g.pay, g.amount, g.token], ["grad", (130000n * 10n ** 18n).toString(), TOKEN]);
  }
  if (!SIZES.some((s) => s.grad)) {
    const no = await place(start({ ...good, wallet: WALLET, pay: "grad" }), kept, "visitor", NOW);
    assert.equal(no.status, 400);
    assert.match((await no.json()).why, /GRAD is not set/);
  }
});

test("one visitor cannot fill the list", async () => {
  const kept = fresh();
  for (let n = 0; n < A_DAY; n++) assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth" }), kept, "one", NOW)).status, 200);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth" }), kept, "one", NOW)).status, 429);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth" }), kept, "two", NOW)).status, 200);
  assert.equal((await place(start({ ...good, wallet: WALLET, pay: "eth" }), kept, "one", NOW + 86_400_000)).status, 200);
});

test("the state of an order comes from the chain, and only its own wallet reads it", async () => {
  const kept = fresh();
  const { id, key } = await (await place(start({ ...good, wallet: WALLET, pay: "eth" }), kept, "visitor", NOW)).json();
  const word = (n) => BigInt(n).toString(16).padStart(64, "0");
  let asked;
  const chain = (paid, state, inToken = 0) => async (body) => { asked = body; return { result: "0x" + word(paid) + word(1798632000) + word(inToken) + word(state) }; };
  const look = (wallet, ask, which = id, origin = "https://langrad.com") =>
    state(new Request("https://langrad.com/api/own-model/state", { method: "POST", headers: { origin }, body: JSON.stringify({ id: which, wallet, key }) }), kept, ask);

  let said = await (await look(WALLET, chain(0, 0))).json();
  assert.deepEqual([said.state, said.enough, said.order.name, said.order.wallet], ["none", false, "desk-helper", undefined]);
  assert.equal(asked.params[0].to, ORDERS);
  assert.equal(asked.params[0].data, "0xbb5f4629" + WALLET.slice(2).toLowerCase().padStart(64, "0") + id.slice(2));

  said = await (await look(WALLET, chain("1000000000000000", 1))).json();
  assert.deepEqual([said.state, said.enough], ["paid", true]);
  // Paid by hand with less, or with the token where ETH was asked
  assert.equal((await (await look(WALLET, chain("999999999999999", 1))).json()).enough, false);
  assert.equal((await (await look(WALLET, chain("1000000000000000", 1, 1))).json()).enough, false);
  assert.equal((await (await look(WALLET, chain("1000000000000000", 2))).json()).state, "delivered");
  assert.equal((await (await look(WALLET, chain("1000000000000000", 3))).json()).state, "refunded");

  assert.equal((await look("0x00000000000000000000000000000000000000bb", chain(0, 0))).status, 404);
  assert.equal((await look(WALLET, chain(0, 0), "0x" + "1".repeat(64))).status, 404);
  assert.equal((await look(WALLET, chain(0, 0), "12")).status, 400);
  assert.equal((await look(WALLET, async () => ({ error: "down" }))).status, 502);
  assert.equal((await look(WALLET, chain(0, 0), id, "https://example.com")).status, 403);
});

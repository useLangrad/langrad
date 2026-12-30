import assert from "node:assert/strict";
import test from "node:test";
import { GROUPS, LANGUAGES, NAME, OPEN, PRICES_FINAL, SIZES, STYLES, check, eth, type } from "../../../site/own-model/order.js";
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
  assert.deepEqual(price, { eth: "0.001", final: PRICES_FINAL });
  assert.deepEqual(SIZES.map((s) => check({ ...good, size: s.id }).price.eth), ["0.0005", "0.001", "0.0025"]);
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
  assert.equal(field({ language: "xx" }), "language");
  assert.equal(field({ purpose: "too short" }), "purpose");
  assert.equal(field({ purpose: "a".repeat(401) }), "purpose");
  assert.equal(field({ purpose: "ट्रेडिंग के बारे में समझाओ, छोटे जवाब में" }), "purpose");
  // A price sent by the page counts for nothing.
  assert.equal(check({ ...good, price: { eth: "0" }, size: "large" }).price.eth, "0.0025");
});

test("the server checks an order, names the price and says that orders are not open", async () => {
  const r = await answer(send(good));
  assert.equal(r.status, 200);
  assert.equal(r.headers.get("cache-control"), "no-store");
  assert.deepEqual(await r.json(), { order: { ...good, name: "desk-helper" }, price: { eth: "0.001", final: PRICES_FINAL }, open: OPEN });
  assert.equal(OPEN, false);

  const bad = await answer(send({ ...good, name: "x" }));
  assert.equal(bad.status, 400);
  assert.equal((await bad.json()).wrong, "name");
  assert.equal((await answer(send("{not json"))).status, 400);
  assert.equal((await answer(send("x".repeat(4001)))).status, 413);
  assert.equal((await answer(send(good, { origin: "https://example.com" }))).status, 403);
  assert.equal((await answer(new Request("https://langrad.com/api/own-model/check"))).status, 405);
});

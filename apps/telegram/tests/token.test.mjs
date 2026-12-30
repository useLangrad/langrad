// The same pretended tokens as in crates/tokens/src/tests.rs, with the same
// expected numbers: the check here must add up as the Rust check does.
import assert from "node:assert/strict";
import test from "node:test";
import { service } from "../src/node.js";
import { RULES, Refused, Told, check, fixed, look, named, patient, symbol } from "../src/token.js";
import { COIN, FACTORY, LATER, LOCKER, MAKER, SALES, SOLD_BY, launched, log, moved, padded, pretend, token, who, words, ZERO } from "./pretend.mjs";

const near = (a, b) => assert.ok(Math.abs(a - b) < 1e-9, `${a} is not ${b}`);
const broken = (r) => check(r).filter((c) => c.broken).map((c) => c.what);
const seen = async (t, block) => (await look(patient(pretend(t)), COIN, block)).report;

test("adds up a token", async () => {
  const r = await seen(token());
  assert.deepEqual([r.symbol, r.supply, r.transfers, r.holders, r.block], ["COIN", "100", 9, 6, 0x1000000]);
  near(r.pool, 72);
  assert.deepEqual([r.creator.address, r.creator.other_launches], [MAKER, 1]);
  near(r.creator.holds, 6); near(r.creator.sent, 3);
  // One wallet passed tokens on to two others.
  assert.deepEqual(r.groups.map((g) => g[0]), [[who(1), who(2), who(3)]]);
  near(r.groups[0][1], 10);
  // Only the wallet that bought in the first blocks counts, not the creator.
  near(r.early, 6);
  assert.equal(r.top[0].kind, "pool");
  assert.equal(r.top.filter((h) => h.kind === "contract").length, 1);
  assert.equal(r.pool_locked, true);
  for (const what of ["largest holder", "holders", "held by its creator"]) assert.ok(broken(r).includes(what), what);
  assert.deepEqual(check(r).map((c) => [c.what, c.found, c.limit, c.broken]), [
    ["largest holder", "7.0%", "5% at most", true], ["ten largest holders", "28.0%", "25% at most", true], ["largest group of linked wallets", "10.0%", "10% at most", false],
    ["still held by the first buyers", "6.0%", "15% at most", false], ["holders", "6", "100 at least", true], ["contract has an owner", "no", "no", false],
    ["code can be changed", "no known way", "no known way", false], ["tokens made after the start", "none so far", "none so far", false],
    ["held by its creator", "6.0%", "5% at most", true], ["other tokens of the creator, 13 days", "1", "3 at most", false], ["pool can be emptied", "no, locked", "no, locked", false],
  ]);
});

test("a token that is still sold by the launchpad", async () => {
  const curve = who(12), t = token();
  t.logs = [moved(100, ZERO, curve, 10_000), log(SALES, 100, [SOLD_BY, padded(COIN), padded(curve), padded(MAKER)], "0x"), moved(100, curve, MAKER, 400), moved(110, curve, who(1), 1_000), moved(120, MAKER, curve, 100), launched(LATER, 0xf00000)];
  const r = await seen(t);
  assert.deepEqual([r.top[0].kind, r.holders, r.groups, r.pool_locked], ["sale", 2, [], null]);
  near(r.pool, 87);
  assert.deepEqual([r.creator.address, r.creator.other_launches], [MAKER, 1]);
  near(r.creator.holds, 3); near(r.creator.sent, 1);
});

test("an older block gives the older picture", async () => {
  const r = await seen(token(), 4000);
  assert.deepEqual([r.holders, r.groups.length, r.creator.sent], [2, 0, 0]);
  assert.ok(r.unknown.some((u) => u.includes("as of now")));
  await assert.rejects(seen(token(), Number.MAX_SAFE_INTEGER), Told);
});

test("what breaks a limit is named", async () => {
  const t = token();
  Object.assign(t, { owner: MAKER, papers: MAKER });
  t.logs.push(moved(9000, ZERO, MAKER, 50_000));
  const b = broken(await seen(t));
  for (const what of ["contract has an owner", "pool can be emptied", "tokens made after the start", "held by its creator", "largest holder"]) assert.ok(b.includes(what), what);
});

test("strange contracts", async () => {
  const t = token();
  t.logs.push(moved(9000, who(7), who(8), 5)); // sends more than it has
  assert.match((await seen(t)).unknown[0], /do not add up/);
  t.logs = t.logs.filter((l) => l.address !== FACTORY);
  const r = await seen(t);
  assert.deepEqual([r.creator, r.pool_locked], [null, null]);
  assert.ok(!check(r).some((c) => c.what.includes("pool")));
  assert.equal(r.unknown.length, 3);
  t.logs = [];
  await assert.rejects(seen(t), /moved no tokens/);
  t.logs = [log(COIN, 5, [moved(1, ZERO, MAKER, 1).topics[0], padded(ZERO), padded(MAKER), padded(MAKER)], "0x")];
  await assert.rejects(seen(t), /unique items/);
  await assert.rejects(look(patient(pretend(token())), who(200)), /no contract at this address/);
});

test("numbers are rounded as the Rust check rounds them", () => {
  assert.deepEqual([0.25, 6.25, 0.75, 0.35, 9, 99.95, 0, -0].map(fixed), ["0.2", "6.2", "0.8", "0.3", "9.0", "100.0", "0.0", "-0.0"]);
  // Found by the comparison with real tokens: with no holder outside the pool, Rust's sum of nothing is minus zero.
  const empty = { top: [{ kind: "pool", share: 100 }], groups: [], early: 0, holders: 0, owner: null, code_can_change: false, made_later: false, creator: null, pool_locked: null };
  assert.deepEqual(check(empty).slice(0, 2).map((c) => c.found), ["0.0%", "-0.0%"]);
  assert.deepEqual(RULES, { largest: 5, ten: 25, creator: 5, group: 10, early: 15, holders: 100, launches: 3 });
});

test("tickers keep plain letters only, and names come out as their bytes say", () => {
  const short = (s) => "0x" + Buffer.from(s).toString("hex").padEnd(64, "0");
  assert.deepEqual([symbol(words("WETH")), symbol(short("MKR")), symbol(words("<b>US DC\u202e")), symbol("0x")], ["WETH", "MKR", "bUSDC", null]);
  assert.equal(symbol(words("ABCDEFGHIJKLMNOPQRSTUVWXYZ")).length, 12);
  assert.deepEqual([named(words("Night Cat")), named(short("Old")), named("0x"), named("0x" + "f".repeat(128))], ["Night Cat", "Old", "", ""]);
});

test("a busy chain service is asked again, and a refusal is not", async () => {
  let crowded = 2;
  const sent = [];
  const web = async (url, o) => {
    const calls = JSON.parse(o.body);
    sent.push(calls.length);
    if (crowded-- > 0) return new Response("{}", { status: 429 });
    return Response.json(calls.map(({ id, method }) => (method === "eth_call" ? { id, error: { code: 3, message: "execution\nreverted" } } : { id, result: "0x60" })).reverse());
  };
  const pauses = [], node = patient(service(web), { sleep: async (ms) => pauses.push(ms) });
  assert.equal(await node.ask("eth_getCode", [COIN, "latest"]), "0x60");
  assert.deepEqual(pauses, [1000, 2000]);
  await assert.rejects(node.ask("eth_call", [{}, "latest"]), (e) => e instanceof Refused && e.message === "executionreverted");
  // Many questions travel together, twelve at most.
  assert.equal((await node.all(Array.from({ length: 20 }, () => ["eth_getCode", [LOCKER, "latest"]]))).length, 20);
  assert.deepEqual(sent.slice(-2), [12, 8]);
  // It gives up when the time for one check is over.
  let clock = 0;
  const late = patient({ ask: async () => { throw new Error("no answer"); } }, { sleep: async (ms) => { clock += ms; }, now: () => clock, until: 5000 });
  await assert.rejects(late.ask("eth_getCode", []), /no answer/);
  assert.equal(clock, 3000);
});

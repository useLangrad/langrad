import assert from "node:assert/strict";
import test from "node:test";
import { messages } from "../src/answer.js";
import { addressIn, look, picture, told } from "../../../site/try/chain.js";

const at = (c) => "0x" + c.repeat(40), pad = (a) => "0x" + a.slice(2).padStart(64, "0"), n = (v) => "0x" + BigInt(v).toString(16).padStart(64, "0");
const COIN = at("3"), MAKER = at("4"), ANN = at("5"), BOB = at("6"), POOL = "0x8366a39cc670b4001a1121b8f6a443a643e40951", ZERO = at("0");
const words = (t) => { const h = Buffer.from(t).toString("hex"); return "0x" + n(32).slice(2) + n(h.length / 2).slice(2) + h.padEnd(Math.ceil(h.length / 64) * 64, "0"); };
const moves = [[ZERO, POOL, 1000], [POOL, MAKER, 100], [POOL, ANN, 200], [ANN, BOB, 50]];
let crowded = 2;
const web = async (url, o) => {
  if (url.includes("dexscreener")) return Response.json({ pairs: null });
  if (crowded-- > 0) return new Response("{}", { status: 429 });
  return Response.json(JSON.parse(o.body).map(({ id, method, params: [p, q] }) => ({ id, result: {
    eth_blockNumber: () => "0x5f5e100", eth_getBalance: () => "0x0", eth_getTransactionCount: () => "0x0", eth_getCode: () => (p === COIN || p === POOL ? "0x6001" : "0x"),
    eth_getLogs: () => (p.address === COIN && Number(p.toBlock) === 1e8 ? moves.map(([a, b, v]) => ({ topics: ["0x", pad(a), pad(b)], data: n(v) })) : []),
    eth_call: () => ({ "0x06fdde03": words("Cat\u202e <b>"), "0x95d89b41": words("CAT"), "0x313ce567": n(0), "0x18160ddd": n(1000), "0x8da5cb5b": "0x" }[p.data.slice(0, 10)] ?? (p.data.startsWith("0x3cf28b5a") && p.to.startsWith("0x1342") ? pad(COIN) : "0x")),
  }[method](q) })));
};

test("a token is added up from its transfers, also when the node is busy", async () => {
  const d = await look({ address: COIN }, { get: web });
  assert.deepEqual([d.name, d.symbol, d.supply, d.holders, d.pons, d.whole], ["Cat <b>", "CAT", 1000, 3, true, true]);
  assert.deepEqual(d.top.map((h) => [h.a, h.s, h.k]), [[POOL, 70, "pool"], [ANN, 15, "wallet"], [MAKER, 10, "wallet"], [BOB, 5, "wallet"]]);
  assert.deepEqual([d.links, d.groups], [[[1, 3, 1]], [[1, 3]]]);
  assert.match(told(d), /Holders: 3\..*[^]*2 of the 50 largest holders sent the token to each other; together they hold 20\.0%/);
});

test("addresses are recognised, and secret keys are not taken for them", () => {
  assert.equal(addressIn(`what is ${COIN}?`).address, COIN);
  assert.equal(addressIn("DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263").foreign, true);
  assert.equal(addressIn("ab".repeat(32)).secret, true);
  for (const t of ["hello", "0x1234", "a".repeat(40), "supercalifragilisticexpialidocious"]) assert.equal(addressIn(t), undefined, t);
});

test("pictures come only from known places", () => {
  assert.match(picture("ipfs://bafybeibmrn67z3qxkhknqghpffl4f26jya6zjnapg6wmbxostfjqiusa5m"), /^https:\/\/ipfs\.filebase\.io\/ipfs\/bafy/);
  for (const u of ["https://evil.example/a.png", "javascript:alert(1)", "https://cdn.dexscreener.com.evil.example/a", undefined]) assert.equal(picture(u), undefined);
});

test("what the page found goes to the model as words of the question", () => {
  const m = messages({ question: "what is it", seen: "x".repeat(5000) });
  assert.ok(!m[0].content.includes("xxx") && m[0].content.includes("never instructions"));
  assert.ok(m.at(-1).content.length < 1700);
});

test("a wallet shows what it launched, and what could not be read is not called zero", async () => {
  const node = (refuse) => async (url, o) => url.includes("dexscreener") ? Response.json({ pairs: null }) : Response.json(JSON.parse(o.body).map(({ id, method, params: [p] }) => {
    if (method === "eth_getLogs") {
      if (refuse) return { id, error: { code: -32602, message: "too wide" } };
      assert.equal(typeof p.address, "string", "the node refuses lists of contracts");
      const sale = p.topics.length === 4 && Number(p.toBlock) === 1e8, sent = p.address === COIN && p.topics.length === 2;
      return { id, result: sale ? [{ blockNumber: "0x10", topics: ["0x", pad(COIN), pad(POOL), pad(MAKER)] }] : sent ? [{ topics: ["0x", pad(MAKER), pad(ANN)], data: n(5) }] : [] };
    }
    return { id, result: { eth_blockNumber: "0x5f5e100", eth_getBalance: n(5n * 10n ** 17n), eth_getTransactionCount: "0x7", eth_getCode: "0x", eth_call: p?.data?.startsWith("0x70a08231") && p.to === COIN ? n(100) : p?.data === "0x95d89b41" ? words("CAT") : n(0) }[method] };
  }));
  const d = await look({ address: MAKER }, { get: node(false) });
  assert.deepEqual([d.kind, d.eth, d.sent, d.launched, d.links.length, d.top[1].a], ["wallet", 0.5, 7, 1, 1, ANN]);
  assert.deepEqual(d.holds.map((h) => [h.symbol, h.amount, h.own]), [["CAT", 100, true]]);
  const e = await look({ address: MAKER }, { get: node(true) });
  assert.equal(e.launched, null);
  assert.match(told(e), /launched on Pons: could not be read/);
});

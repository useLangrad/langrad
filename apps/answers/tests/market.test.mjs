import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { answer } from "../src/answer.js";
import { Counter } from "../src/limits.js";
import { source } from "../src/market.js";
import { coinsIn, concerns, facts } from "../../../site/try/market.js";

const row = (id, symbol, name, rank, usd, day = "1") => ({ id, symbol, name, rank, price_usd: usd, percent_change_1h: "-0.2", percent_change_24h: day, percent_change_7d: "5", market_cap_usd: "9000000000", volume24: 20000000 });
const rows = [row("90", "BTC", "Bitcoin", 1, "50000"), row("80", "ETH", "Ethereum", 2, "1500.5"), row("48543", "SOL", "Solana", 3, "60"), row("7", "NEAR", "NEAR Protocol", 4, "2"), row("8", "GAS", "Gas", 5, "3"), row("9", "PEPE", "Pepe", 6, "0.0000043210", "-9"),
  ...Array.from({ length: 60 }, (_, i) => row(`x${i}`, `XX${i}`, `Filler${i}`, 10 + i, "1"))];
const web = (broken = () => false) => async (url) => {
  web.asked = (web.asked ?? 0) + 1;
  if (broken(url)) return new Response("busy", { status: 429 });
  const path = url.split("/api/")[1];
  if (path.startsWith("global")) return Response.json([{ total_mcap: 1.7e12, mcap_change: "-1.3", btc_d: "55", eth_d: "11" }]);
  if (path.startsWith("tickers/?start=0")) return Response.json({ data: rows });
  if (path.startsWith("tickers")) return Response.json({ data: [] });
  if (path.includes("fear")) return Response.json({ data: { value: 12, classification: "Extreme Fear" } });
  if (path.includes("currencies")) return Response.json({ data: [{ code: "INR", rate_per_usd: "90" }] });
  if (path.includes("technicals")) return Response.json({ indicators: { rsi_14: 25, sma_50: 1600, sma_200: 1400 } });
  if (path.includes("performance")) return Response.json({ returns: { "30d": -6, "1y": -40 }, ath_drawdown_pct: -68 });
  return Response.json({ data: Array.from({ length: 30 }, (_, i) => ({ low: `${1300 + i}`, high: `${1700 + i}` })) });
};
const now = await source(web()).now();
const found = (q, last = "") => coinsIn(q, last, now.coins).map((c) => c.symbol).join();

test("coins are found in many ways of asking, and not in other questions", () => {
  assert.equal(found("ETH price"), "ETH");
  assert.equal(found("ethereum ka bhav kya hai"), "ETH");
  assert.equal(found("bitcoin or $sol?"), "BTC,SOL");
  assert.equal(found("比特币价格"), "BTC");
  assert.equal(found("should I buy it?", "SOL price"), "SOL");
  for (const q of ["what is near me", "write a poem", "Reverse a string in Rust", "a method in Python"]) {
    assert.equal(concerns(q), false, q);
    assert.equal(found(q), "", q);
  }
  assert.equal(found("what is the price of gas"), "");
});

test("the numbers are worked out for the model", () => {
  const text = facts(now, "2 ETH in rupees");
  assert.match(text, /\$1,501 = 135,045 INR|\$1,500 = 135,045 INR/);
  assert.match(text, /2 ETH = \$3,001 = 270,090 INR/);
  assert.match(text, /\$1,300 \(support\).*\$1,729 \(resistance\)/);
  assert.match(text, /below its \$1,600 average of 50 days; above its \$1,400 average of 200 days; RSI 25 \(oversold\)/);
  assert.match(facts(now, "PEPE price"), /\$0\.000004321; .*24 hours down 9\.0%/);
});

const ask = (question) => new Request("https://langrad.com/api/ask", { method: "POST", headers: { origin: "https://langrad.com" }, body: JSON.stringify({ question }) });
const counter = () => {
  const db = new DatabaseSync(":memory:");
  return new Counter((text, ...values) => db.prepare(text).all(...values));
};
const told = async (question, prices) => {
  let system;
  const ai = { run: async (_, { messages }) => { system = messages[0].content; return new Blob([]).stream(); } };
  const r = await answer(ask(question), ai, counter(), prices);
  await r.text();
  return [r.status, r.headers.get("x-market"), /Live crypto market data, /.test(system)];
};

test("a question about the market gets the data, another does not", async () => {
  assert.deepEqual(await told("eth price", source(web())), [200, "1", true]);
  assert.deepEqual(await told("Who wrote Hamlet?", source(web())), [200, null, false]);
});

test("without prices the question is still answered", async () => {
  assert.deepEqual(await told("eth price", source(web(() => true))), [200, null, false]);
  assert.deepEqual(await told("eth price", source(web((u) => /v2|start=[1-4]/.test(u)))), [200, "1", true]);
});

test("many visitors at once ask the source only once", async () => {
  web.asked = 0;
  const s = source(web());
  await Promise.all(Array.from({ length: 20 }, () => s.now()));
  assert.ok(web.asked < 20, String(web.asked));
});

import { CHAIN, OPEN, ORDERS, QUOTE, TOKEN, WAIT, amount, check } from "../../../site/own-model/order.js";

const json = (status, body) =>
  Response.json(body, { status, headers: { "cache-control": "no-store" } });

/// Public services that read Robinhood Chain, in the order they are asked.
const NODES = ["https://rpc.mainnet.chain.robinhood.com", "https://robinhood-rpc.publicnode.com", "https://robinhood.drpc.org", "https://robinhood.daybreak-rpc.network"];
const WALLET = /^0x[0-9a-fA-F]{40}$/;
const ID = /^0x[0-9a-f]{64}$/;
/// Orders one visitor can start in a day. A started order costs nothing; this
/// only keeps the list from being filled by one person.
export const A_DAY = 20;
const STATES = ["none", "paid", "delivered", "refunded"];

const own = (request) => request.headers.get("origin") === new URL(request.url).origin;

const read = async (request) => {
  const raw = await request.text();
  if (raw.length > 4000) return { status: 413 };
  try { return { body: JSON.parse(raw) }; } catch { return { body: undefined }; }
};

/// Checks an order from langrad.com/own-model and names its price. The price
/// is decided here and never taken from the page. Nothing is kept by this.
export const order = async (request) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { status, body } = await read(request);
  if (status) return json(status, { why: "This is too long." });
  const result = check(body);
  return result.wrong ? json(400, result) : json(200, { ...result, open: OPEN });
};

/// What the contract says about an order of this wallet: its state and the
/// amount that was paid. `ask` sends one call to the chain service.
export const onChain = async (ask, wallet, id) => {
  const data = "0xbb5f4629" + wallet.slice(2).toLowerCase().padStart(64, "0") + id.slice(2);
  const out = await ask({ jsonrpc: "2.0", id: 1, method: "eth_call", params: [{ to: ORDERS, data }, "latest"] });
  const hex = out?.result;
  if (typeof hex !== "string" || hex.length !== 2 + 64 * 4) throw new Error("the chain did not answer");
  const word = (n) => BigInt("0x" + hex.slice(2 + 64 * n, 2 + 64 * (n + 1)));
  return { paid: word(0).toString(), at: Number(word(1)), inToken: word(2) === 1n, state: STATES[Number(word(3))] ?? "none" };
};

export const node = async (body) => {
  // The first service refuses many requests from servers like ours, so the
  // next one is asked when one gives no result.
  let last;
  for (const at of NODES) {
    try {
      const r = await fetch(at, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body), signal: AbortSignal.timeout(6000) });
      const out = JSON.parse(await r.text());
      if (typeof out?.result === "string") return out;
      last = out;
    } catch (e) { last = { error: String(e).slice(0, 80) }; }
  }
  return last;
};

/// Keeps a checked order with its price, and says how to pay it: the number
/// of the order, the amount, and until when. Nothing is paid by this; the
/// visitor's own wallet pays the contract.
export const place = async (request, kept, who, now = Date.now()) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  if (!OPEN || !kept) return json(503, { why: "Orders are not open." });
  const { status, body } = await read(request);
  if (status) return json(status, { why: "This is too long." });
  const result = check(body);
  if (result.wrong) return json(400, result);
  const wallet = typeof body.wallet === "string" ? body.wallet : "";
  if (!WALLET.test(wallet)) return json(400, { why: "Connect a wallet first." });
  const pay = body.pay === "grad" ? "grad" : body.pay === "eth" ? "eth" : "";
  const owed = amount(result.order.size, pay);
  if (!pay) return json(400, { why: "Choose ETH or GRAD." });
  if (!owed) return json(400, { why: "The price in GRAD is not set yet. Pay with ETH." });
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const id = "0x" + [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
  const seconds = Math.floor(now / 1000);
  const made = { id, wallet: wallet.toLowerCase(), pay, amount: owed, expiry: seconds + QUOTE, created: seconds, ...result.order };
  const day = new Date(now).toISOString().slice(0, 10);
  if ((await kept.save(made, who, day, A_DAY)) !== "ok") return json(429, { why: "That is enough orders for today. Pay or leave the ones you started, and come back tomorrow." });
  return json(200, { id, pay, amount: owed, expiry: made.expiry, chain: CHAIN, orders: ORDERS, token: pay === "grad" ? TOKEN : "", wait: WAIT });
};

/// One kept order and what the contract says about it. Only for the wallet
/// that placed it, so that nobody reads what another person ordered.
export const state = async (request, kept, ask = node) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { body } = await read(request);
  const id = typeof body?.id === "string" ? body.id : "", wallet = typeof body?.wallet === "string" ? body.wallet.toLowerCase() : "";
  if (!ID.test(id) || !WALLET.test(wallet) || !kept) return json(400, { why: "This is not the number of an order." });
  const made = await kept.find(id);
  if (!made || made.wallet !== wallet) return json(404, { why: "There is no such order of this wallet." });
  let chain;
  try { chain = await onChain(ask, wallet, id); } catch { return json(502, { why: "The chain could not be asked. Try again in a minute." }); }
  // Somebody can call the contract by hand with less: that is not a paid order.
  const enough = chain.state !== "none" && BigInt(chain.paid) >= BigInt(made.amount) && chain.inToken === (made.pay === "grad");
  const { wallet: _, ...order } = made;
  return json(200, { order, state: chain.state, paid: chain.paid, enough, paidAt: chain.at });
};

/// The list of orders, in the rows of a database. `sql(text, ...values)`
/// returns the rows.
export class Kept {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS orders (id TEXT PRIMARY KEY, wallet TEXT, created INTEGER, content TEXT)");
    sql("CREATE TABLE IF NOT EXISTS started (day TEXT, who TEXT, n INTEGER, PRIMARY KEY (day, who))");
  }

  save(order, who, day, most) {
    this.sql("DELETE FROM started WHERE day <> ?", day);
    const [row] = this.sql("SELECT n FROM started WHERE day = ? AND who = ?", day, who);
    if ((row?.n ?? 0) >= most) return "limit";
    this.sql("INSERT INTO started VALUES (?, ?, 1) ON CONFLICT DO UPDATE SET n = n + 1", day, who);
    this.sql("INSERT INTO orders VALUES (?, ?, ?, ?)", order.id, order.wallet, order.created, JSON.stringify(order));
    return "ok";
  }

  find(id) {
    const [row] = this.sql("SELECT content FROM orders WHERE id = ?", id);
    return row ? JSON.parse(row.content) : null;
  }
}

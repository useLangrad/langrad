import { BUILDER, CHAIN, KEEP, OPEN, ORDERS, QUOTE, TOKEN, WAIT, amount, builderText, check, findText } from "../../../site/own-model/order.js";
import { wallet as signedBy } from "./grad.js";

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

/// Whether the contract holds, or has passed on, the full price in the right money.
export const paidInFull = (made, chain) =>
  ["paid", "delivered"].includes(chain.state) && BigInt(chain.paid) >= BigInt(made.amount) && chain.inToken === (made.pay === "grad");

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
  const random = () => [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, "0")).join("");
  // The number of an order is public on the chain; the key is not. Only who has the key reads the order.
  const id = "0x" + random(), key = random();
  const seconds = Math.floor(now / 1000);
  const made = { id, key, wallet: wallet.toLowerCase(), pay, amount: owed, expiry: seconds + QUOTE, created: seconds, ...result.order };
  const day = new Date(now).toISOString().slice(0, 10);
  if ((await kept.save(made, who, day, A_DAY)) !== "ok") return json(429, { why: "That is enough orders for today. Pay or leave the ones you started, and come back tomorrow." });
  return json(200, { id, key, pay, amount: owed, expiry: made.expiry, chain: CHAIN, orders: ORDERS, token: pay === "grad" ? TOKEN : "", wait: WAIT });
};

/// What of the work on an order its customer sees.
export const shown = (work) => work && { step: work.step === "broken" ? "starting" : work.step, at: work.at, report: work.report ?? null, file: work.file ?? null };

/// One kept order and what the contract says about it. Only for the wallet
/// that placed it, so that nobody reads what another person ordered.
export const state = async (request, kept, ask = node) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { body } = await read(request);
  const id = typeof body?.id === "string" ? body.id : "", wallet = typeof body?.wallet === "string" ? body.wallet.toLowerCase() : "";
  if (!ID.test(id) || !WALLET.test(wallet) || !kept) return json(400, { why: "This is not the number of an order." });
  const made = await kept.find(id);
  if (!made || made.wallet !== wallet || !made.key || body.key !== made.key) return json(404, { why: "This browser has no key for this order. Use “Find my orders” with your wallet." });
  let chain;
  try { chain = await onChain(ask, wallet, id); } catch { return json(502, { why: "The chain could not be asked. Try again in a minute." }); }
  // Somebody can call the contract by hand with less: that is not a paid order.
  const enough = chain.state !== "none" && BigInt(chain.paid) >= BigInt(made.amount) && chain.inToken === (made.pay === "grad");
  // Whoever paid late is not forgotten: the work starts when they look.
  if (chain.state === "paid" && enough) await kept.start(id, Date.now());
  const { wallet: _, key: __, ...order } = made;
  return json(200, { order, state: chain.state, paid: chain.paid, enough, paidAt: chain.at, work: shown(await kept.work(id)), used: await kept.used(id) });
};

/// The orders of a wallet with their keys, for a person whose browser lost
/// them. The wallet signs a short text for it.
export const mine = async (request, kept) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { body } = await read(request);
  const at = signedBy(body?.pass, Date.now(), findText);
  if (!at || !kept) return json(400, { why: "This signature is not valid. Sign again." });
  return json(200, { orders: (await kept.of(at)).map(({ id, key, wallet, name, size, pay, amount: owed, kind, model, minutes }) => ({ id, key, wallet, name, size, pay, amount: owed, kind, model, minutes })) });
};

/// The finished model as a download, for whoever has the key of the order. A
/// form on the page asks for it, so that the key is in no address.
export const file = async (request, kept, files, ask = node) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  const form = await request.formData().catch(() => undefined);
  const id = String(form?.get("id") ?? ""), key = String(form?.get("key") ?? "");
  const made = ID.test(id) && kept ? await kept.find(id) : null;
  if (!made?.key || made.key !== key) return json(404, { why: "There is no such order." });
  const work = await kept.work(id);
  if (work?.step !== "ready") return json(404, { why: "This model is not ready." });
  const chain = await onChain(ask, made.wallet, id).catch(() => undefined);
  if (!chain) return json(502, { why: "The chain could not be asked. Try again in a minute." });
  if (chain.state === "refunded") return json(410, { why: "This order was paid back." });
  const body = await files.getByName(id).stream();
  if (!body) return json(410, { why: "The file is no longer kept." });
  return new Response(body, { headers: {
    "content-type": "application/zip", "content-length": String(work.file.size), "cache-control": "no-store",
    "content-disposition": `attachment; filename="${made.name}.zip"`, "x-content-type-options": "nosniff",
  } });
};

/// The orders of the last days and how far each is, for the owner of the
/// builder's wallet, who signs a short text for it.
export const orders = async (request, kept, ask = node, now = Date.now()) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { body } = await read(request);
  if (signedBy(body?.pass, now, builderText) !== BUILDER.toLowerCase()) return json(403, { why: "This needs the signature of the builder's wallet." });
  const all = await kept.since(Math.floor(now / 1000) - KEEP * 86400);
  const chains = await Promise.all(all.slice(0, 20).map((o) => onChain(ask, o.wallet, o.id).catch(() => null)));
  return json(200, { orders: all.slice(0, 20).map((o, n) => ({ ...o, state: chains[n]?.state ?? "unknown", paidAt: chains[n]?.at ?? 0 })), more: Math.max(0, all.length - 20) });
};

/// One finished file, in pieces in the rows of a database.
export class Pieces {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS pieces (n INTEGER PRIMARY KEY, bytes BLOB)");
  }
  put(n, bytes) { this.sql("INSERT INTO pieces VALUES (?, ?) ON CONFLICT DO UPDATE SET bytes = excluded.bytes", n, bytes); }
  /// Drops pieces of an earlier try and says how large the file is, or -1 when one is missing.
  finish(parts) {
    this.sql("DELETE FROM pieces WHERE n >= ?", parts);
    const [{ n, size }] = this.sql("SELECT count(*) AS n, coalesce(sum(length(bytes)), 0) AS size FROM pieces");
    return n === parts && n > 0 ? size : -1;
  }
  read(n) { return this.sql("SELECT bytes FROM pieces WHERE n = ?", n)[0]?.bytes; }
  stream() {
    if (!this.read(0)) return null;
    let n = 0;
    return new ReadableStream({
      type: "bytes",
      pull: (out) => {
        const bytes = this.read(n++);
        if (bytes) out.enqueue(new Uint8Array(bytes)); else { out.close(); out.byobRequest?.respond(0); }
      },
    });
  }
}

/// The list of orders, in the rows of a database. `sql(text, ...values)`
/// returns the rows.
export class Kept {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS orders (id TEXT PRIMARY KEY, wallet TEXT, created INTEGER, content TEXT)");
    sql("CREATE TABLE IF NOT EXISTS online (id TEXT PRIMARY KEY, n INTEGER)");
    sql("CREATE TABLE IF NOT EXISTS work (id TEXT PRIMARY KEY, content TEXT)");
    sql("CREATE TABLE IF NOT EXISTS started (day TEXT, who TEXT, n INTEGER, PRIMARY KEY (day, who))");
    sql("CREATE TABLE IF NOT EXISTS talk (id TEXT, n INTEGER, question TEXT, answer TEXT, at INTEGER, PRIMARY KEY (id, n))");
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

  /// Counts one online answer. Returns how many were used, or 0 when none is left.
  use(id, most) {
    const used = this.used(id);
    if (used >= most) return 0;
    this.sql("INSERT INTO online VALUES (?, 1) ON CONFLICT DO UPDATE SET n = n + 1", id);
    return used + 1;
  }
  unuse(id) { this.sql("UPDATE online SET n = max(0, n - 1) WHERE id = ?", id); }
  used(id) { return this.sql("SELECT coalesce(sum(n), 0) AS n FROM online WHERE id = ?", id)[0].n; }

  of(wallet) {
    return this.sql("SELECT content FROM orders WHERE wallet = ? ORDER BY created DESC LIMIT 100", wallet).map((r) => JSON.parse(r.content));
  }

  /// Orders with work, for their maker: without keys, secrets and examples.
  since(seconds) {
    return this.sql("SELECT o.content, w.content AS work FROM orders o JOIN work w ON w.id = o.id WHERE o.created >= ? ORDER BY o.created DESC LIMIT 500", seconds)
      .map((r) => ({ ...JSON.parse(r.content), key: undefined, examples: undefined, instructions: undefined, work: (({ why, proof, short, opened }) => ({ ...shown(JSON.parse(r.work)), why: why ?? null, proof: proof ?? null, short: short ?? false, opened: opened ?? null }))(JSON.parse(r.work)) }));
  }

  /// Orders that may have been paid and are not worked on: a few each minute.
  unseen(seconds, turn, few = 8) {
    const [{ n }] = this.sql("SELECT count(*) AS n FROM orders o WHERE o.created >= ? AND NOT EXISTS (SELECT 1 FROM work w WHERE w.id = o.id)", seconds - 7200);
    if (!n) return [];
    return this.sql("SELECT content FROM orders o WHERE o.created >= ? AND NOT EXISTS (SELECT 1 FROM work w WHERE w.id = o.id) ORDER BY created DESC LIMIT ? OFFSET ?",
      seconds - 7200, few, (turn % Math.ceil(n / few)) * few).map((r) => JSON.parse(r.content));
  }

  start(id, now) { this.sql("INSERT INTO work VALUES (?, ?) ON CONFLICT DO NOTHING", id, JSON.stringify({ step: "queued", at: now, paid: now })); }

  /// Orders that need something: the oldest first, and those with a machine always.
  open() {
    return this.sql("SELECT o.content, w.content AS work FROM work w JOIN orders o ON o.id = w.id WHERE json_extract(w.content, '$.step') NOT IN ('ready', 'failed', 'over') OR json_extract(w.content, '$.machine') IS NOT NULL ORDER BY o.created LIMIT 5")
      .map((r) => ({ order: JSON.parse(r.content), work: JSON.parse(r.work) }));
  }

  work(id) {
    const [row] = this.sql("SELECT content FROM work WHERE id = ?", id);
    return row ? JSON.parse(row.content) : null;
  }

  change(id, some) {
    const work = this.work(id);
    if (work) this.sql("UPDATE work SET content = ? WHERE id = ?", JSON.stringify({ ...work, ...some }), id);
  }

  /// Takes an order for one round, so that two rounds never do the same.
  claim(id, now, until) {
    if ((this.work(id)?.lease ?? 0) > now) return false;
    this.change(id, { lease: until });
    return true;
  }

  rented(id, day, some) {
    this.sql("INSERT INTO started VALUES (?, 'machines', 1) ON CONFLICT DO UPDATE SET n = n + 1", day);
    this.change(id, some);
  }
  rentedToday(day) { return this.sql("SELECT coalesce(sum(n), 0) AS n FROM started WHERE day = ? AND who = 'machines'", day)[0].n; }
  machineId(id, name, number) {
    const m = this.work(id)?.machine;
    if (m?.name === name) this.change(id, { machine: { ...m, id: number } });
  }

  // ---- Questions for a model on a rented card (langrad.com/gpu)

  /// Keeps a question until the machine comes for it. Returns its number, 0
  /// when none is left, and -1 while the one before has no answer.
  asked(id, question, most, now) {
    // A machine that never answered must not block the next question.
    this.sql("UPDATE talk SET answer = '(No answer came. Ask again.)' WHERE id = ? AND answer IS NULL AND at < ?", id, now - 180_000);
    const [{ n, open }] = this.sql("SELECT count(*) AS n, coalesce(sum(answer IS NULL), 0) AS open FROM talk WHERE id = ?", id);
    if (open) return -1;
    if (n >= most) return 0;
    this.sql("INSERT INTO talk VALUES (?, ?, ?, NULL, ?)", id, n + 1, question, now);
    return n + 1;
  }
  next(id) { return this.sql("SELECT n, question FROM talk WHERE id = ? AND answer IS NULL ORDER BY n LIMIT 1", id)[0] ?? null; }
  said(id, n, answer) { this.sql("UPDATE talk SET answer = ? WHERE id = ? AND n = ? AND answer IS NULL", answer, id, n); }
  /// The answer, null while there is none, and nothing for an unknown question.
  heard(id, n) { const [row] = this.sql("SELECT answer FROM talk WHERE id = ? AND n = ?", id, n); return row ? row.answer : undefined; }
  talked(id) { return this.sql("SELECT count(*) AS n FROM talk WHERE id = ? AND answer IS NOT NULL", id)[0].n; }
  /// Erases what a customer sent for a rental: examples, instructions, questions and answers.
  forget(id) {
    const made = this.find(id);
    if (!made) return;
    const { examples, instructions: _, ...rest } = made;
    this.sql("UPDATE orders SET content = ? WHERE id = ?", JSON.stringify({ ...rest, taught: examples?.length ?? rest.taught ?? 0 }), id);
    this.sql("UPDATE talk SET question = '', answer = '' WHERE id = ?", id);
  }
}

// A pretended chain and a pretended Telegram, for the tests. Nothing here
// reaches the network.
import { DatabaseSync } from "node:sqlite";
import { hook } from "../src/bot.js";
import { Kept, Pace, Seen } from "../src/kept.js";
import { ALL_A_SECOND, CHAT_PAUSE, GROUP_A_MINUTE, UPDATE_KEPT } from "../src/settings.js";
import { telegram } from "../src/telegram.js";
import { PARTS, Refused } from "../src/token.js";
import { EVENTS, tick } from "../src/watch.js";
import { Watches } from "../src/watched.js";

export const { FACTORY, SALES, SOLD_BY, LOCKER, POOL, POSITIONS, ZERO } = PARTS;
export const COIN = "0x" + "3".repeat(40), LATER = "0x" + "5".repeat(40), MAKER = "0x" + "4".repeat(40);
export const who = (n) => "0x" + n.toString(16).padStart(2, "0").repeat(20);
export const padded = (a) => "0x" + a.slice(2).padStart(64, "0");
const word = (n) => BigInt(n).toString(16).padStart(64, "0");
/// A text as a contract answers it
export const words = (t) => { const h = Buffer.from(t).toString("hex"); return "0x" + word(32) + word(h.length / 2) + h.padEnd(Math.ceil(h.length / 64) * 64, "0"); };

export const log = (address, block, topics, data) => ({ address, topics, data, blockNumber: "0x" + block.toString(16), logIndex: "0x0" });
export const moved = (block, from, to, amount) => log(COIN, block, [PARTS.TRANSFER, padded(from), padded(to)], "0x" + word(amount));
export const launched = (token, block) => log(FACTORY, block, [PARTS.LAUNCHED, padded(token), padded(MAKER), padded(ZERO)], "0x" + word(0) + word(77) + word(1));

/// The token of the tests of crates/tokens, transfer for transfer
export const token = () => ({
  logs: [
    moved(100, ZERO, FACTORY, 10_000), moved(100, FACTORY, POOL, 10_000), launched(COIN, 100), moved(105, POOL, MAKER, 900), moved(110, POOL, who(1), 1_000),
    moved(5000, who(1), who(2), 400), moved(5001, who(2), who(3), 100), moved(6000, POOL, who(4), 700), moved(7000, POOL, who(9), 500), moved(8000, MAKER, POOL, 300), launched(LATER, 0xf00000),
  ],
  widest: 6_000_000, owner: "", papers: LOCKER, contracts: [who(9)], name: words("Night Cat"), symbol: "0x" + "434f494e".padEnd(64, "0"),
});

export const TIME = 1_800_000_000;
export const pretend = (t) => {
  const node = {
    asked: [],
    ask: async (method, [p, q]) => {
      node.asked.push(method);
      if (t.down) throw new Error("the chain service did not answer");
      if (method === "eth_getBlockByNumber") return { number: "0x1000000", timestamp: "0x" + TIME.toString(16) };
      if (method === "eth_getCode") return p === COIN || t.contracts.includes(p) ? "0x60" : "0x";
      if (method === "eth_getStorageAt") return "0x0";
      if (method === "eth_call") {
        const is = (f) => p.data.startsWith(f);
        if (is(PARTS.OWNER)) { if (!t.owner) throw new Refused("reverted"); return padded(t.owner); }
        if (is(PARTS.OWNER_OF)) { if (p.to !== POSITIONS || !p.data.endsWith((77).toString(16))) throw new Error("asked the wrong paper"); return padded(t.papers); }
        if (is(PARTS.DECIMALS)) return "0x" + word(2);
        return is(PARTS.NAME) ? t.name : t.symbol;
      }
      if (method === "eth_getLogs") {
        const from = Number(p.fromBlock), to = Number(p.toBlock);
        if (typeof p.address !== "string") throw new Error("the node refuses lists of contracts");
        if (to - from >= t.widest) throw new Refused("too many blocks");
        return t.logs.filter((l) => Number(l.blockNumber) >= from && Number(l.blockNumber) <= to && l.address === p.address && p.topics.every((x, i) => x === null || x.includes(l.topics[i])));
      }
      throw new Error(`not asked in these tests: ${method} ${q}`);
    },
  };
  return node;
};

export const SECRET = "only_Telegram-and-we_know-this", GROUP = -1001, OTHER = -1002, ADMIN = 11, MEMBER = 12, PERSON = 13;

/// The whole bot with everything outside it pretended. `post` sends an update
/// through the door and waits until it is handled.
export const world = ({ admins = { [GROUP]: [ADMIN], [OTHER]: [MEMBER] }, node = pretend(token()), name } = {}) => {
  const w = { clock: 1_800_000_000_000, calls: [], slept: [], logs: [], refusals: [], dbs: new Map(), node };
  const sql = (db) => (text, ...values) => db.prepare(text).all(...values);
  const db = (chat) => w.dbs.get(chat) ?? w.dbs.set(chat, new DatabaseSync(":memory:")).get(chat);
  w.dbs.set("shared", new DatabaseSync(":memory:"));
  const shared = w.dbs.get("shared");
  const atomic = (work) => { shared.exec("BEGIN"); try { const out = work(); shared.exec("COMMIT"); return out; } catch (e) { shared.exec("ROLLBACK"); throw e; } };
  let seen, pace, watches;
  /// As after a restart of the Worker: everything in memory is new, what is stored stays.
  w.restart = () => { seen = new Seen(sql(shared)); pace = new Pace({ pause: CHAT_PAUSE, group: GROUP_A_MINUTE, all: ALL_A_SECOND }); watches = new Watches(sql(shared), atomic); };
  w.restart();
  const sleep = async (ms) => { w.slept.push(ms); w.clock += ms; };
  const web = async (url, o) => {
    const method = url.split("/").pop(), body = JSON.parse(o.body);
    w.calls.push({ method, ...body });
    // What Telegram says instead of yes: a refusal with its status, or no answer at all.
    if (w.refusals.length) {
      const no = w.refusals.shift();
      if (no === "broken") throw new Error("the connection broke");
      return Response.json(no.body ?? no, { status: no.status ?? 429 });
    }
    if (method === "getChatAdministrators") return Response.json({ ok: true, result: (admins[body.chat_id] ?? []).map((id) => ({ status: "administrator", user: { id } })) });
    return Response.json({ ok: true, result: { message_id: w.calls.length } });
  };
  const bot = telegram({ token: "PRETENDED", get: web, sleep, pace: (chat, group) => pace.slot(chat, group, w.clock) });
  const waiting = [];
  w.d = {
    secret: SECRET, name, node, sleep, now: () => w.clock, send: bot.send, admins: bot.admins,
    shared: {
      cached: (...a) => seen.cached(...a), keep: (...a) => seen.keep(...a), begin: (...a) => pace.begin(...a), end: (...a) => pace.end(...a),
      watch: (...a) => watches.add(...a), watched: (...a) => watches.list(...a), unwatch: (...a) => watches.remove(...a), forget: (...a) => watches.forget(...a), any: () => watches.any(), start: (...a) => watches.start(...a),
      tokens: (...a) => watches.tokens(...a), learn: (...a) => watches.learn(...a), save: (...a) => watches.save(...a), settle: (...a) => watches.settle(...a), claim: (...a) => watches.claim(...a), done: (...a) => watches.done(...a),
    },
    store: (chat) => new Kept(sql(db(chat))),
    first: (id) => seen.first(id, w.clock, UPDATE_KEPT),
    later: (work) => waiting.push(work),
    log: (words) => w.logs.push(words),
  };
  w.post = async (update, { secret = SECRET, method = "POST", path = "/hook" } = {}) => {
    const headers = secret === null ? {} : { "x-telegram-bot-api-secret-token": secret };
    const reply = await hook(new Request(`https://bot.example${path}`, { method, headers, body: method === "POST" ? (typeof update === "string" ? update : JSON.stringify(update)) : undefined }), w.d);
    await Promise.all(waiting.splice(0));
    return reply;
  };
  let id = 1000;
  /// A message as Telegram sends it
  w.say = (chat, from, text, more = {}) => w.post({ update_id: id++, message: { message_id: id, date: TIME, chat: { id: chat, type: chat < 0 ? "supergroup" : "private" }, from: { id: from, is_bot: false }, text, ...more } });
  /// One run of the clock
  w.tick = () => tick(w.d);
  w.sent = () => w.calls.filter((c) => c.method === "sendMessage");
  w.last = () => w.sent().at(-1)?.text;
  /// Tables and how many rows they hold, for one chat and for what all chats share
  w.counts = (chat) => ({ chat: Object.fromEntries(w.stored(chat).map(([name, rows]) => [name, rows.length])), shared: Object.fromEntries(w.stored("shared").map(([name, rows]) => [name, name === "watches" || name === "alerts" ? `${rows.length} (of this chat: ${rows.filter((r) => r.chat === chat).length})` : rows.length])) });
  /// Everything that is stored, of every chat, as one text
  w.stored = (chat) => {
    const one = (d) => d.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").all().map(({ name }) => [name, d.prepare(`SELECT * FROM "${name}"`).all()]);
    return chat === undefined ? JSON.stringify([...w.dbs].map(([c, d]) => [c, one(d)])) : one(db(chat));
  };
  return w;
};

export const WALLET = "0x" + "a".repeat(40), FRIEND = "0x" + "b".repeat(40), CAT = "0x" + "c".repeat(40), SAFE = "0x" + "d".repeat(40);
const tx = (n) => "0x" + n.toString(16).padStart(64, "0");
const hex = (n) => "0x" + n.toString(16);

/// A pretended chain for watching: blocks that grow, a final block behind
/// them, and logs that can be put in, moved and taken out.
export const chain = () => {
  const c = {
    latest: 1000, final: 900, logs: [], asked: [], read: [], contracts: [SAFE], tokens: { [CAT]: ["CAT", 2] }, down: false, widest: Infinity, n: 0,
    /// Tokens move, in a new transaction
    move: (block, from, to, amount, token = CAT) => c.put(block, token, [EVENTS.TRANSFER, padded(from), padded(to)], "0x" + word(amount)),
    allow: (block, owner, spender, amount, token = CAT) => c.put(block, token, [EVENTS.APPROVAL, padded(owner), padded(spender)], "0x" + (typeof amount === "string" ? amount : word(amount))),
    put: (block, address, topics, data) => { const l = { address, topics, data, blockNumber: hex(block), logIndex: hex(c.n), transactionHash: tx(++c.n) }; c.logs.push(l); return l; },
    ask: async (method, [p]) => {
      c.asked.push(method);
      if (c.down) throw new Error("the chain service did not answer");
      if (method === "eth_getBlockByNumber") return { number: hex(p === "finalized" ? c.final : c.latest), timestamp: hex(TIME) };
      if (method === "eth_getCode") return c.contracts.includes(p) ? "0x60" : "0x";
      if (method === "eth_call") {
        const known = c.tokens[p.to];
        if (!known) throw new Refused("reverted");
        return p.data === PARTS.SYMBOL ? (known[0].startsWith("0x") ? known[0] : words(known[0])) : "0x" + word(known[1]);
      }
      if (method === "eth_getLogs") {
        const from = Number(p.fromBlock), to = Number(p.toBlock);
        c.read.push([from, to]);
        if (p.address !== undefined && typeof p.address !== "string") throw new Error("the node refuses lists of contracts");
        if (to - from >= c.widest) throw new Refused("too many blocks");
        return c.logs.filter((l) => Number(l.blockNumber) >= from && Number(l.blockNumber) <= to && (!p.address || l.address === p.address) && p.topics.every((x, i) => x === null || x.includes(l.topics[i]))).map((l) => ({ ...l }));
      }
      throw new Error(`not asked in these tests: ${method}`);
    },
  };
  return c;
};

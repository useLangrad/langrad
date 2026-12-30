// Reads a token on Robinhood Chain and adds up who holds it. This is the check
// of crates/tokens (lib.rs and rules.rs) written again in JavaScript, step for
// step and with the same names, so that `{ report, checks }` here can be laid
// next to the output of `langrad token check 0x… --block N --json`. Every
// number comes from the transfers in the chain. It gives no advice.

/// Parts of the launchpad Pons, as in crates/tokens/src/lib.rs
const FACTORY = "0x134216de473810945cd63d6c874e7a5c42e64ced";
const SALES = "0x7ed598bcef8bd9edd8c97a195c6d13f40801ec7e";
const SOLD_BY = "0x8d4aad4953d0ca700d468f3753aa14432d1b35b43ec6409f051fb6aa43a89607";
const HOOK = "0xb496109611aafb4f4b3792fff19f7bc80e5d65cc";
const EXECUTOR = "0xf4448c66031f84937c3393a046e003fc96fac03e";
const LOCKER = "0xa147624fd91da5586ed01506ddf598888e7a4631";
const VAULT = "0x18cdff81e5ae2a3ea6833f4b67450c6fdce6e980";
const ESCROW = "0xbb7cfc31ce0f041d8c63c6a21d8c1076e29ee95c";
const POOL = "0x8366a39cc670b4001a1121b8f6a443a643e40951";
const POSITIONS = "0x58daec3116aae6d93017baaea7749052e8a04fa7";
const ZERO = "0x0000000000000000000000000000000000000000";
const DEAD = "0x000000000000000000000000000000000000dead";
const IMPLEMENTATION = "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";
/// The numbers of the events and functions. The Rust code works them out from
/// their descriptions; here they are written down.
const TRANSFER = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"; // Transfer(address,address,uint256)
const LAUNCHED = "0x842c5bda411a0e2bd89d5c6ff6127908991b5ace838b8ffea29341800846f331"; // TokenLaunchedInstant(address,address,address,uint256,uint256,int24)
const OWNER = "0x8da5cb5b", OWNER_OF = "0x6352211e", DECIMALS = "0x313ce567", SYMBOL = "0x95d89b41", NAME = "0x06fdde03";
export const PARTS = { FACTORY, SALES, SOLD_BY, LOCKER, POOL, POSITIONS, ZERO, DEAD, TRANSFER, LAUNCHED, OWNER, OWNER_OF, DECIMALS, SYMBOL, NAME };

const WIDEST = 10_000_000, NARROWEST = 500;
/// More would take too long and too much memory.
const MOST_TRANSFERS = 200_000;
/// About the first twelve seconds of a token
const EARLY = 100;
/// Of the largest holders, this many are looked at closely.
const CLOSELY = 20;
/// Amounts are added up as in Rust, in numbers of 128 bits.
const LARGEST = 2n ** 128n - 1n;

/// The chain service understood the question and refused it.
export class Refused extends Error {}
/// Something a person can be told as it is.
export class Told extends Error {}

const isHex = (s) => /^[0-9a-fA-F]*$/.test(s);
const digits = (s) => String(s ?? "").replace(/^(0x)+/, "");
const tell = (yes, words) => { if (!yes) throw new Told(words); };
const some = (found) => { if (found === undefined || found === null) throw new Error("the chain service left something out"); return found; };
const whole = (v) => {
  if (typeof v !== "string" || !/^(0x)?[0-9a-fA-F]+$/.test(v)) throw new Error("the chain service left something out");
  return Number(BigInt("0x" + digits(v)));
};
const number = (hex) => {
  const d = digits(hex);
  if (!d || !isHex(d)) return null;
  const n = BigInt("0x" + d);
  return n > LARGEST ? null : n;
};
const padded = (address) => "0x" + digits(address).padStart(64, "0");
const unpadded = (word) => {
  const d = digits(word);
  return d.length === 64 && isHex(d) ? "0x" + d.slice(24).toLowerCase() : null;
};
/// `1500000`, with 6 places after the point, is `1.5`
export const shown = (all, places) => {
  const text = all.padStart(places + 1, "0"), a = text.slice(0, text.length - places), b = text.slice(text.length - places).replace(/0+$/, "");
  return b ? `${a}.${b}` : a;
};

/// The ticker a token gives itself. Anyone can choose any, so only plain
/// letters and digits are kept, and never many.
export const symbol = (answer) => {
  const d = digits(answer);
  if (!isHex(d) || d.length < 64) return null;
  const bytes = (d.match(/../g) ?? []).map((b) => parseInt(b, 16));
  // Either a text with its length in front, or 32 bytes filled with zeros.
  let raw;
  if (bytes.length >= 96) {
    if (64 + bytes[63] > bytes.length) return null;
    raw = bytes.slice(64, 64 + bytes[63]);
  } else raw = bytes.slice(0, 32);
  const name = raw.map((b) => String.fromCharCode(b)).filter((c) => /[0-9A-Za-z.$-]/.test(c)).slice(0, 12).join("");
  return name || null;
};

/// The longer name, as its bytes say. It is not part of the report of the Rust
/// check and holds no number; whoever shows it must clean it.
export const named = (answer) => {
  const d = digits(answer);
  if (!isHex(d) || d.length < 64) return "";
  const bytes = (d.match(/../g) ?? []).map((b) => parseInt(b, 16));
  let raw = bytes.slice(0, 32).filter((b) => b);
  if (bytes.length >= 96) {
    const long = Number(BigInt("0x" + d.slice(64, 128)));
    if (!(long <= 400)) return "";
    raw = bytes.slice(64, 64 + long);
  }
  // Bytes that are no writing give no name.
  try { return new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(raw)); } catch { return ""; }
};

/// Asks again after a pause when the service is busy or a connection breaks,
/// and gives up at `until`. One report needs many questions.
export const patient = (node, { sleep = (ms) => new Promise((r) => setTimeout(r, ms)), now = Date.now, until = Infinity } = {}) => {
  const again = async (ask) => {
    for (let pause = 1000; ; pause *= 2) {
      tell(now() <= until, "reading this token took too long for a chat message. It may have very many transfers");
      try {
        return await ask();
      } catch (e) {
        if (e instanceof Refused || e instanceof Told || pause >= 16_000 || now() + pause > until) throw e;
        await sleep(pause);
      }
    }
  };
  return {
    ask: (method, params) => again(() => node.ask(method, params)),
    // Several questions in one request, where the service allows it.
    all: (calls) => again(() => (node.all ? node.all(calls) : Promise.all(calls.map(([method, params]) => node.ask(method, params))))),
  };
};

/// `null` if the contract has no such function
const read = async (node, to, data) => {
  try {
    const v = await node.ask("eth_call", [{ to, data }, "latest"]);
    return typeof v === "string" && v.length >= 66 ? v : null;
  } catch (e) {
    if (e instanceof Refused) return null;
    throw e;
  }
};

/// All events that fit, oldest first.
const events = async (node, contract, topics, from, to, each) => {
  let at = from, width = WIDEST;
  while (at <= to) {
    const end = Math.min(to, at + width - 1);
    let found;
    try {
      // The public service takes one contract as a text, not as a list.
      found = await node.ask("eth_getLogs", [{ fromBlock: "0x" + at.toString(16), toBlock: "0x" + end.toString(16), topics, address: contract }]);
    } catch (e) {
      if (!(e instanceof Refused) || width <= NARROWEST) throw e;
      width = Math.max(NARROWEST, Math.floor(Math.min(width, end - at + 1) / 2));
      continue;
    }
    if (!Array.isArray(found)) throw new Error("the chain service gave no list");
    for (const l of found) each(l);
    at = end + 1;
    // Later blocks may be emptier.
    width = Math.min(WIDEST, width * 2);
  }
};

const transfers = async (node, token, to) => {
  const all = [];
  await events(node, token, [[TRANSFER]], 0, to, (l) => {
    const t = l.topics;
    if (!Array.isArray(t)) throw new Error("an event without topics");
    tell(t.length === 3, "this is a contract for unique items, not a token");
    tell(all.length < MOST_TRANSFERS, `this token has more than ${MOST_TRANSFERS} transfers, which is too much to add up here`);
    const amount = number(l.data);
    tell(amount !== null, "this token has amounts too large to add up here");
    all.push({ block: whole(l.blockNumber), index: whole(l.logIndex), from: some(unpadded(t[1])), to: some(unpadded(t[2])), amount });
  });
  // The order of the chain; events of one place keep the order they came in.
  return all.sort((a, b) => a.block - b.block || a.index - b.index);
};

/// Which part of the machinery an address is, if any
const machinery = (a) => {
  if (a === ZERO || a === DEAD) return "burned";
  if (a === POOL) return "pool";
  if (a === LOCKER) return "locked";
  if ([FACTORY, SALES, HOOK, EXECUTOR, VAULT, ESCROW].includes(a)) return "launchpad";
  return null;
};

const byName = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

/// Wallets joined by direct transfers. Machinery and contracts join nobody:
/// a pool sends to everyone.
const joined = (all, holds, skip) => {
  const plain = (a) => (holds.get(a) ?? 0n) > 0n && !machinery(a) && !skip.has(a);
  const boss = new Map();
  const head = (a) => {
    for (let up = boss.get(a); up !== undefined && up !== a; up = boss.get(a)) a = up;
    return a;
  };
  for (const t of all) {
    if (t.from === t.to || t.amount <= 0n || !plain(t.from) || !plain(t.to)) continue;
    const a = head(t.from), b = head(t.to);
    if (!boss.has(t.from)) boss.set(t.from, a);
    if (!boss.has(t.to)) boss.set(t.to, b);
    boss.set(a, a);
    boss.set(b, a);
  }
  const groups = new Map();
  for (const a of [...boss.keys()].sort(byName)) {
    const h = head(a);
    groups.set(h, [...(groups.get(h) ?? []), a]);
  }
  return [...groups].sort((a, b) => byName(a[0], b[0])).map(([, g]) => g).filter((g) => g.length > 1);
};

/// Launches through both kinds of Pons, oldest first
const launches = async (node, token, creator, [from, to]) => {
  const only = (a) => (a ? [padded(a)] : null);
  const out = [];
  await events(node, FACTORY, [[LAUNCHED], only(token), only(creator)], from, to, (l) => {
    const data = typeof l.data === "string" ? l.data : "";
    out.push({ token: some(unpadded(l.topics?.[1])), creator: some(unpadded(l.topics?.[2])), block: whole(l.blockNumber), sale: null, paper: data.length >= 130 ? data.slice(66, 130) : null });
  });
  await events(node, SALES, [[SOLD_BY], only(token), null, only(creator)], from, to, (l) => {
    out.push({ token: some(unpadded(l.topics?.[1])), creator: some(unpadded(l.topics?.[3])), block: whole(l.blockNumber), sale: some(unpadded(l.topics?.[2])), paper: null });
  });
  return out.sort((a, b) => a.block - b.block);
};

/// Looks at a token as it was at `block`, or now. `token` is an address in
/// small letters. Gives the report, and the time of the block when the report
/// is of the newest one. The chain service sees which token is asked about.
export const look = async (node, token, block = null) => {
  const newest = some(await node.ask("eth_getBlockByNumber", ["latest", false]));
  const latest = whole(newest.number);
  block ??= latest;
  tell(block <= latest, `the chain has only ${latest} blocks so far`);
  const code = await node.ask("eth_getCode", [token, "latest"]);
  tell(typeof code === "string" && code.length > 2, "there is no contract at this address on Robinhood Chain");
  const all = await transfers(node, token, block);
  tell(all.length, `this contract has moved no tokens up to block ${block}`);
  const first = all[0].block;

  const holds = new Map(), since = new Map(), unknown = [];
  let supply = 0n, madeLater = false, odd = false;
  for (const t of all) {
    if (t.from === ZERO) {
      supply += t.amount;
      tell(supply <= LARGEST, "this token has amounts too large to add up here");
      madeLater ||= t.block > first;
    } else {
      const b = holds.get(t.from) ?? 0n;
      odd ||= b < t.amount;
      holds.set(t.from, b < t.amount ? 0n : b - t.amount);
    }
    if (t.to === ZERO) supply = supply < t.amount ? 0n : supply - t.amount;
    else {
      const b = (holds.get(t.to) ?? 0n) + t.amount;
      holds.set(t.to, b > LARGEST ? LARGEST : b);
      if (!since.has(t.to)) since.set(t.to, t.block);
    }
  }
  if (odd) unknown.push("its transfers do not add up, so it changes balances in another way and the shares below can be wrong");
  tell(supply > 0n, "all of this token was destroyed");
  const share = (amount) => Number(amount) / Number(supply) * 100;
  const sum = (list) => { const s = list.reduce((a, b) => a + b, 0n); return s > LARGEST ? LARGEST : s; };
  const held = (a) => holds.get(a) ?? 0n;

  // Who launched it
  const launch = (await launches(node, token, null, [first, Math.min(first + 10, latest)])).pop();
  let poolLocked = null, creator = null;
  if (launch) {
    const others = await launches(node, null, launch.creator, [Math.max(0, latest - (WIDEST - 1)), block]);
    creator = {
      address: launch.creator,
      holds: share(held(launch.creator)),
      sent: share(sum(all.filter((t) => t.from === launch.creator && t.to !== launch.creator).map((t) => t.amount))),
      other_launches: others.filter((o) => o.token !== token).length,
    };
    if (launch.paper) {
      const holder = unpadded(await read(node, POSITIONS, OWNER_OF + launch.paper));
      if (holder) poolLocked = [LOCKER, DEAD, ZERO].includes(holder);
    }
  } else unknown.push("who launched it: it did not come from the launchpad Pons");
  if (poolLocked === null) unknown.push("whether its pool can be emptied");
  const sale = launch?.sale ?? null;
  const part = (a) => (sale === a ? "sale" : machinery(a));

  const order = [...holds].filter(([, b]) => b > 0n).sort((a, b) => (a[1] < b[1] ? 1 : a[1] > b[1] ? -1 : byName(a[0], b[0])));
  const close = order.slice(0, CLOSELY);
  const unsure = close.filter(([a]) => !part(a) && creator?.address !== a).map(([a]) => a);
  const codes = new Map((await node.all(unsure.map((a) => ["eth_getCode", [a, "latest"]]))).map((c, i) => [unsure[i], typeof c === "string" ? c : "0x"]));
  const contracts = new Set();
  const top = close.map(([a, b]) => {
    let kind = part(a);
    if (!kind && creator?.address === a) kind = "creator";
    // A wallet that lends its address to a program is a wallet.
    if (!kind) kind = codes.get(a).length > 2 && !codes.get(a).startsWith("0xef0100") ? "contract" : "wallet";
    if (kind === "contract") contracts.add(a);
    return { address: a, share: share(b), kind };
  });
  // It sells to everyone, so it joins nobody.
  if (sale) contracts.add(sale);
  const groups = joined(all, holds, contracts).map((g) => [g, share(sum(g.map(held)))]).sort((a, b) => b[1] - a[1]).slice(0, 5);
  const early = sum(order.filter(([a]) => !part(a) && creator?.address !== a && !contracts.has(a) && since.has(a) && since.get(a) <= first + EARLY).map(([, b]) => b));

  const owner = unpadded(await read(node, token, OWNER));
  const slot = await node.ask("eth_getStorageAt", [token, IMPLEMENTATION, "latest"]);
  const places = number((await read(node, token, DECIMALS)) ?? "");
  const ticker = symbol((await read(node, token, SYMBOL)) ?? "") ?? "";
  if (block < latest) unknown.push("who controlled the contract at that block: owner, code and pool papers are as of now");
  return {
    report: {
      token, symbol: ticker, block,
      supply: shown(supply.toString(), places !== null && places <= 30n ? Number(places) : 0),
      transfers: all.length,
      holders: order.filter(([a]) => !part(a)).length,
      top, creator, groups,
      early: share(early),
      pool: share(sum([held(POOL), sale ? held(sale) : 0n])),
      pool_locked: poolLocked,
      owner: owner && owner !== ZERO && owner !== DEAD ? owner : null,
      code_can_change: typeof slot === "string" && /[^0]/.test(digits(slot)),
      made_later: madeLater,
      unknown,
    },
    time: block === latest && typeof newest.timestamp === "string" ? whole(newest.timestamp) : null,
  };
};

/// The longer name of a token, uncleaned
export const nameOf = async (node, token) => named((await read(node, token, NAME)) ?? "");

/// The standard limits, in percent of all tokens unless said otherwise. They
/// are a starting point and no judgement: a token that breaks none can still
/// lose all its value.
export const RULES = { largest: 5, ten: 25, creator: 5, group: 10, early: 15, holders: 100, launches: 3 };

/// One place after the point, written as Rust writes it: a number that lies
/// exactly between two goes to the even one, and a zero keeps its sign.
export const fixed = (x) => (Object.is(x, -0) ? "-0.0" : Number.isInteger(x * 4) && (x * 4) % 4 === 1 ? `${Math.floor(x)}.2` : x.toFixed(1));

/// What the report holds next to each limit, in the order of rules.rs
export const check = (r, rules = RULES) => {
  const free = r.top.filter((h) => ["wallet", "contract", "creator"].includes(h.kind)).map((h) => h.share);
  const most = (what, found, limit) => ({ what, found: `${fixed(found)}%`, limit: `${limit}% at most`, broken: found > limit });
  const is = (what, broken, yes, no) => ({ what, found: broken ? yes : no, limit: no, broken });
  const out = [
    most("largest holder", free[0] ?? 0, rules.largest),
    // Rust adds up from minus zero, so a token without such holders says "-0.0%"
    // there. It is kept, so that the two checks say the same; the message of
    // the bot shows it as 0.0% (text.js).
    most("ten largest holders", free.slice(0, 10).reduce((a, b) => a + b, -0), rules.ten),
    most("largest group of linked wallets", r.groups[0]?.[1] ?? 0, rules.group),
    most("still held by the first buyers", r.early, rules.early),
    { what: "holders", found: String(r.holders), limit: `${rules.holders} at least`, broken: r.holders < rules.holders },
    is("contract has an owner", r.owner !== null, "yes, and it may have special rights", "no"),
    is("code can be changed", r.code_can_change, "yes", "no known way"),
    is("tokens made after the start", r.made_later, "yes", "none so far"),
  ];
  if (r.creator) {
    out.push(most("held by its creator", r.creator.holds, rules.creator));
    out.push({ what: "other tokens of the creator, 13 days", found: String(r.creator.other_launches), limit: `${rules.launches} at most`, broken: r.creator.other_launches > rules.launches });
  }
  if (r.pool_locked !== null) out.push(is("pool can be emptied", !r.pool_locked, "yes", "no, locked"));
  return out;
};

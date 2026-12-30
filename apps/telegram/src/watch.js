// Looks at the chain for all watched addresses together, once a minute, and
// sends what is new. Reading follows `check` and `search` of crates/chain. It
// only reads.
import * as S from "./settings.js";
import { alert } from "./text.js";
import { Refused, symbol } from "./token.js";

const TRANSFER = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"; // Transfer(address,address,uint256)
const APPROVAL = "0x8c5be1e5ebec7d5bd14f71427d1e84f3dd0314c0f7b2291e5b200ac8c7c3b925"; // Approval(address,address,uint256)
const APPROVAL_ALL = "0x17307eab39ab6107e8899845ad3d59bd9653f200f220920489ca2b5937696c31"; // ApprovalForAll(address,address,bool)
const CONTRACT = {
  "0xbc7cd75a20ee27fd9adebab32041f755214dbc6bffa90cc0225b39da2e5c2d3b": "new code", // Upgraded(address)
  "0x1cf3b03a6cf19fa2baba4df148e9dcabedea7f8a5c07840e207e5c089be95d3e": "new code", // BeaconUpgraded(address)
  "0x7e644d79422f17c01e4894b5f4f588d331ebfa28653d42ae832dc59e38c9798f": "new administrator", // AdminChanged(address,address)
  "0x8be0079c531659141344cd1fd0a4f28419497f9722a3daafe3b4186f6b6457e0": "new owner", // OwnershipTransferred(address,address)
  "0x62e78cea01bee320cd4e420270b5ea74000d11b0c9f74754ebdbfc544b05a258": "paused", // Paused(address)
  "0x5db9ee0a495bf2e6ff9c91a7834c1ba4fdd244a5e8aa4e537bd38aeae4b073aa": "running again", // Unpaused(address)
};
export const EVENTS = { TRANSFER, APPROVAL, APPROVAL_ALL, CONTRACT };
const WIDEST = 1_000_000, NARROWEST = 500;

const whole = (v) => {
  if (typeof v !== "string" || !/^0x[0-9a-fA-F]+$/.test(v)) throw new Error("the chain service left something out");
  return Number(BigInt(v));
};
const padded = (address) => "0x" + address.slice(2).padStart(64, "0");
const unpadded = (word) => {
  if (typeof word !== "string" || !/^0x[0-9a-fA-F]{64}$/.test(word)) throw new Error("not an address word");
  return "0x" + word.slice(26).toLowerCase();
};
const decimal = (word) => {
  if (!/^0x[0-9a-fA-F]{0,64}$/.test(word)) throw new Error("not a number");
  return BigInt(word.length > 2 ? word : "0x0").toString();
};

/// What one log means for the watched addresses: address, kind, amount, other
const read = (l, who) => {
  const topics = Array.isArray(l.topics) ? l.topics.filter((t) => typeof t === "string") : [], data = typeof l.data === "string" ? l.data : "0x";
  if (!topics.length) return [];
  if (CONTRACT[topics[0]]) {
    const contract = String(l.address).toLowerCase();
    return who.has(contract) ? [[contract, CONTRACT[topics[0]], "", topics.length > 1 ? unpadded(topics.at(-1)) : ""]] : [];
  }
  if (topics.length < 3) return []; // not in the usual form
  const a = unpadded(topics[1]), b = unpadded(topics[2]);
  // With a fourth topic it is one unique item. Anyone can write a contract
  // with strange logs, so only one word is read.
  const amount = () => (topics.length === 4 ? "item" : decimal(data.slice(0, 66)));
  if (topics[0] === TRANSFER) return [[a, "sent", b], [b, "received", a]].filter(([own]) => who.has(own)).map(([own, kind, other]) => [own, kind, amount(), other]);
  if (!who.has(a)) return [];
  return topics[0] === APPROVAL_ALL ? [[a, "may spend all", decimal(data.slice(0, 66)) !== "0" ? "all" : "0", b]] : [[a, "may spend", amount(), b]];
};

/// Everything between two blocks that touches a watched address. All
/// addresses are asked for together: the questions do not grow with the chats.
const search = async (node, addresses, from, to) => {
  const who = new Set(addresses.map((w) => w.address)), range = { fromBlock: "0x" + from.toString(16), toBlock: "0x" + to.toString(16) };
  const logs = [];
  for (let i = 0; i < addresses.length; i += S.ASKED_TOGETHER) {
    const words = addresses.slice(i, i + S.ASKED_TOGETHER).map((w) => padded(w.address));
    logs.push(await node.ask("eth_getLogs", [{ ...range, topics: [[TRANSFER, APPROVAL, APPROVAL_ALL], words] }]));
    logs.push(await node.ask("eth_getLogs", [{ ...range, topics: [[TRANSFER], null, words] }]));
  }
  // The public service takes one contract at a time.
  for (const w of addresses) if (w.contract) logs.push(await node.ask("eth_getLogs", [{ ...range, address: w.address, topics: [Object.keys(CONTRACT)] }]));
  // By place in the chain, so that a log returned twice counts once.
  const unique = new Map();
  for (const list of logs) {
    if (!Array.isArray(list)) throw new Error("the chain service gave no list");
    for (const l of list) unique.set(`${whole(l.blockNumber)} ${whole(l.logIndex)}`, l);
  }
  const places = [...unique].map(([at, l]) => [at.split(" ").map(Number), l]).sort((x, y) => x[0][0] - y[0][0] || x[0][1] - y[0][1]);
  const found = [], same = new Map();
  for (const [[block], l] of places) {
    for (const [address, kind, amount, other] of read(l, who)) {
      const token = String(l.address).toLowerCase(), tx = l.transactionHash;
      if (!/^0x[0-9a-f]{40}$/.test(token) || typeof tx !== "string" || !/^0x[0-9a-fA-F]{64}$/.test(tx)) throw new Error("the chain service gave a wrong transaction");
      // The block is not part of the key: a transaction can move to another
      // block, and is still the same one.
      const base = `${address}:${tx}:${kind}:${token}:${other}:${amount}`;
      same.set(base, (same.get(base) ?? 0) + 1);
      found.push({ key: `${base}:${same.get(base)}`, address, kind, token, amount, other, block, tx });
    }
  }
  return found;
};

/// Not every contract has a ticker or places after the point. Only a refusal
/// means that; a broken connection is tried again at the next look.
const learn = async (d, found) => {
  const tokens = [...new Set(found.map((f) => f.token))], known = new Set((await d.shared.tokens(tokens)).map((t) => t.address));
  for (const token of tokens.filter((t) => !known.has(t))) {
    const ask = async (data) => {
      try { return String(await d.node.ask("eth_call", [{ to: token, data }, "latest"])); } catch (e) { if (e instanceof Refused) return ""; throw e; }
    };
    const name = symbol(await ask("0x95d89b41")) ?? "", word = await ask("0x313ce567");
    const places = /^0x[0-9a-fA-F]{1,64}$/.test(word) && BigInt(word) <= 30n ? Number(BigInt(word)) : null;
    await d.shared.learn(token, name, places);
  }
};

/// Looks at everything new. Interrupted at any point, the next look goes on
/// without telling anything twice.
export const scan = async (d) => {
  // Nobody watches anything: the chain is not asked.
  if (!await d.shared.any()) return null;
  const height = async (tag) => whole((await d.node.ask("eth_getBlockByNumber", [tag, false]))?.number);
  const final = await height("finalized"), latest = await height("latest");
  if (final > latest) throw new Error("the chain service contradicts itself; the next look tries again");
  const plan = await d.shared.start(latest, final, d.now(), S.EVENTS_KEPT);
  if (!plan) return null;
  const keys = [];
  let from = plan.from, width = WIDEST;
  while (from <= latest) {
    const to = Math.min(latest, from + width - 1);
    let found;
    try {
      found = await search(d.node, plan.addresses, from, to);
    } catch (e) {
      if (!(e instanceof Refused) || width <= NARROWEST) throw e;
      width = Math.max(NARROWEST, Math.floor(Math.min(width, to - from + 1) / 2));
      continue;
    }
    // Asking for the names of tokens can take long, so it comes first.
    await learn(d, found);
    await d.shared.save(found, Math.min(to, final), d.now());
    keys.push(...found.map((f) => f.key));
    from = to + 1;
  }
  // Everything new was read again above.
  await d.shared.settle(final, keys);
  return { latest, final, found: keys.length };
};

/// Sends the waiting alerts, one message for each chat. Many chats can watch
/// one wallet; each message waits for its turn by Telegram's limits.
export const deliver = async (d) => {
  const until = d.now() + S.DELIVER_LONGEST;
  let sent = 0;
  for (let after = -9e15; d.now() < until;) {
    const chats = await d.shared.claim(d.now(), S.CHATS_AT_ONCE, after, S.ALERT_LINES);
    if (!chats.length) break;
    for (const c of chats) {
      after = c.chat;
      let outcome = "sent";
      try {
        if (c.rows.length) { await d.send(c.chat, alert(c), { group: c.group }); sent++; }
      } catch (e) {
        // Only when Telegram itself said no is it known that nothing arrived.
        outcome = e?.gone ? "gone" : e?.refused ? "again" : "unknown";
        d.log?.(`an alert was not sent: ${outcome}`);
      }
      await d.shared.done(c.chat, c.at, outcome, S.SEND_TRIES);
    }
  }
  return sent;
};

/// One run of the clock
export const tick = async (d) => {
  let looked = null;
  try { looked = await scan(d); } catch (e) { d.log?.(`the chain was not read: ${e instanceof Refused ? "refused" : e instanceof Error ? e.name : "error"}`); }
  // What waits from an earlier look goes out also when this look failed.
  return { looked, sent: await deliver(d) };
};

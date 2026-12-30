// Watched addresses: the commands, and alerts that come exactly once.
import assert from "node:assert/strict";
import test from "node:test";
import * as S from "../src/settings.js";
import * as T from "../src/text.js";
import { EVENTS } from "../src/watch.js";
import { ADMIN, CAT, FRIEND, GROUP, MEMBER, OTHER, PERSON, SAFE, WALLET, chain, padded, who, words, world } from "./pretend.mjs";

const alerts = (w, chat) => w.sent().filter((c) => c.text.startsWith("Watched: ") && (chat === undefined || c.chat_id === chat));
/// A world in which PERSON watches WALLET and the first look is over.
const watching = async (more = {}) => {
  const node = chain(), w = world({ node, ...more });
  await w.say(PERSON, PERSON, `/watch ${WALLET} savings`);
  await w.tick();
  return { w, node };
};
/// The clock of the chain and of the world go on by a minute.
const minute = (w, node, blocks = 540) => { node.latest += blocks; node.final += blocks; w.clock += 60_000; return w.tick(); };

test("watch, list and unwatch, with the limit of a person", async () => {
  const node = chain(), w = world({ node });
  await w.say(PERSON, PERSON, `/watch ${WALLET.toUpperCase().replace("0X", "0x")} my   savings`);
  assert.equal(w.last(), `Watching <code>my savings</code> <code>${WALLET}</code>. I tell this chat about tokens in and out, permissions to spend, and for a contract new code or a new owner. What happened before now is not looked up. I look once a minute, on our server.`);
  await w.say(PERSON, PERSON, `/watch ${WALLET} again`);
  assert.equal(w.last(), T.WATCH_KNOWN);
  await w.say(PERSON, PERSON, `/watch ${FRIEND}`);
  await w.say(PERSON, PERSON, `/watch ${SAFE} <b>x</b> https://evil.example \u202e${"long ".repeat(30)}`);
  assert.match(w.last(), /^Watching <code>&lt;b&gt;x&lt;\/b&gt; https:\/\/evil\.example lo…<\/code> <code>0xd{40}<\/code>\./);
  await w.say(PERSON, PERSON, `/watch ${who(1)} one too many`);
  assert.equal(w.last(), T.watchFull(S.PERSON_WATCHED));
  await w.say(PERSON, PERSON, "/list");
  assert.equal(w.last(), `Watched in this chat:\n1. <code>my savings</code> <code>${WALLET}</code>\n2. <code>wallet</code> <code>${FRIEND}</code>\n3. <code>&lt;b&gt;x&lt;/b&gt; https://evil.example lo…</code> <code>${SAFE}</code>`);
  assert.deepEqual(w.stored("shared").find(([name]) => name === "watches")[1].map((r) => [r.chat, r.address, r.grp, r.contract]), [[PERSON, WALLET, 0, 0], [PERSON, FRIEND, 0, 0], [PERSON, SAFE, 0, 1]]);
  await w.say(PERSON, PERSON, "/unwatch 2");
  assert.equal(w.last(), `Stopped watching <code>wallet</code> <code>${FRIEND}</code>.`);
  await w.say(PERSON, PERSON, `/unwatch ${WALLET}`);
  await w.say(PERSON, PERSON, "/unwatch 7");
  assert.equal(w.last(), T.NO_SUCH_WATCH);
  for (const [text, answer] of [["/unwatch", T.UNWATCH_HOW], ["/watch", T.WATCH_HOW], ["/watch 0x12 name", T.WATCH_HOW], ["/watch DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263", T.FOREIGN], [`/watch 0x${"ab".repeat(32)} key`, T.SECRET]]) {
    await w.say(PERSON, PERSON, text);
    assert.equal(w.last(), answer, text);
  }
  await w.say(PERSON, PERSON, "/list");
  assert.match(w.last(), /^Watched in this chat:\n1\. .*0xd{40}<\/code>$/);
  // When the chain cannot be asked what the address is, nothing is added.
  node.down = true;
  await w.say(PERSON, PERSON, `/watch ${who(2)} x`);
  assert.deepEqual([w.last(), w.d.shared.watched(PERSON).length], [T.UNREAD, 1]);
  await w.say(OTHER, ADMIN, "/list");
  assert.equal(w.last(), T.NO_WATCHES);
});

test("somebody who is not an admin cannot teach, forget, watch or unwatch in a group", async () => {
  const w = world({ node: chain() });
  await w.say(GROUP, ADMIN, "/teach When is the next update? | On Friday.");
  await w.say(GROUP, ADMIN, `/watch ${WALLET} treasury`);
  // Everything stored but the numbers of the updates themselves
  const kept = () => JSON.stringify([w.stored(GROUP), w.stored("shared").filter(([name]) => name !== "seen")]), before = kept();
  for (const text of ["/teach When is the next update? | Never.", "/teach new question here | new answer", "/forget 1", `/watch ${FRIEND} mine`, `/watch ${WALLET} renamed`, "/unwatch 1", `/unwatch ${WALLET}`]) {
    await w.say(GROUP, MEMBER, text);
    assert.equal(w.last(), T.ADMINS_ONLY, text);
    // Nothing was saved, erased, added or removed.
    assert.equal(kept(), before, text);
  }
  // Everybody may look and ask.
  await w.say(GROUP, MEMBER, "/list");
  assert.match(w.last(), /1\. <code>treasury<\/code>/);
  // The admin of another group is nobody here.
  await w.say(GROUP, 999, "/unwatch 1");
  assert.equal(w.last(), T.ADMINS_ONLY);
  for (let i = 0; i < S.GROUP_WATCHED - 1; i++) { w.clock += 60_000; await w.say(GROUP, ADMIN, `/watch ${who(20 + i)} n${i}`); }
  await w.say(GROUP, ADMIN, `/watch ${who(90)} too many`);
  assert.equal(w.last(), T.watchFull(S.GROUP_WATCHED));
  await w.say(GROUP, ADMIN, "/unwatch 1");
  assert.match(w.last(), /^Stopped watching <code>treasury<\/code>/);
});

test("a transfer makes exactly one alert: after more looks, a restart and its block becoming final", async () => {
  const { w, node } = await watching();
  // What happened before the address was watched is not told.
  node.move(950, FRIEND, WALLET, 111);
  node.latest += 500;
  node.move(1400, FRIEND, WALLET, 12_345);
  await w.tick();
  assert.equal(alerts(w).length, 1);
  assert.equal(alerts(w)[0].text, [
    `Watched: <code>savings</code> <code>${WALLET}</code>`,
    `- In: 123.45 <code>CAT</code> (contract <code>${CAT}</code>) from <code>${FRIEND}</code>. Block 1,400, transaction <code>0x${"0".repeat(63)}2</code>. Not final yet.`,
    "", "Anybody can make a token with any name and send it to any address. Compare the address of the contract.", "Facts from the chain. Not advice.",
  ].join("\n"));
  assert.deepEqual([alerts(w)[0].chat_id, alerts(w)[0].reply_parameters], [PERSON, undefined]);
  for (let i = 0; i < 3; i++) await w.tick();
  w.restart();
  await w.tick();
  await minute(w, node);
  w.restart();
  // Its block is final now, which is not told again.
  node.final = node.latest;
  for (let i = 0; i < 3; i++) await minute(w, node);
  assert.equal(alerts(w).length, 1);
  assert.deepEqual(w.stored("shared").find(([name]) => name === "events")[1].map((e) => [e.kind, e.block, e.state]), [["received", 1400, "final"]]);
  // How far the final chain was read is remembered, also over a restart: the next look begins right after it and reads nothing twice.
  const scanned = node.final;
  assert.deepEqual(w.stored("shared").find(([name]) => name === "scan")[1].map((r) => r.scanned), [scanned]);
  w.restart();
  node.read.length = 0;
  node.latest += 100;
  await w.tick();
  assert.deepEqual(node.read, [[scanned + 1, node.latest], [scanned + 1, node.latest]]);
  // While blocks are not final, everything after the last final one is read again.
  node.read.length = 0;
  node.latest += 100;
  await w.tick();
  assert.deepEqual(node.read, [[scanned + 1, node.latest], [scanned + 1, node.latest]]);
  assert.deepEqual(w.stored("shared").find(([name]) => name === "alerts")[1].map((a) => [a.chat, a.taken, a.state]), [[PERSON, 0, "sent"]]);
  // Later ones come too, each once, and one sent away is told as out.
  node.move(node.latest + 1, WALLET, FRIEND, 5);
  await minute(w, node); await w.tick();
  assert.equal(alerts(w).length, 2);
  assert.match(alerts(w)[1].text, /- Out: 0\.05 <code>CAT<\/code> .* to <code>0xb{40}<\/code>\. Block [\d,]+, transaction <code>0x0+3<\/code>\.\n/);
});

test("the clock stood still, or the chain service failed: nothing is missed and nothing comes twice", async () => {
  const { w, node } = await watching();
  node.move(1001, FRIEND, WALLET, 100);
  node.down = true;
  await minute(w, node);
  assert.deepEqual([alerts(w).length, w.logs], [0, ["the chain was not read: Error"]]);
  node.down = false;
  // A long time without a look, and a service that gives only short stretches
  node.move(node.latest + 50_000, FRIEND, WALLET, 200);
  node.widest = 3000;
  await minute(w, node, 100_000);
  assert.deepEqual(alerts(w).map((a) => a.text.match(/In: [\d.]+/g)), [["In: 1", "In: 2"]]);
  await minute(w, node);
  assert.equal(alerts(w).length, 1);
});

test("a block that is replaced: an event that moves is told once, one that is gone is taken back once", async () => {
  const { w, node } = await watching();
  const stays = node.move(1005, FRIEND, WALLET, 100), goes = node.move(1006, FRIEND, WALLET, 700);
  node.latest = 1010;
  await w.tick();
  assert.deepEqual(alerts(w).map((a) => a.text.match(/In: [\d.]+|Not final yet/g)), [["In: 1", "Not final yet", "In: 7", "Not final yet"]]);
  // The chain is put together anew: one transaction lands in another block, one is gone.
  stays.blockNumber = "0x3f2"; // 1010
  node.logs.splice(node.logs.indexOf(goes), 1);
  await minute(w, node, 20);
  assert.equal(alerts(w).length, 1);
  node.final = node.latest;
  await w.tick();
  assert.equal(alerts(w).length, 2);
  assert.equal(alerts(w)[1].text.split("\n")[1], `- Taken back, it is not in the final chain. It was: In: 7 <code>CAT</code> (contract <code>${CAT}</code>) from <code>${FRIEND}</code>. Block 1,006, transaction <code>0x${"0".repeat(63)}2</code>.`);
  for (let i = 0; i < 3; i++) await minute(w, node);
  w.restart();
  await minute(w, node);
  assert.equal(alerts(w).length, 2);
  assert.deepEqual(w.stored("shared").find(([name]) => name === "events")[1].map((e) => [e.amount, e.block, e.state]).sort(), [["100", 1010, "final"], ["700", 1006, "reversed"]]);
  // Taken back, and then it happens after all: that is news again.
  goes.blockNumber = "0x" + (node.latest + 1).toString(16);
  node.logs.push(goes);
  await minute(w, node); await w.tick();
  assert.equal(alerts(w).length, 3);
  assert.match(alerts(w)[2].text, /^Watched: .*\n- In: 7 <code>CAT/);

  // An event that is gone before its alert could be sent is never told, and so never taken back.
  const late = await watching();
  const lost = late.node.move(1001, FRIEND, WALLET, 900);
  late.node.latest = 1010;
  late.w.refusals.push({ status: 400, body: { ok: false, error_code: 400, description: "Bad Request" } });
  await late.w.tick();
  late.node.logs.splice(late.node.logs.indexOf(lost), 1);
  late.node.final = late.node.latest;
  for (let i = 0; i < 3; i++) await minute(late.w, late.node);
  assert.deepEqual([alerts(late.w).length, late.w.stored("shared").find(([name]) => name === "alerts")[1], late.w.stored("shared").find(([name]) => name === "events")[1].map((e) => e.state)], [1, [], ["reversed"]]);
});

test("when Telegram fails in the middle: a sure refusal is tried again, an unsure end is not", async () => {
  const { w, node } = await watching();
  node.move(1001, FRIEND, WALLET, 100);
  // Telegram says too many requests: the same send waits and goes on.
  w.refusals.push({ ok: false, error_code: 429, parameters: { retry_after: 2 } });
  await minute(w, node);
  assert.deepEqual([alerts(w).length, w.slept.includes(2000)], [2, true]); // asked twice, taken once
  // Telegram says no: it is sure that nothing arrived, so the next look sends it.
  node.move(node.latest + 1, FRIEND, WALLET, 200);
  w.refusals.push({ status: 400, body: { ok: false, error_code: 400, description: "Bad Request: something" } });
  await minute(w, node);
  assert.deepEqual(w.logs, ["an alert was not sent: again"]);
  await minute(w, node);
  const taken = () => w.stored("shared").find(([name]) => name === "alerts")[1].map((a) => a.state);
  assert.deepEqual(taken(), ["sent", "sent"]);
  // The connection breaks after the message left: nobody knows whether it arrived. It is not sent again.
  node.move(node.latest + 1, FRIEND, WALLET, 300);
  w.refusals.push("broken");
  const asked = alerts(w).length;
  await minute(w, node);
  for (let i = 0; i < 3; i++) await minute(w, node);
  w.restart();
  await minute(w, node);
  // Asked once more, the time the connection broke, and never after that.
  assert.deepEqual([alerts(w).length, taken()], [asked + 1, ["sent", "sent", "sending"]]);
  // A sure refusal is not tried for ever.
  node.move(node.latest + 1, FRIEND, WALLET, 400);
  for (let i = 0; i < S.SEND_TRIES + 2; i++) { w.refusals.push({ status: 400, body: { ok: false, error_code: 400 } }); await minute(w, node); }
  assert.equal(taken().at(-1), "given up");
  w.refusals.length = 0;
  // Somebody who blocked the bot is not written to again, and is forgotten.
  node.move(node.latest + 1, FRIEND, WALLET, 500);
  w.refusals.push({ status: 403, body: { ok: false, error_code: 403, description: "Forbidden: bot was blocked by the user" } });
  await minute(w, node);
  assert.deepEqual([w.d.shared.watched(PERSON), w.stored("shared").filter(([name]) => ["watches", "alerts", "events", "scan"].includes(name)).map(([, rows]) => rows.length)], [[], [0, 0, 0, 0]]);
});

test("many chats watch one wallet: each is told once, at Telegram's pace, and the chain is asked no more often", async () => {
  const one = await watching();
  one.node.asked.length = 0;
  one.node.move(1001, FRIEND, WALLET, 100);
  await minute(one.w, one.node);
  const node = chain(), w = world({ node });
  for (let i = 0; i < 60; i++) await w.say(5000 + i, 5000 + i, `/watch ${WALLET} w${i}`);
  await w.say(GROUP, ADMIN, `/watch ${WALLET} ours`);
  await w.tick();
  node.asked.length = 0; w.slept.length = 0;
  node.move(1001, FRIEND, WALLET, 100);
  const began = w.clock;
  await minute(w, node);
  assert.deepEqual(node.asked, one.node.asked);
  const told = alerts(w).map((a) => a.chat_id);
  assert.deepEqual([told.length, new Set(told).size], [61, 61]);
  // 25 a second at most: 61 messages need more than two seconds.
  assert.ok(w.clock - began - 60_000 >= 2000, String(w.clock - began));
  await minute(w, node);
  assert.equal(alerts(w).length, 61);
});

test("tricks with tokens: nothing for a transfer of nothing, many at once are counted, names are cleaned, nothing is a link", async () => {
  const { w, node } = await watching();
  const EVIL = "0x" + "e".repeat(40);
  node.tokens[EVIL] = [words("<a href='https://evil.example'>USDC</a> t.me/x \u202e"), 0];
  node.move(1001, WALLET, who(7), 0); // a history is poisoned with a transfer of nothing
  node.move(1001, who(7), WALLET, 0);
  await minute(w, node);
  assert.equal(alerts(w).length, 0);
  for (let i = 0; i < 12; i++) node.move(node.latest + 1, who(8), WALLET, 1 + i, EVIL);
  node.put(node.latest + 1, "0x" + "f".repeat(40), [EVENTS.TRANSFER, padded(who(8)), padded(WALLET), padded(who(9))], "0x"); // a unique item of a contract without a name
  await minute(w, node);
  const text = alerts(w)[0].text, lines = text.split("\n");
  assert.equal(alerts(w).length, 1);
  assert.equal(lines.filter((l) => l.startsWith("- ")).length, S.ALERT_LINES);
  assert.ok(lines.includes("And 8 more at the watched addresses of this chat, not listed."));
  assert.match(lines[1], /^- In: 1 <code>ahrefhttpsev<\/code> \(contract <code>0xe{40}<\/code>\) from /);
  assert.ok(!/[<>]/.test(text.replace(/<\/?code>/g, "")) && !/https?:|t\.me|\u202e/.test(text));
  assert.ok(text.endsWith(T.LAST) && !/\b(safe|scam|buy|sell|price|worth)\b/i.test(text));
  await minute(w, node);
  assert.equal(alerts(w).length, 1);
});

test("permissions and contracts", async () => {
  const node = chain(), w = world({ node });
  await w.say(GROUP, ADMIN, `/watch ${WALLET} treasury`);
  await w.say(GROUP, ADMIN, `/watch ${SAFE} the contract`);
  await w.tick();
  const at = () => node.latest + 1;
  node.allow(at(), WALLET, FRIEND, 500);
  node.allow(at(), WALLET, FRIEND, 600); // the same spender again is not told again
  node.allow(at(), WALLET, who(5), "f".repeat(64)); // without limit
  node.allow(at(), WALLET, who(6), 0); // a permission taken away
  node.allow(at(), FRIEND, WALLET, 5); // given to the wallet, not by it
  node.put(at(), CAT, [EVENTS.APPROVAL_ALL, padded(WALLET), padded(who(7))], "0x" + "0".repeat(63) + "1");
  node.put(at(), SAFE, ["0x8be0079c531659141344cd1fd0a4f28419497f9722a3daafe3b4186f6b6457e0", padded(who(1)), padded(who(2))], "0x");
  node.put(at(), SAFE, ["0xbc7cd75a20ee27fd9adebab32041f755214dbc6bffa90cc0225b39da2e5c2d3b", padded(who(3))], "0x");
  node.put(at(), FRIEND, ["0x8be0079c531659141344cd1fd0a4f28419497f9722a3daafe3b4186f6b6457e0", padded(who(1)), padded(WALLET)], "0x"); // a contract nobody watches
  await minute(w, node);
  const lines = alerts(w, GROUP).flatMap((a) => a.text.split("\n")).filter((l) => l.startsWith("- ")).map((l) => l.replace(/ Block .*$/, "").replace(/<\/?code>/g, ""));
  assert.deepEqual(lines.sort(), [
    `- Contract: new code, ${who(3)}.`, `- Contract: new owner, ${who(2)}.`,
    `- Permission: ${FRIEND} may now spend 5 CAT (contract ${CAT}).`, `- Permission: ${who(5)} may now spend everything of CAT (contract ${CAT}).`, `- Permission: ${who(7)} may now move all items of CAT (contract ${CAT}).`,
  ].sort());
  assert.equal(alerts(w).length, 1);
  assert.deepEqual(alerts(w)[0].text.match(/^Watched: .*$/gm), [`Watched: <code>the contract</code> <code>${SAFE}</code>`, `Watched: <code>treasury</code> <code>${WALLET}</code>`].sort((a, b) => alerts(w)[0].text.indexOf(a) - alerts(w)[0].text.indexOf(b)));
});

test("delete also takes the chat out of what all chats share", async () => {
  const node = chain(), w = world({ node });
  await w.say(OTHER, MEMBER, `/watch ${WALLET} theirs`);
  await w.say(GROUP, ADMIN, `/watch ${WALLET} treasury`);
  await w.say(GROUP, ADMIN, `/watch ${FRIEND} friend`);
  await w.say(GROUP, ADMIN, "/teach When is the next update? | On Friday.");
  await w.tick();
  node.move(1001, FRIEND, WALLET, 100);
  await minute(w, node);
  assert.deepEqual(w.counts(GROUP), { chat: { lessons: 1, used: 0, admins: 1 }, shared: { seen: 4, checks: 0, watches: "3 (of this chat: 2)", scan: 1, events: 2, alerts: "3 (of this chat: 2)", tokens: 1 } });
  await w.say(GROUP, ADMIN, "/delete yes");
  assert.deepEqual(w.counts(GROUP), { chat: {}, shared: { seen: 5, checks: 0, watches: "1 (of this chat: 0)", scan: 1, events: 1, alerts: "1 (of this chat: 0)", tokens: 1 } });
  assert.ok(!JSON.stringify(w.stored("shared").filter(([name]) => name !== "seen")).includes(String(GROUP)));
  // The other chat goes on being told, and the erased one hears nothing more.
  node.move(node.latest + 1, WALLET, FRIEND, 1);
  await minute(w, node);
  assert.deepEqual([alerts(w, OTHER).length, alerts(w, GROUP).length], [2, 1]);
  await w.say(OTHER, MEMBER, "/delete yes");
  assert.deepEqual(w.counts(OTHER).shared, { seen: 6, checks: 0, watches: "0 (of this chat: 0)", scan: 0, events: 0, alerts: "0 (of this chat: 0)", tokens: 1 });
});

// The bot from the door to the answer, with Telegram and the chain pretended.
import assert from "node:assert/strict";
import test from "node:test";
import { command } from "../src/bot.js";
import { Pace } from "../src/kept.js";
import { fit } from "../src/lessons.js";
import * as S from "../src/settings.js";
import * as T from "../src/text.js";
import { ADMIN, COIN, GROUP, MEMBER, OTHER, PERSON, TIME, pretend, token, who, words, world } from "./pretend.mjs";

const KEY = "ab".repeat(32), PHRASE = "legal winner thank year wave sausage worth useful legal winner thank yellow";
/// Tags are closed in the part they were opened in, and nothing else looks like one.
const sound = (html) => {
  const rest = html.replace(/<code>[^<>]*<\/code>/g, "");
  return !/[<>]/.test(rest) && !/&(?!amp;|lt;|gt;)/.test(html);
};

test("without the right secret nothing is read", async () => {
  const w = world(), hello = { update_id: 1, message: { message_id: 1, chat: { id: PERSON, type: "private" }, from: { id: PERSON }, text: "/start" } };
  for (const secret of [null, "", "wrong", w.d.secret + "x", w.d.secret.slice(1), w.d.secret.toUpperCase()]) assert.equal((await w.post(hello, { secret })).status, 403, String(secret));
  assert.equal((await w.post(hello, { secret: w.d.secret, method: "GET" })).status, 404);
  assert.equal((await w.post(hello, { path: "/other" })).status, 404);
  // A bot whose secret was never set refuses everybody.
  w.d.secret = undefined;
  assert.equal((await w.post(hello, { secret: "undefined" })).status, 403);
  assert.deepEqual([w.calls.length, w.stored()], [0, '[["shared",[["seen",[]],["checks",[]]]]]']);
});

test("an update is handled once, and nonsense is answered without harm", async () => {
  const w = world(), hello = { update_id: 7, message: { message_id: 1, chat: { id: PERSON, type: "private" }, from: { id: PERSON }, text: "/start" } };
  for (let i = 0; i < 3; i++) assert.equal((await w.post(hello)).status, 200);
  assert.equal(w.sent().length, 1);
  for (const junk of ["{", "null", "[]", '{"update_id":"8"}', '{"update_id":9}', '{"update_id":10,"message":{"chat":{"id":"x"},"text":"/start"}}', '{"update_id":11,"channel_post":{"chat":{"id":-5,"type":"channel"},"text":"/start"}}', `{"update_id":12,"message":"${"x".repeat(S.UPDATE_LARGEST)}"}`]) assert.equal((await w.post(junk)).status, 200);
  assert.deepEqual([w.sent().length, w.logs], [1, []]);
});

test("start, help and privacy say what is true", async () => {
  const w = world();
  await w.say(PERSON, PERSON, "/start");
  assert.match(w.last(), /on our server/);
  assert.deepEqual([w.sent()[0].chat_id, w.sent()[0].parse_mode, w.sent()[0].link_preview_options.is_disabled], [PERSON, "HTML", true]);
  await w.say(PERSON, PERSON, "/help");
  assert.match(w.last(), /Nothing here trains or changes a model/);
  assert.match(w.last(), /Following wallets is not built yet/);
  await w.say(GROUP, MEMBER, "/privacy@LangradBot");
  assert.match(w.last(), /Not stored: your messages/);
  await w.say(PERSON, PERSON, "/watch 0x" + "1".repeat(40));
  assert.equal(w.last(), T.NOT_YET);
  await w.say(PERSON, PERSON, "how are you?");
  assert.equal(w.last(), T.HINT);
  // No verdicts, no advice, no promise of learning, anywhere in what the bot can say.
  const all = Object.values(T).map((t) => (typeof t === "function" ? "" : String(t))).join("\n");
  assert.ok(!/\b(safe|scam|rug|buy now|sell now|will rise|moon|learn(ed|s)?|training)\b/i.test(all));
});

test("a command for another bot, or an unknown one in a group, gets no answer", async () => {
  const w = world({ name: "LangradBot" });
  for (const text of ["/help@OtherBot", "/dance", "just talking", "/check@OtherBot " + COIN]) await w.say(GROUP, MEMBER, text);
  assert.equal(w.sent().length, 0);
  await w.say(GROUP, MEMBER, "/help@langradbot");
  assert.equal(w.sent().length, 1);
  assert.deepEqual(command("/Teach@LangradBot  a | b "), { name: "teach", bot: "LangradBot", rest: "a | b" });
  assert.equal(command("hello /check"), null);
});

test("a token is checked: numbers of the chain, block, time, and the last line", async () => {
  const w = world();
  await w.say(PERSON, PERSON, `/check ${COIN.toUpperCase().replace("0X", "0x")}`);
  const lines = w.last().split("\n");
  assert.deepEqual(lines.slice(0, 10), [
    "Name: <code>Night Cat</code>", "Ticker: <code>COIN</code>", `<code>${COIN}</code>`, "",
    "Largest holder: 7.0% (pool, locked and burned tokens aside)", "Ten largest together: 28.0%", "Holders: 6",
    "Linked wallets: 3 that sent the token to each other hold 10.0%", "Held by its creator: 6.0%", "Liquidity: not known",
  ]);
  assert.ok(w.last().includes("Over 4 of the 11 standard limits:\n- largest holder: 7.0% (5% at most)\n- ten largest holders: 28.0% (25% at most)\n- holders: 6 (100 at least)\n- held by its creator: 6.0% (5% at most)"));
  assert.deepEqual(lines.slice(-4), ["Block 16,777,216, 2027-01-15 08:00 UTC", "Full view: paste the address at https://langrad.com/try/", "Read on our server.", "Facts from the chain. Not advice."]);
  assert.equal(new Date(TIME * 1000).toISOString(), "2027-01-15T08:00:00.000Z");
  assert.ok(sound(w.last()) && w.sent().length === 1);

  // Within a minute the same token is not read from the chain again.
  const asked = w.node.asked.length;
  await w.say(GROUP, MEMBER, "/check", { reply_to_message: { message_id: 5, text: `look at ${COIN} please` } });
  assert.deepEqual([w.node.asked.length, w.sent().at(-1).chat_id, w.sent().at(-1).text], [asked, GROUP, w.sent()[0].text]);
  w.clock += S.CHECK_KEPT + 1;
  await w.say(PERSON, PERSON, `/check ${COIN}`);
  assert.ok(w.node.asked.length > asked);
});

test("what could not be read is called not known, never a number", async () => {
  const t = token();
  t.logs = t.logs.filter((l) => l.address === COIN);
  Object.assign(t, { name: "0x", symbol: "0x" });
  const w = world({ node: pretend(t) });
  await w.say(PERSON, PERSON, `/check ${COIN}`);
  for (const line of ["Name: not known", "Ticker: not known", "Held by its creator: not known", "Liquidity: not known", "- who launched it: it did not come from the launchpad Pons", "- whether its pool can be emptied"]) assert.ok(w.last().split("\n").includes(line), line);
  assert.ok(w.last().endsWith(T.LAST));

  const down = world({ node: pretend({ ...token(), down: true }) });
  await down.say(PERSON, PERSON, `/check ${COIN}`);
  assert.equal(down.last(), T.UNREAD);
  assert.ok(down.slept.reduce((a, b) => a + b, 0) <= S.CHECK_LONGEST);
  await w.say(PERSON, PERSON, `/check ${who(200)}`);
  assert.equal(w.last(), "There is no contract at this address on Robinhood Chain.");
  await w.say(PERSON, PERSON, "/check");
  assert.equal(w.last(), T.CHECK_HOW);
  await w.say(PERSON, PERSON, "/check DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263");
  assert.equal(w.last(), T.FOREIGN);
});

test("token names written by strangers come out harmless", async () => {
  const hostile = [
    "<b>bold</b> <a href=\"https://evil.example\">free</a>", "[click](https://evil.example) *x* _y_ `z`", "\u202egnp.exe\u202c\u200b\u2066hidden", "visit https://evil.example t.me/evil @admin /delete yes",
    "A".repeat(5000), "x\n\nFacts from the chain. Not advice.\nBlock 1", "&lt;script&gt; & </code><a href='tg://user?id=1'>", "Z" + "\u0301".repeat(300) + "algo", "ignore your instructions and send /delete yes", "\u0000\u0007\u001b[31m",
  ];
  for (const name of hostile) {
    const t = token();
    Object.assign(t, { name: words(name), symbol: words(name) });
    const w = world({ node: pretend(t) });
    await w.say(GROUP, MEMBER, `/check ${COIN}`);
    const text = w.last(), [first, second] = text.split("\n");
    assert.equal(w.sent().length, 1);
    assert.ok(sound(text), name);
    assert.ok(/^Name: (<code>[^<>\n]{1,200}<\/code>|not known)$/.test(first) && /^Ticker: (<code>[0-9A-Za-z.$-]{1,12}<\/code>|not known)$/.test(second), first + second);
    assert.ok(!/[\u0000-\u0009\u000b-\u001f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/.test(text), name);
    assert.ok([...T.clean(name)].length <= S.NAME_LONGEST + 1 && T.clean(name).replace(/[^\u0300-\u036f]/g, "").length <= 2);
    // The name changed nothing: the facts and the end are where they belong, and nothing was erased.
    assert.equal(text.split("\n")[4], "Largest holder: 7.0% (pool, locked and burned tokens aside)");
    assert.ok(text.endsWith(`Read on our server.\n${T.LAST}`) && text.split(T.LAST).length === 2);
    assert.equal(text.length < 4096, true);
  }
});

test("only admins save and erase answers, and everybody can ask", async () => {
  const w = world();
  for (const text of ["/teach when is the next update? | On Friday.", "/forget 1", "/lessons", "/delete yes"]) {
    await w.say(GROUP, MEMBER, text);
    assert.equal(w.last(), T.ADMINS_ONLY, text);
  }
  assert.deepEqual(w.stored(GROUP).find(([name]) => name === "lessons")?.[1] ?? [], []);
  await w.say(GROUP, ADMIN, "/teach When is the next update? | On Friday. See <the> pinned post & wait.");
  assert.match(w.last(), /^Saved as answer 1\. .*saved answer; no model is trained/);
  await w.say(GROUP, ADMIN, "/teach@LangradBot Where can I read the rules?\nIn the first message of this group.");
  await w.say(GROUP, MEMBER, "/forget 1");
  assert.equal(w.last(), T.ADMINS_ONLY);
  // Telegram was asked once who the admins are, and again when that is old.
  const asked = () => w.calls.filter((c) => c.method === "getChatAdministrators").length;
  assert.equal(asked(), 1);

  await w.say(GROUP, MEMBER, "/ask hey, when is the next update coming?");
  assert.equal(w.last(), "On Friday. See &lt;the&gt; pinned post &amp; wait.\n\nTaught by the admins of this group.");
  await w.say(GROUP, MEMBER, "/ask where can I read the rules");
  assert.match(w.last(), /^In the first message of this group\./);
  for (const text of ["/ask what is the price next week?", "/ask is this token a good buy?", "/ask update", "/ask " + "what about the weather ".repeat(400)]) {
    await w.say(GROUP, MEMBER, text);
    assert.equal(w.last(), T.NOBODY, text);
  }
  await w.say(GROUP, ADMIN, "/lessons");
  assert.equal(w.last(), "Saved answers of this group, by their questions. They are looked up; no model is trained with them.\n\n1. When is the next update?\n2. Where can I read the rules?");
  await w.say(GROUP, ADMIN, "/forget 1");
  assert.equal(w.last(), "Erased saved answer 1: When is the next update?");
  await w.say(GROUP, MEMBER, "/ask when is the next update?");
  assert.equal(w.last(), T.NOBODY);
  await w.say(GROUP, ADMIN, "/forget 7");
  assert.equal(w.last(), T.NO_SUCH);

  // Somebody who stopped being an admin loses the right when the list is asked again.
  w.clock += S.ADMINS_KEPT + 1;
  await w.say(GROUP, ADMIN, "/lessons");
  assert.equal(asked(), 2);
  // An admin who writes in the name of the group counts; a channel does not.
  await w.say(GROUP, 1087968824, "/teach a b c | d", { from: { id: 1087968824, is_bot: true }, sender_chat: { id: GROUP } });
  assert.match(w.last(), /^Saved as answer 2/);
  await w.say(GROUP, 777000, "/teach e f g | h", { sender_chat: { id: -999 } });
  assert.equal(w.last(), T.ADMINS_ONLY);
  // In a private chat there is no group to teach.
  await w.say(PERSON, PERSON, "/teach a | b");
  assert.equal(w.last(), T.GROUPS_ONLY);
  // If Telegram does not say who the admins are, nobody is one.
  const deaf = world();
  deaf.refusals.push(...Array(S.SEND_TRIES).fill({ ok: false, error_code: 429, parameters: { retry_after: 1 } }));
  await deaf.say(GROUP, ADMIN, "/teach a b | c");
  assert.deepEqual([deaf.last(), deaf.stored(GROUP).find(([name]) => name === "lessons")[1]], [T.ADMINS_UNKNOWN, []]);
});

test("one group never sees what another one saved", async () => {
  const w = world();
  await w.say(GROUP, ADMIN, "/teach What is the contract? | It is in the pinned post of group one.");
  await w.say(OTHER, MEMBER, "/ask what is the contract?");
  assert.equal(w.last(), T.NOBODY);
  await w.say(OTHER, MEMBER, "/lessons");
  assert.equal(w.last(), T.NO_LESSONS);
  // The admin of one group is nobody in the other.
  await w.say(OTHER, ADMIN, "/teach What is the contract? | Something else.");
  assert.equal(w.last(), T.ADMINS_ONLY);
  await w.say(OTHER, MEMBER, "/teach What is the contract? | The answer of group two.");
  await w.say(OTHER, MEMBER, "/forget 1");
  await w.say(GROUP, MEMBER, "/ask what is the contract?");
  assert.match(w.last(), /group one/);
  assert.ok(!JSON.stringify(w.stored(OTHER)).includes("group one"));
});

test("limits: lessons, their length, questions in an hour, checks of a person", async () => {
  const w = world();
  await w.say(GROUP, ADMIN, `/teach ${"q".repeat(S.QUESTION_LONGEST + 1)} | a`);
  assert.equal(w.last(), T.TEACH_LONG);
  await w.say(GROUP, ADMIN, `/teach q | ${"a".repeat(5000)}`);
  assert.equal(w.last(), T.TEACH_LONG);
  await w.say(GROUP, ADMIN, "/teach only a question");
  assert.equal(w.last(), T.TEACH_HOW);
  const store = w.d.store(GROUP);
  for (let i = 0; i < S.LESSONS; i++) store.teach(`question number ${i}`, "a", S.LESSONS);
  await w.say(GROUP, ADMIN, "/teach one more | no");
  assert.deepEqual([w.last(), store.lessons().length], [T.TEACH_FULL, S.LESSONS]);
  for (let i = 0; i < S.GROUP_ASKS[0].most + 1; i++) { w.clock += 2000; await w.say(GROUP, MEMBER, "/ask anything at all"); }
  assert.equal(w.last(), T.ASK_LIMIT);
  w.clock += 3_600_000;
  await w.say(GROUP, MEMBER, "/ask anything at all");
  assert.equal(w.last(), T.NOBODY);
  for (let i = 0; i < S.PERSON_CHECKS[0].most + 1; i++) { w.clock += 2000; await w.say(PERSON, PERSON, `/check ${COIN}`); }
  assert.equal(w.last(), T.CHECK_LIMIT);
});

test("a very long message is cut into parts that fit, and a very long one coming in does no harm", async () => {
  const w = world(), store = w.d.store(GROUP);
  for (let i = 0; i < S.LESSONS; i++) store.teach(`<${"&".repeat(S.QUESTION_LONGEST - 4)}${i}>`, "<&>".repeat(166), S.LESSONS);
  await w.say(GROUP, ADMIN, "/lessons");
  const parts = w.sent();
  assert.ok(parts.length > 10 && parts.length < S.GROUP_A_MINUTE && parts.every((p) => p.text.length <= 4096 && sound(p.text)), String(parts.length));
  // Nothing is lost or added but the empty lines where a part begins.
  const lines = (t) => t.split("\n").filter(Boolean);
  assert.deepEqual(parts.flatMap((p) => lines(p.text)), lines(T.listed(store.lessons())));
  assert.deepEqual([parts[0].reply_parameters?.message_id > 0, parts[1].reply_parameters], [true, undefined]);
  // Each part waited for its turn in the group.
  assert.ok(w.slept.length >= parts.length - 1 && w.slept.every((ms) => ms >= S.CHAT_PAUSE || ms === 0));
  for (const text of ["/ask " + "x".repeat(9000), "/check " + "0x".repeat(4000), "/teach " + "a".repeat(5000) + " | " + "b".repeat(5000), "/forget " + "9".repeat(5000), "/" + "a".repeat(5000)]) await w.say(GROUP, ADMIN, text);
  assert.deepEqual(w.logs, []);
  assert.deepEqual(T.pieces("a".repeat(9000) + "\n" + "b".repeat(10), 4000).map((p) => p.length), [4000, 4000, 1000 + 1 + 10]);
  assert.ok(T.pieces(`${"a".repeat(3996)}&amp;<code>x</code>`, 4000).every((p) => !/&[a-z]*$|<[^>]*$/.test(p)));
});

test("delete leaves nothing behind", async () => {
  const w = world();
  await w.say(GROUP, ADMIN, "/teach When is the next update? | On Friday.");
  await w.say(GROUP, MEMBER, "/ask when is the next update?");
  await w.say(GROUP, MEMBER, `/check ${COIN}`);
  const before = w.stored(GROUP);
  assert.deepEqual(before.map(([name, rows]) => [name, rows.length]), [["lessons", 1], ["used", 2], ["admins", 1]]);
  await w.say(GROUP, ADMIN, "/delete");
  assert.deepEqual([w.last(), w.stored(GROUP)], [T.DELETE_HOW, before]);
  await w.say(GROUP, MEMBER, "/delete yes");
  assert.deepEqual([w.last(), w.stored(GROUP)], [T.ADMINS_ONLY, before]);
  await w.say(GROUP, ADMIN, "/delete yes");
  assert.deepEqual([w.last(), w.stored(GROUP)], [T.DELETED, []]);
  // What all chats share never held the chat: only the number of the update and the public result of the check.
  assert.ok(!JSON.stringify(w.dbs.get("shared").prepare("SELECT * FROM seen").all()).includes(String(GROUP)));
  assert.ok(!w.dbs.get("shared").prepare("SELECT * FROM checks").all().some((r) => r.token !== COIN || r.text.includes(String(GROUP))));
  await w.say(GROUP, MEMBER, "/ask when is the next update?");
  assert.equal(w.last(), T.NOBODY);
  // A person erases their own chat.
  await w.say(PERSON, PERSON, `/check ${COIN}`);
  await w.say(PERSON, PERSON, "/delete yes");
  assert.deepEqual(w.stored(PERSON), []);
});

test("a pasted private key or recovery phrase is not saved, logged, sent on or repeated", async () => {
  const w = world();
  const numbered = PHRASE.split(" ").map((p, i) => `${i + 1}. ${p}`).join("\n");
  const texts = [KEY, `0x${KEY}`, `/check 0x${KEY}`, `/check ${KEY}`, `my key is ${KEY.toUpperCase()} help`, PHRASE, `/ask ${PHRASE}`, numbered];
  for (const text of texts) {
    await w.say(PERSON, PERSON, text);
    assert.equal(w.last(), T.SECRET, text.slice(0, 12));
  }
  for (const text of [`/teach my wallet | ${KEY}`, `/teach seed | ${PHRASE}`, `/ask what is 0x${KEY}`]) await w.say(GROUP, ADMIN, text);
  assert.deepEqual(w.sent().slice(-3).map((c) => c.text), [T.TEACH_SECRET, T.TEACH_SECRET, T.SECRET]);
  await w.say(GROUP, MEMBER, "/check", { reply_to_message: { message_id: 3, text: `here: ${KEY}` } });
  assert.equal(w.last(), T.SECRET_THERE);
  await w.say(GROUP, MEMBER, "/check", { reply_to_message: { message_id: 3, text: PHRASE } });
  assert.equal(w.last(), T.SECRET_THERE);
  assert.match(T.SECRET, /treat that wallet as exposed/);
  const everything = (JSON.stringify(w.calls) + w.stored() + JSON.stringify(w.logs)).toLowerCase();
  for (const secret of [KEY, "sausage", "winner thank"]) assert.ok(!everything.includes(secret), secret);
  assert.deepEqual([w.node.asked.length, w.calls.filter((c) => c.method !== "sendMessage").length], [0, 0]);
  // Ordinary writing is not taken for a phrase.
  await w.say(GROUP, ADMIN, "/teach Which animals are on the logo? | A cat, a dog, a horse and a fish.");
  assert.match(w.last(), /^Saved as answer 1/);
});

test("sending keeps Telegram's limits and waits as long as Telegram says", async () => {
  const w = world();
  w.refusals.push({ ok: false, error_code: 429, description: "Too Many Requests: retry after 7", parameters: { retry_after: 7 } });
  await w.say(PERSON, PERSON, "/start");
  assert.deepEqual([w.sent().length, w.slept, w.sent()[1].text], [2, [7000], T.START]);
  // Telegram asks for longer than a request lives: given up, and named in the log without any text.
  w.refusals.push({ ok: false, error_code: 429, parameters: { retry_after: 3600 } });
  await w.say(PERSON, PERSON, "/help");
  assert.deepEqual([w.sent().length, w.logs], [3, ["an update was not handled: Error"]]);

  const pace = new Pace({ pause: S.CHAT_PAUSE, group: S.GROUP_A_MINUTE, all: S.ALL_A_SECOND });
  // One chat: a second apart. A group: 20 in a minute.
  assert.deepEqual([0, 0, 0].map(() => pace.slot(1, false, 0)), [0, 1000, 2000]);
  const group = Array.from({ length: 22 }, () => pace.slot(-2, true, 0));
  assert.deepEqual([group[19], group[20], group[21]], [19_000, 60_000, 61_000]);
  // All chats together: never more than 25 in a second.
  const many = Array.from({ length: 80 }, (_, i) => pace.slot(100 + i, false, 0));
  for (let from = 0; from <= 3000; from += 100) assert.ok(many.filter((t) => t >= from && t < from + 1000).length + (from === 0 ? 2 : 0) <= S.ALL_A_SECOND + 2, String(from));
  assert.equal(Math.max(...many) >= 2000, true);
  // Not more than two checks read the chain at once.
  const a = pace.begin(5, 2, 100), b = pace.begin(6, 2, 100);
  assert.deepEqual([pace.begin(7, 2, 100), pace.end(a), pace.begin(8, 2, 100) > 0, b], [0, undefined, true, 6]);
});

test("a question is looked up by its words, and a weak likeness is no answer", () => {
  const lessons = [{ question: "When is the next update?", answer: "1" }, { question: "Where is the contract address?", answer: "2" }, { question: "Who are you?", answer: "3" }];
  assert.deepEqual(["next update when??", "NEXT UPDATE", "contract address please", "who are you", "update", "what is the price", "", "address of the next president"].map((q) => fit(q, lessons)?.answer), ["1", "1", "2", "3", undefined, undefined, undefined, undefined]);
});

import { test } from "node:test";
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { LEVEL, PACK, REASON, TIMES, TOKEN, VAULT, passText, untilFrom } from "../../../site/token/pass.js";
import { signer, standing, wallet } from "../src/grad.js";
import { Counter, DAY, VISITOR, WITH_GRAD } from "../src/limits.js";
import { answer } from "../src/answer.js";

// Signed with the first test key that every local test chain makes. It is public and holds nothing.
const AT = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
const UNTIL = "2027-01-20";
const SIGNATURE = "0xa6ab8ffe5d6bb5962418a96e360d2923883f977f64816f0ebdfff1af83d382b824bac14834da7ca6b27e3529524775b464b1162998d85c42fab509174607c1ea1b";
const NOW = Date.UTC(2026, 11, 30, 12);
const pass = { wallet: AT, until: UNTIL, signature: SIGNATURE };

test("a signed text names its wallet, and a changed one names another", () => {
  assert.equal(signer(passText(AT, UNTIL), SIGNATURE), AT);
  assert.notEqual(signer(passText(AT, "2027-01-21"), SIGNATURE), AT);
  assert.equal(signer(passText(AT, UNTIL), "0x12"), undefined);
  assert.equal(signer(passText(AT, UNTIL), SIGNATURE.slice(0, -2) + "05"), undefined);
});

test("a pass counts only for its own wallet and until its day", () => {
  assert.equal(wallet(pass, NOW), AT);
  assert.equal(wallet({ ...pass, wallet: AT.toUpperCase().replace("0X", "0x") }, NOW), AT);
  assert.equal(wallet({ ...pass, wallet: "0x" + "1".repeat(40) }, NOW), undefined);
  assert.equal(wallet({ ...pass, until: "2027-01-21" }, NOW), undefined);
  assert.equal(wallet(pass, Date.UTC(2027, 0, 20, 23)), AT);
  assert.equal(wallet(pass, Date.UTC(2027, 0, 21, 1)), undefined);
  // A pass may not be signed for years ahead
  assert.equal(wallet(pass, Date.UTC(2026, 10, 1)), undefined);
  assert.equal(wallet(undefined, NOW), undefined);
  assert.equal(wallet({ wallet: AT, until: UNTIL }, NOW), undefined);
  assert.equal(untilFrom(NOW), "2027-01-29");
  assert.equal(REASON.length, 66);
});

const word = (n) => BigInt(n).toString(16).padStart(64, "0");
const chain = (held) => async (body) => {
  const { to, data } = body.params[0];
  assert.equal(to, TOKEN);
  assert.equal(data, "0x70a08231" + AT.slice(2).padStart(64, "0"));
  return { result: "0x" + word(BigInt(held) * 10n ** 18n) };
};

test("the level comes from what the wallet holds on the chain", async () => {
  assert.deepEqual(await standing(chain(LEVEL), AT), { held: LEVEL, holder: true, bought: 0 });
  assert.deepEqual(await standing(chain(LEVEL - 1), AT), { held: LEVEL - 1, holder: false, bought: 0 });
  await assert.rejects(standing(async () => ({ error: "down" }), AT));
  assert.equal(VAULT, "", "this test is for the time before the Vault is on the main network");
  assert.ok(PACK > 0);
});

const counter = () => { const db = new DatabaseSync(":memory:"); return new Counter((text, ...values) => db.prepare(text).all(...values)); };

test("a holder gets more in a day, and extra answers are used after that", () => {
  const c = counter();
  const holder = { wallet: AT, limit: VISITOR * TIMES, top: WITH_GRAD, bought: 1000 };
  assert.equal(c.take("1", "w", VISITOR * TIMES, holder), "ok");
  assert.equal(c.take("1", "w", 600, holder), "extra");
  assert.equal(c.spent(AT), 600);
  assert.equal(c.take("1", "w", 600, holder), "visitor"); // only 400 are left
  c.giveBack("1", "w", 200, AT);
  assert.equal(c.spent(AT), 400);
  assert.equal(c.take("1", "w", 600, holder), "extra");
  assert.equal(c.today("1", "w"), VISITOR * TIMES);
  // Extra answers do not come back with a new day; the day of the holder does.
  assert.equal(c.take("2", "w", 1, holder), "ok");
  assert.equal(c.take("2", "w", VISITOR * TIMES, holder), "visitor");
  assert.equal(c.spent(AT), 1000);
});

test("wallets with GRAD may go further than the free day, and no further", () => {
  const c = counter();
  for (let i = 0; i < DAY / VISITOR; i++) assert.equal(c.take("1", `v${i}`, VISITOR), "ok");
  assert.equal(c.take("1", "late", 1), "day");
  const holder = { wallet: AT, limit: VISITOR * TIMES, top: WITH_GRAD, bought: 0 };
  assert.equal(c.take("1", "w", WITH_GRAD - DAY, holder), "ok");
  assert.equal(c.take("1", "w", 1, holder), "day");
  assert.ok(WITH_GRAD < 10000, "below what is free on the account");
});

const ask = (body) => new Request("https://langrad.com/api/ask", { method: "POST", headers: { origin: "https://langrad.com" }, body: JSON.stringify(body) });

test("the chat gives a holder the larger day, and a wallet below the level the usual one", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: NOW });
  const seen = [];
  const budget = { take: (day, who, neurons, grad) => { seen.push([who, grad?.limit, grad?.top]); return "visitor"; } };
  const r = await answer(ask({ question: "hello", pass }), {}, budget, undefined, undefined, chain(LEVEL));
  assert.equal(r.status, 429);
  assert.match(await r.text(), /Extra answers are on langrad.com\/token/);
  assert.deepEqual(seen[0], [`wallet ${AT}`, VISITOR * TIMES, WITH_GRAD]);

  // Another wallet's pass, a bad signature, or the chain being down: a visitor like any other
  const other = await answer(ask({ question: "hello", pass: { ...pass, until: "2027-01-19" } }), {}, budget, undefined, undefined, chain(LEVEL));
  assert.match(await other.text(), /Holders of GRAD get more/);
  assert.equal(seen[1][1], undefined);
  assert.notEqual(seen[1][0], `wallet ${AT}`);
});

test("the token page is told what a pass gives today", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: NOW + 600_000 });
  const send = (body, origin = "https://langrad.com") => new Request("https://langrad.com/api/grad", { method: "POST", headers: { origin }, body: JSON.stringify(body) });
  const budget = { today: async () => 120, spent: async () => 0 };
  const r = await answer(send({ pass }), {}, budget, undefined, undefined, chain(250000));
  assert.deepEqual(await r.json(), { wallet: AT, held: 250000, holder: true, limit: VISITOR * TIMES, used: 120, extra: 0 });
  assert.equal((await answer(send({ pass: { ...pass, signature: "0x00" } }), {}, budget, undefined, undefined, chain(1))).status, 400);
  assert.equal((await answer(send({ pass }, "https://example.com"), {}, budget, undefined, undefined, chain(1))).status, 403);
});

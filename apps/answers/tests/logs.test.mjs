import assert from "node:assert/strict";
import test from "node:test";
import { answer } from "../src/answer.js";
import { passText, untilFrom } from "../../../site/token/pass.js";
import { secp256k1 } from "@noble/curves/secp256k1.js";
import { keccak_256 } from "@noble/hashes/sha3.js";

// Errors from elsewhere can repeat what was sent to them. So these do, in every
// part an error has, and none of it may reach the logs.
const SECRET = "my sister Asha owes me 4000 for ethereum";
const loud = (status) => Object.assign(new Error(`failed for: ${SECRET}`, { cause: SECRET }), { name: SECRET, code: SECRET, detail: { body: SECRET }, status });

const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
/// A valid pass of a wallet that is made here and holds nothing.
const pass = () => {
  const key = keccak_256(new TextEncoder().encode("a key only for this test"));
  const at = "0x" + hex(keccak_256(secp256k1.getPublicKey(key, false).slice(1)).slice(12));
  const until = untilFrom(Date.now()), body = new TextEncoder().encode(passText(at, until));
  const hash = keccak_256(new Uint8Array([...new TextEncoder().encode(`\x19Ethereum Signed Message:\n${body.length}`), ...body]));
  const signed = secp256k1.sign(hash, key, { prehash: false, format: "recovered" });
  return { wallet: at, until, signature: "0x" + hex(signed.slice(1)) + (27 + signed[0]).toString(16) };
};

/// Asks once and returns the status and everything that was logged.
const logged = async (t, { ai, prices, chain, more }) => {
  const lines = [];
  for (const how of ["log", "info", "warn", "error", "debug"]) t.mock.method(console, how, (...all) => { lines.push(all); });
  const request = new Request("https://langrad.com/api/ask", {
    method: "POST",
    headers: { origin: "https://langrad.com", "cf-connecting-ip": "192.0.2.1" },
    body: JSON.stringify({ question: SECRET, ...more }),
  });
  const reply = await answer(request, ai, { take: () => "ok", giveBack: () => {} }, prices, undefined, chain);
  await reply.text();
  t.mock.restoreAll();
  return { status: reply.status, lines };
};
const works = { run: async () => new Blob(["data: [DONE]\n\n"]).stream() };

test("when the model fails, only a code and the status are logged", async (t) => {
  const fails = (e) => ({ ai: { run: async () => { throw e; } } });
  assert.deepEqual(await logged(t, fails(loud(503))), { status: 502, lines: [["ask-model", 503]] });
  assert.deepEqual(await logged(t, fails(loud())), { status: 502, lines: [["ask-model", "no status"]] });
  // A status that is not one is text like any other. An error need not be an Error.
  for (const e of [loud(SECRET), loud(4000), loud({ toString: () => SECRET }), SECRET, null, undefined])
    assert.deepEqual((await logged(t, fails(e))).lines, [["ask-model", "no status"]]);
});

test("when the prices fail, only a code and the status are logged", async (t) => {
  const prices = { now: async () => { throw loud(429); } };
  assert.deepEqual(await logged(t, { ai: works, prices }), { status: 200, lines: [["ask-market", 429]] });
});

test("when the chain fails, only a code and the status are logged", async (t) => {
  const chain = async () => { throw loud(500); };
  assert.deepEqual(await logged(t, { ai: works, chain, more: { pass: pass() } }), { status: 200, lines: [["ask-chain", 500]] });
});

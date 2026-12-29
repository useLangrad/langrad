import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { answer, messages, plain } from "../src/answer.js";
import { Counter, DAY, VISITOR } from "../src/limits.js";

const counter = () => {
  const db = new DatabaseSync(":memory:");
  return new Counter((text, ...values) => db.prepare(text).all(...values));
};
const events = (...all) => new Blob(all.map((e) => `data: ${typeof e === "string" ? e : JSON.stringify(e)}\n\n`)).stream();
const piece = (content) => ({ choices: [{ delta: { content } }] });
const ask = (body, more = {}) =>
  new Request("https://langrad.com/api/ask", {
    method: "POST",
    headers: { origin: "https://langrad.com", "cf-connecting-ip": "1.2.3.4", ...more },
    body: JSON.stringify(body),
  });

test("an answer arrives as text and only its real cost is counted", async () => {
  const c = counter();
  const ai = { run: async () => events(piece("Tok"), piece("yo ✓"), { choices: [], usage: { neurons: 20 } }, "[DONE]") };
  const r = await answer(ask({ question: "Japan?" }), ai, c);
  assert.equal(r.status, 200);
  assert.equal(await r.text(), "Tokyo ✓");
  const [{ n }] = c.sql("SELECT sum(neurons) AS n FROM used");
  assert.ok(Math.abs(n - 20) < 1e-6);
});

test("a model that fails costs the visitor nothing", async () => {
  const c = counter();
  const ai = { run: async () => { throw new Error("busy"); } };
  for (let i = 0; i < 20; i++) assert.equal((await answer(ask({ question: "hi" }), ai, c)).status, 502);
});

test("letters cut between two parts stay whole", async () => {
  const bytes = new TextEncoder().encode(`data: ${JSON.stringify(piece("வணக்கம்"))}\n\n`);
  const cut = new ReadableStream({
    start(out) {
      for (const b of bytes) out.enqueue(new Uint8Array([b]));
      out.close();
    },
  });
  assert.equal(await new Response(cut.pipeThrough(plain(() => {}))).text(), "வணக்கம்");
});

test("the limits of the day and of a visitor hold, and end with the day", () => {
  const c = counter();
  assert.equal(c.take("1", "ann", VISITOR), "ok");
  assert.equal(c.take("1", "ann", 1), "visitor");
  for (let i = 1; i < DAY / VISITOR; i++) assert.equal(c.take("1", `v${i}`, VISITOR), "ok");
  assert.equal(c.take("1", "bob", 1), "day");
  assert.equal(c.take("2", "ann", 1), "ok");
  assert.equal(c.sql("SELECT count(*) AS n FROM used")[0].n, 1);
});

test("the model is not asked without budget, from other websites or without a question", async () => {
  const ai = { run: () => assert.fail("asked") };
  const full = { take: () => "day" };
  assert.equal((await answer(ask({ question: "hi" }), ai, full)).status, 429);
  assert.equal((await answer(ask({ question: "hi" }, { origin: "https://other.example" }), ai, counter())).status, 403);
  assert.equal((await answer(ask({ question: " " }), ai, counter())).status, 400);
  assert.equal((await answer(ask({ question: "x".repeat(2001) }), ai, counter())).status, 400);
});

test("only the newest turns are sent, and nobody can add instructions", () => {
  const all = messages({ question: "and?", turns: [...Array(20)].map((_, i) => [`q${i}`, "a".repeat(900)]), about: "x" });
  assert.equal(all.filter((m) => m.role === "system").length, 1);
  assert.ok(all.length < 12 && all.at(-3).content === "q19" && all.at(-1).content === "and?");
  assert.equal(messages({ question: "a", turns: [["", "b"], 3, [{}, []]] }).length, 2);
});

test("writing that is not supported is neither read nor written", async () => {
  const ai = { run: () => assert.fail("asked") };
  for (const question of ["\u0905", "ok \u0985"]) {
    const r = await answer(ask({ question }), ai, counter());
    assert.deepEqual([r.status, await r.text()], [400, "This language is not supported."]);
  }
  const says = { run: async () => events(piece("a\u0905b\u0985"), piece("\u0964c"), "[DONE]") };
  assert.equal(await (await answer(ask({ question: "Tokyo?" }), says, counter())).text(), "abc");
});

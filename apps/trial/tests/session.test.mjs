// The steps of the page, hostile messages between it and its workers, a lost
// graphics card and too little memory.
import assert from "node:assert/strict";
import { test } from "node:test";
import { session } from "../page/session.js";

const model = (name) => ({ name, license: "test", source: "", revision: "", license_file: false, size: 100, got: 0, whole: false });
const way = (model, device, verdict = "fits") => ({ model, device, verdict, why: null });
const SEEN = {
  is: "seen", models: [model("a"), model("b")], card: "test card",
  choice: { pick: { model: "a", device: "card" }, why: ["card_works"], ways: [way("a", "card"), way("a", "cpu"), way("b", "card", "no"), way("b", "cpu", "no")] },
};
const FILES = { is: "files", model: "a", files: [], module: {}, context: 64 };

function setup() {
  const all = [];
  const start = (kind) => () => {
    const w = { kind, sent: [], ended: false, postMessage: (m) => w.sent.push(m), terminate: () => { w.ended = true; }, onmessage: null };
    // Messages arrive as copies, as in a browser.
    w.say = (data) => w.onmessage?.({ data: structuredClone(data) });
    all.push(w);
    return w;
  };
  const steps = [];
  let text = "";
  let state;
  const s = session({
    loader: start("loader"), engine: start("engine"), patience: 20,
    changed: (now) => { state = structuredClone(now); steps.push(now.step); },
    wrote: (piece) => { text = piece ? text + piece : ""; },
  });
  s.start(false);
  const loader = all[0];
  return {
    s, all, steps, loader, state: () => state, text: () => text,
    engine: () => all.findLast((w) => w.kind === "engine"),
    ready() {
      loader.say(SEEN);
      s.go();
      loader.say({ is: "whole", model: "a" });
      loader.say(FILES);
      this.engine().say({ is: "open" });
    },
  };
}

test("from the first look to an answer", () => {
  const p = setup();
  p.ready();
  assert.deepEqual([...new Set(p.steps)], ["choose", "getting", "opening", "ready"]);
  assert.deepEqual(p.loader.sent.map((m) => m.do), ["look", "get", "files"]);
  assert.equal(p.s.ask("   "), false);
  assert.equal(p.s.ask("one"), true);
  assert.equal(p.s.ask("two"), false);
  p.engine().say({ is: "text", text: "<b>x" });
  p.engine().say({ is: "done", speed: 5 });
  assert.equal(p.text(), "<b>x");
  p.s.ask("two");
  assert.deepEqual(p.engine().sent.at(-1).question.turns, [["one", "<b>x"]]);
  p.engine().say({ is: "done", speed: 5 });
  p.s.forget();
  p.s.ask("three");
  assert.deepEqual(p.engine().sent.at(-1).question.turns, []);
});

test("what is written goes to the engine only", () => {
  const p = setup();
  p.ready();
  p.s.ask("a secret");
  p.engine().say({ is: "wrong", kind: "card", detail: "lost" });
  p.loader.say(FILES);
  p.engine().say({ is: "open" });
  p.engine().say({ is: "text", text: "a secret" });
  p.engine().say({ is: "done" });
  p.s.remove("a");
  assert.ok(!JSON.stringify(p.loader.sent).includes("secret"));
});

test("odd messages change nothing", () => {
  const p = setup();
  p.ready();
  p.s.ask("one");
  const before = p.state();
  const odd = [
    null, undefined, 5, "text", [], {}, { is: 5 }, { is: "constructor" }, { is: "__proto__" }, { is: "toString" },
    { is: "text" }, { is: "text", text: { x: 1 } }, { is: "text", text: 5 }, { is: "open" }, { is: "seen", choice: {} },
  ];
  for (const m of odd) p.engine().say(m);
  for (const m of [...odd, SEEN, FILES, { is: "got", model: "a", got: NaN }, { is: "got", model: "x", got: 5 }, { is: "got", got: -1 }, { is: "whole", model: "__proto__" }]) p.loader.say(m);
  assert.deepEqual(p.state(), before);
  assert.equal(p.text(), "");
  assert.equal(p.all.length, 2);
  p.engine().say({ is: "done", speed: "fast" });
  assert.deepEqual([p.state().step, p.state().speed], ["ready", 0]);
});

test("a lost card: the processor answers the same question from its start", () => {
  const p = setup();
  p.ready();
  p.s.ask("one");
  const card = p.engine();
  card.say({ is: "text", text: "half an ans" });
  card.say({ is: "wrong", kind: "card", detail: "lost" });
  assert.ok(card.ended);
  assert.equal(p.text(), "");
  p.loader.say(FILES);
  assert.notEqual(p.engine(), card);
  assert.equal(p.engine().sent[0].device, "cpu");
  p.engine().say({ is: "open" });
  assert.equal(p.engine().sent[1].question.question, "one");
  assert.deepEqual(p.engine().sent[1].question.turns, []);
  assert.deepEqual([p.state().step, p.state().pick.device, p.state().note.kind], ["answering", "cpu", "card"]);
  p.engine().say({ is: "wrong", kind: "card" });
  assert.equal(p.state().step, "choose", "it never tries for ever");
});

test("too little memory or a broken engine leads back to the choice", () => {
  for (const kind of ["memory", "broken", 5]) {
    const p = setup();
    p.ready();
    p.s.ask("one");
    p.engine().say({ is: "wrong", kind, detail: "x".repeat(9999) });
    assert.ok(p.engine().ended);
    assert.deepEqual([p.state().step, p.state().note.detail.length], ["choose", 500]);
    p.s.go();
    p.loader.say(FILES);
    p.engine().say({ is: "open" });
    assert.equal(p.state().step, "ready");
  }
  const p = setup();
  p.ready();
  p.engine().onerror({ message: "gone" });
  assert.equal(p.state().step, "choose");
  p.loader.onerror({ message: "gone" });
  assert.equal(p.state().step, "none");
});

test("a question that is too long leaves the model open", () => {
  const p = setup();
  p.ready();
  p.s.ask("one");
  p.engine().say({ is: "wrong", kind: "question", detail: "too long" });
  assert.ok(!p.engine().ended);
  assert.equal(p.state().step, "ready");
  p.s.ask("two");
  assert.deepEqual(p.engine().sent.at(-1).question.turns, []);
});

test("stop works even when the engine does not hear", async () => {
  const p = setup();
  p.ready();
  p.s.ask("one");
  const deaf = p.engine();
  deaf.say({ is: "text", text: "part" });
  p.s.stop();
  assert.deepEqual(deaf.sent.at(-1), { do: "stop" });
  await new Promise((go) => setTimeout(go, 60));
  assert.ok(deaf.ended);
  p.loader.say(FILES);
  p.engine().say({ is: "open" });
  assert.equal(p.state().step, "ready");
  p.s.ask("two");
  assert.deepEqual(p.engine().sent.at(-1).question.turns, [["one", "part"]]);
  p.s.stop();
  p.engine().say({ is: "done" });
  await new Promise((go) => setTimeout(go, 60));
  assert.ok(!p.engine().ended, "one that heard is kept");
});

test("downloads: stop, failure, and only ways that can work", () => {
  const p = setup();
  p.s.go();
  assert.equal(p.state(), undefined);
  p.loader.say(SEEN);
  p.s.choose("b", "cpu");
  p.s.choose("x", "cpu");
  assert.deepEqual(p.state().pick, { model: "a", device: "card" });
  p.s.go();
  p.s.go();
  p.s.remove("a");
  p.s.choose("a", "cpu");
  assert.deepEqual(p.loader.sent.map((m) => m.do), ["look", "get"]);
  p.loader.say({ is: "got", model: "a", got: 1e9 });
  assert.equal(p.state().models[0].got, 100);
  p.s.pause();
  p.loader.say({ is: "wrong", kind: "paused", model: "a", got: 40, whole: false });
  assert.deepEqual([p.state().step, p.state().models[0].got], ["choose", 40]);
  p.s.go();
  p.loader.say({ is: "whole", model: "a" });
  p.loader.say({ is: "wrong", kind: "missing" });
  assert.deepEqual([p.state().step, p.state().models[0].whole], ["choose", false]);
});

test("a browser that is too old, or a page without its files", () => {
  let p = setup();
  p.loader.say({ is: "seen", none: "no_simd" });
  assert.deepEqual([p.state().step, p.state().why], ["none", ["no_simd"]]);
  p = setup();
  p.loader.say({ is: "wrong", kind: "server", detail: "models.json: 404" });
  assert.deepEqual([p.state().step, p.state().note.kind], ["none", "server"]);
});

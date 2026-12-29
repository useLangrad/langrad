// The built page's own workers and engine, on the CPU, with a tiny untrained
// model. Skipped unless LANGRAD_WEB names a folder that tools/web.sh made from
// the model `test-tiny` of `cargo run -p trial --example tiny`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { Worker } from "node:worker_threads";

const skip = process.env.LANGRAD_WEB ? false : "LANGRAD_WEB is not set";
const base = pathToFileURL(`${process.env.LANGRAD_WEB}/`).href;

function start(file, browser) {
  const thread = new Worker(new URL("./worker.mjs", import.meta.url), { workerData: { file, base, browser } });
  const w = { postMessage: (m) => thread.postMessage(m), terminate: () => thread.terminate(), onmessage: null };
  thread.on("message", (data) => w.onmessage?.({ data }));
  thread.on("error", (e) => w.onerror?.(e));
  return w;
}

async function page(browser) {
  const { session } = await import(new URL("session.js", base));
  const waiting = [];
  const threads = [];
  const p = { text: "", state: null };
  const made = (file) => () => {
    const w = start(file, browser);
    threads.push(w);
    return w;
  };
  p.until = (right) => new Promise((go, no) => {
    const late = setTimeout(() => no(new Error(`stuck at ${JSON.stringify(p.state)}`)), 20_000);
    waiting.push(() => right(p.state) && (clearTimeout(late), go(p.state), true));
  });
  p.end = () => Promise.all(threads.map((w) => w.terminate()));
  p.work = session({
    loader: made("loader.js"), engine: made("engine.js"),
    changed: (s) => {
      p.state = structuredClone(s);
      for (const w of waiting.splice(0)) if (!w()) waiting.push(w);
    },
    wrote: (text) => { p.text += text; },
  });
  p.work.start(false);
  return p;
}
const at = (step) => (s) => s.step === step;

test("download, start, two answers, stop, too long a question, erase", { skip }, async () => {
  const p = await page();
  try {
    let s = await p.until(at("choose"));
    // A model this small is only run when someone chooses it.
    assert.deepEqual([s.pick, s.why], [null, ["very_small"]]);
    p.work.choose("test-tiny", "cpu");
    p.work.go();
    await p.until(at("ready"));
    for (const question of ["hello", "again"]) {
      p.text = "";
      assert.ok(p.work.ask(question));
      s = await p.until(at("ready"));
      assert.ok(p.text.length > 0 && s.speed > 0 && !s.note, JSON.stringify(s));
    }
    p.work.ask("x ".repeat(5000));
    s = await p.until((s) => s.note);
    assert.deepEqual([s.step, s.note.kind], ["ready", "question"]);
    p.work.ask("once more");
    p.work.stop();
    assert.equal((await p.until(at("ready"))).note, null);
    p.work.remove("test-tiny");
    s = await p.until((s) => !s.models[0].whole);
    assert.deepEqual([s.step, s.models[0].got], ["choose", 0]);
  } finally {
    await p.end();
  }
});

test("without a private folder it still runs, and says that nothing is kept", { skip }, async () => {
  const p = await page({ keeps: false, gpu: true });
  try {
    const s = await p.until(at("choose"));
    assert.deepEqual(s.why, ["very_small", "cannot_keep"]);
    p.work.choose("test-tiny", "cpu");
    p.work.go();
    await p.until(at("ready"));
  } finally {
    await p.end();
  }
});

test("weak hardware gets a reason", { skip }, async () => {
  let p = await page({ simd: false });
  try {
    assert.deepEqual((await p.until(at("none"))).why, ["no_simd"]);
  } finally {
    await p.end();
  }
  p = await page({ memory: 0.05 });
  try {
    const s = await p.until(at("choose"));
    assert.deepEqual([s.pick, s.why], [null, ["too_little_memory"]]);
  } finally {
    await p.end();
  }
});

test("orders that no page sends are refused and change nothing", { skip, timeout: 30_000 }, async (t) => {
  const loader = start("loader.js");
  const engine = start("engine.js");
  const hear = (w) => new Promise((go) => { w.onmessage = ({ data }) => go(data); });
  t.after(() => Promise.all([loader.terminate(), engine.terminate()]));
  for (const order of [null, 5, "look", {}, { do: 5 }, { do: "constructor" }, { do: "__proto__" }, { do: "get", model: "../x" }, { do: "files" }, { do: "remove", model: {} }]) {
    const answer = hear(loader);
    loader.postMessage(order);
    assert.deepEqual([(await answer).is, (await answer).kind], ["wrong", "order"], JSON.stringify(order));
  }
  const module = new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));
  const files = Array.from({ length: 4 }, () => new Blob(["x"]));
  for (const order of [null, {}, { do: "open" }, { do: "ask", question: {} }, { do: "open", device: "cpu", module, files: files.slice(1), context: 9 },
    { do: "open", device: "disk", module, files, context: 9 }, { do: "open", device: "cpu", module: {}, files, context: 9 }, { do: "open", device: "cpu", module, files, context: -1 }]) {
    const answer = hear(engine);
    engine.postMessage(order);
    assert.deepEqual([(await answer).is, (await answer).kind], ["wrong", "order"], JSON.stringify(order));
  }
});

test("the engine for the card starts, and says so when there is no card", { skip, timeout: 30_000 }, async (t) => {
  const { readFile } = await import("node:fs/promises");
  const at = (name) => new URL(name, base);
  if (!JSON.parse(await readFile(at("build.json"))).card) return t.skip("built without the card");
  // Each file of this model is one part.
  const { name, parts } = JSON.parse(await readFile(at("models.json"))).find((m) => m.name === "test-tiny");
  const files = await Promise.all(parts.map(async (f) => new Blob([await readFile(at(`models/${name}/${f.path}`))])));
  const module = await WebAssembly.compile(await readFile(at("card/langrad_bg.wasm")));
  const engine = start("engine.js", { gpu: true });
  t.after(() => engine.terminate());
  const answer = new Promise((go) => { engine.onmessage = ({ data }) => go(data); });
  engine.postMessage({ do: "open", device: "card", module, files, context: 256 });
  const { is, kind, detail } = await answer;
  assert.deepEqual([is, kind], ["wrong", "card"]);
  assert.match(detail, /graphics card/);
});

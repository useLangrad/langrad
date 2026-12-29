// Runs the engine beside the page, so that the page stays responsive. The page
// starts this worker in a way that gives it the page's own rule: no network.
import { border, Failure, told } from "./border.js";

const say = (m) => postMessage(m);
let run = null; // { engine, open, begin, next } once a model is open
let busy = false;
let stop = false;
let card = false;

async function start(device, module) {
  if (device === "cpu") {
    const engine = (await WebAssembly.instantiate(module)).exports;
    return { engine, open: engine.open, begin: engine.begin, next: engine.next };
  }
  const made = await import("./card/langrad.js");
  const engine = await made.default({ module_or_path: module });
  return { engine, open: made.open_card, begin: made.begin_card, next: made.next_card };
}

async function open({ device, module, files, context }) {
  const right = (device === "cpu" || device === "card") && module instanceof WebAssembly.Module
    && Array.isArray(files) && files.length === 4 && files.every((f) => f instanceof Blob)
    && Number.isInteger(context) && context > 0;
  if (!right || run) throw new Failure("order");
  card = device === "card";
  const made = await start(device, module);
  const { room, check } = border(made.engine);
  for (const file of files) {
    const to = room(file.size);
    let at = 0;
    for (const reader = file.stream().getReader(); ;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (at + value.length > file.size) throw new Failure("missing");
      to.write(value, at);
      at += value.length;
    }
    if (at !== file.size) throw new Failure("missing");
  }
  check(await made.open(context), card ? "card" : "engine");
  run = made;
  say({ is: "open" });
}

async function ask({ question }) {
  if (!run) throw new Failure("order");
  const { giveJson, check, text } = border(run.engine);
  stop = false;
  giveJson(question);
  try {
    check(await run.begin(), "question");
  } catch (e) {
    // Both a question that is too long and a lost card end here.
    throw card && /graphics/.test(e.detail) ? new Failure("card", e.detail) : e;
  }
  const began = performance.now();
  let looked = began;
  let pieces = 0;
  while (!stop) {
    if (!check(await run.next(), card ? "card" : "engine")) break;
    pieces += 1;
    say({ is: "text", text: text() });
    // Let a "stop" from the page in.
    if (performance.now() - looked > 50) {
      await new Promise((go) => setTimeout(go));
      looked = performance.now();
    }
  }
  say({ is: "done", stopped: stop, speed: 1000 * pieces / Math.max(1, performance.now() - began) });
}

async function guard(work) {
  if (busy) return say(told(new Failure("busy")));
  busy = true;
  try {
    await work();
  } catch (e) {
    say(card && !(e instanceof Failure) ? { ...told(e), kind: "card" } : told(e));
  } finally {
    busy = false;
  }
}

// Failures inside the card's own callbacks arrive here.
const lost = (e) => {
  e.preventDefault?.();
  say({ is: "wrong", kind: card ? "card" : "broken", detail: String(e.reason?.message ?? e.message ?? "") });
};
self.addEventListener?.("unhandledrejection", lost);
self.addEventListener?.("error", lost);

onmessage = ({ data }) => {
  if (data?.do === "stop") stop = true;
  else if (data?.do === "open") guard(() => open(data));
  else if (data?.do === "ask") guard(() => ask(data));
  else say(told(new Failure("order")));
};

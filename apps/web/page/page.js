// Draws what session.js does. Text from models and files is only ever set as
// text, never as HTML.
import { session } from "./session.js";

const HERE = new URL("./", import.meta.url).href;
const $ = (id) => document.getElementById(id);
const inside = window.parent !== window; // shown as a page of Langrad

// Texts in the reader's language come from the page around this one.
let words = {};
const t = (text, values = {}) => (Object.hasOwn(words, text) ? words[text] : text)
  .replace(/\{(\w+)\}/g, (all, name) => (Object.hasOwn(values, name) ? values[name] : all));

const WHY = {
  card_works: () => t("The graphics card works, so it is used."),
  no_webgpu: () => t("This browser does not offer the graphics card to pages, so the processor is used."),
  no_adapter: () => t("This browser found no graphics card it can use, so the processor is used."),
  card_fails: () => t("The graphics card failed a small test, so the processor is used."),
  card_not_built: () => t("This copy of the page was made without support for the graphics card, so the processor is used."),
  card_imitated: () => t("The browser only imitates a graphics card, which is slower than the processor."),
  card_too_small: () => t("This model is too large for what the browser gives of the graphics card."),
  memory_unknown: () => t("This browser does not tell how much memory there is, so a careful guess is used."),
  little_memory: () => t("There may be too little memory. The browser could close this page."),
  too_little_memory: () => t("There is too little memory for this model."),
  smaller_for_memory: () => t("A smaller model was chosen because of the memory."),
  smaller_for_phone: () => t("The smallest model was chosen because this is a phone or tablet."),
  very_small: () => t("Very small and often wrong."),
  slow: () => t("Slow: a large model on the processor."),
  cannot_keep: () => t("This browser keeps no files for this page, as in a private window. The model is gone when you close it."),
  no_room_to_keep: () => t("The browser may have too little free space to keep this model."),
  no_models: () => t("This copy of the page has no models."),
  no_simd: () => t("This browser is too old to run a model. Update it, or use Langrad on a computer."),
};
const WRONG = {
  network: () => t("The connection ended. What is here is kept; continue when it is back."),
  paused: () => t("Stopped. What is here is kept."),
  cut: () => t("The download ended too early. What is here is kept; continue to get the rest."),
  damaged: () => t("The downloaded file does not match the original. It was erased; download it again."),
  server: () => t("The server did not send the file."),
  full: () => t("There is no free space left for this page. Erase another model or free some space."),
  elsewhere: () => t("Another tab is downloading this model."),
  missing: () => t("The browser erased the model. Download it again."),
  memory: () => t("The memory ran out. Close other tabs, or choose a smaller model."),
  card: () => t("The graphics card stopped, so the processor goes on."),
  question: () => t("The question could not be answered."),
};
const why = (code) => (Object.hasOwn(WHY, code) ? WHY[code]() : "");
const size = (n) => `${(n / 1e6).toLocaleString(document.documentElement.lang || undefined, { maximumFractionDigits: 0 })} MB`;

function make(name, given = {}, ...children) {
  const e = document.createElement(name);
  for (const [k, v] of Object.entries(given)) {
    if (k in e) e[k] = v;
    else if (v !== undefined) e.setAttribute(k, v);
  }
  e.append(...children);
  return e;
}
const button = (id, name, act, quiet) => make("button", { id, type: "button", className: quiet ? "pill quiet" : "pill", textContent: name, onclick: act });
const line = (text) => make("p", { className: "soft", textContent: text });

let last = {};
let shown = "";
let answer = null;
let drawn = "";

const work = session({
  loader: () => new Worker(new URL("loader.js", HERE), { type: "module" }),
  engine() {
    // A worker made from a blob inherits the rule in this page's head. One
    // loaded from an address would have its own rule and could use the network.
    const code = URL.createObjectURL(new Blob([`import ${JSON.stringify(`${HERE}engine.js`)};`], { type: "text/javascript" }));
    return new Worker(code, { type: "module" });
  },
  changed(state) {
    const opened = shown === "opening" && state.step === "ready";
    shown = state.step;
    last = state;
    draw(state);
    if (opened) $("question").focus();
  },
  wrote(text) {
    if (!text) answer.textContent = "";
    const talk = $("main");
    const end = talk.scrollHeight - talk.scrollTop - talk.clientHeight < 60;
    answer.textContent += text;
    if (end) talk.scrollTop = talk.scrollHeight;
  },
});

const deviceName = (device) => (device === "card" ? t("Graphics card") : t("Processor"));

function draw(s) {
  const active = ["ready", "answering"].includes(s.step);
  const on = active || s.step === "opening" ? `${deviceName(s.pick.device)}${s.pick.device === "card" && s.card ? ` (${s.card})` : ""}. ` : "";
  $("place").textContent = on + t("Work is done in this browser. Nothing you write leaves it.");
  $("state").textContent = {
    looking: t("Looking at what this browser can do"),
    opening: t("Starting the model"),
    answering: t("Writing"),
    ready: s.speed ? t("{n} tokens a second, on this computer", { n: Math.round(s.speed) }) : t("Ready"),
  }[s.step] ?? "";
  const kind = s.note && (Object.hasOwn(WRONG, s.note.kind) ? WRONG[s.note.kind]() : t("That did not work"));
  const long = s.note?.kind === "question" && /tokens and the context/.test(s.note.detail);
  const plain = ["paused", "network", "cut", "card", "memory"].includes(s.note?.kind);
  const wrong = long ? t("The message is too long for this model.") : s.note ? [kind, plain ? "" : s.note.detail].filter(Boolean).join("\n") : "";
  if ($("wrong").textContent !== wrong) $("wrong").textContent = wrong;
  $("form").hidden = s.step === "none";
  $("send").disabled = !active;
  $("send").textContent = s.step === "answering" ? t("Stop") : t("Send");
  for (const idea of $("ideas").children) idea.disabled = s.step !== "ready";
  $("ideas").hidden = s.step === "none";
  $("limits").hidden = s.pick?.model !== "langrad-tiny";
  // Drawn again only after a change, so that the keyboard keeps its place.
  const now = JSON.stringify([s.step, s.models, s.pick, s.why, s.ways]);
  if (now === drawn) return;
  drawn = now;
  const focus = document.activeElement?.id;
  $("setup").replaceChildren(...setup(s));
  if (focus && document.activeElement?.id !== focus) ($(focus) ?? $("setup").querySelector("button"))?.focus();
}

function setup(s) {
  if (s.step === "looking") return [];
  if (s.step === "none") return [...s.why.map((w) => line(why(w))), elsewhere(), acts(button("again", t("Try again"), () => location.reload()))];
  if (["opening", "answering"].includes(s.step)) return [];
  if (s.step === "ready") {
    return [acts(
      button("change", t("Another model or device"), () => work.choose(s.pick.model, s.pick.device), true),
      button("new", t("New chat"), () => {
        work.forget();
        $("talk").replaceChildren();
        begin(true);
        $("question").focus();
      }, true),
    )];
  }
  const able = s.ways.some((w) => w.verdict !== "no");
  return [
    make("h2", { textContent: s.pick ? t("Try a small model here") : t("No model fits this device well") }),
    line(t("It is downloaded once and then runs in this browser, also without internet. It is small, so check what it says.")),
    ...s.why.map((w) => line(why(w))),
    ...s.pick && able ? [] : [elsewhere()],
    ...s.models.map((m) => model(m, s)),
  ];
}

const acts = (...all) => make("div", { className: "acts" }, ...all);

function model(m, s) {
  const mine = s.pick?.model === m.name;
  const getting = s.step === "getting";
  const ways = s.ways.filter((w) => w.model === m.name).map((w) => {
    const input = make("input", {
      type: "radio", name: "way", id: `way-${m.name}-${w.device}`, disabled: getting || w.verdict === "no",
      checked: mine && s.pick.device === w.device, onchange: () => work.choose(m.name, w.device),
    });
    return make("label", { className: w.verdict === "no" ? "no" : "" }, input, ` ${deviceName(w.device)}`, w.why && !s.why.includes(w.why) ? `: ${why(w.why)}` : "");
  });
  const source = /^https:\/\/\S+$/.test(m.source)
    ? make("a", { href: m.source, target: "_blank", rel: "noopener noreferrer", textContent: t("Source") }) : m.source;
  const rights = [t("Licence: {name}", { name: m.license })];
  if (m.license_file) rights.push(" · ", make("a", { href: new URL(`models/${m.name}/LICENSE.txt`, HERE).href, target: "_blank", rel: "noopener", textContent: t("Text of the licence") }));
  const box = make("article", { className: "model", "aria-label": m.name, "aria-current": mine ? "true" : undefined },
    make("h2", { textContent: m.name }),
    make("p", { className: "soft" }, `${size(m.size)} · `, ...rights, " · ", source),
    ...ways);
  if (mine && getting) {
    box.append(make("progress", { max: m.size, value: m.got, "aria-label": t("Download") }), line(t("{got} of {all}", { got: size(m.got), all: size(m.size) })));
  }
  const buttons = [];
  if (mine && getting) buttons.push(button("pause", t("Stop"), work.pause, true));
  else if (mine) {
    const name = m.whole ? t("Start") : m.got ? t("Continue the download") : t("Download, {size}", { size: size(m.size - m.got) });
    buttons.push(button("go", name, () => {
      // Asks the browser not to erase the model when space gets short.
      navigator.storage?.persist?.().catch(() => {});
      work.go();
    }));
  }
  if (m.got && !getting) buttons.push(erase(m));
  if (buttons.length) box.append(acts(...buttons));
  return box;
}

// The beginning of the page goes away with the first question.
function begin(on) {
  $("begin").hidden = inside || !on;
  $("more").hidden = inside || !on;
}

function erase(m) {
  const b = button(`erase-${m.name}`, t("Erase"), () => {
    if (b.dataset.sure) return work.remove(m.name);
    b.dataset.sure = "yes";
    b.textContent = t("Erase for good?");
  }, true);
  return b;
}

// What someone can do whose device is too weak.
function elsewhere() {
  const text = line(t("You can also install Langrad on a computer, and use it from this browser by pairing the two."));
  if (inside) text.append(" ", button("pair", t("Pair a computer"), () => window.parent.postMessage({ langrad: "trial", go: "remote" }, location.origin), true));
  else text.append(" ", make("a", { href: "../#download", textContent: t("How to install it") }));
  return text;
}

$("form").onsubmit = (e) => {
  e.preventDefault();
  if (last.step === "answering") return work.stop();
  const question = $("question").value.trim();
  if (!question || last.step !== "ready") return;
  const mine = make("p", { className: "you", dir: "auto", textContent: question });
  answer = make("p", { className: "it", dir: "auto" });
  begin(false);
  $("talk").append(mine, answer);
  $("question").value = "";
  $("main").scrollTop = $("main").scrollHeight;
  work.ask(question);
};
$("question").onkeydown = (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    if (last.step === "ready") $("form").requestSubmit();
  }
};

for (const idea of $("ideas").children) {
  idea.onclick = () => {
    $("question").value = idea.textContent;
    $("form").requestSubmit();
  };
}

let started = false;
function start() {
  if (started) return;
  started = true;
  if (inside) {
    for (const id of ["home", "app"]) $(id).hidden = true;
    $("question").setAttribute("aria-label", t("Your message"));
    $("question").placeholder = t("Ask anything");
  }
  begin(true);
  draw(last = { step: "looking", models: [], ways: [], pick: null, why: [], note: null });
  work.start(navigator.maxTouchPoints > 1);
  navigator.serviceWorker?.register(new URL("sw.js", HERE)).catch(() => {});
}

if (inside) {
  addEventListener("message", (e) => {
    if (started || e.source !== window.parent || e.origin !== location.origin || e.data?.langrad !== "words") return;
    if (e.data.words && typeof e.data.words === "object") {
      words = Object.fromEntries(Object.entries(e.data.words).filter(([, v]) => typeof v === "string"));
    }
    if (/^[a-z]{2}$/.test(e.data.lang)) document.documentElement.lang = e.data.lang;
    if (["ltr", "rtl"].includes(e.data.dir)) document.documentElement.dir = e.data.dir;
    start();
  });
  window.parent.postMessage({ langrad: "trial", ready: true }, location.origin);
  setTimeout(start, 3000);
} else start();

// The tabs Teach and My AI.
import * as ai from "./teacher.js";
import { save } from "./save.js";

const $ = (id) => document.getElementById(id);
const DATES = "langrad-app-taught"; // question -> when, only for this app
const dates = () => { try { return JSON.parse(localStorage.getItem(DATES)) ?? {}; } catch { return {}; } };
const date = (all) => { try { localStorage.setItem(DATES, JSON.stringify(all)); } catch { /* private window: no dates */ } };

export function lessons({ go, now, phone, installed, works }) {
  const share = phone === "iphone" && installed;
  let taught = []; // { question, answer }
  let question = "";
  let where = "";
  let stays = true;

  // One of: begin, load, ask. Beside "ask": answer, learn, result.
  const part = (name) => { for (const id of ["begin", "load", "work"]) $(id).hidden = id !== name; };
  const step = (name) => { for (const id of ["answer", "learn", "result"]) $(id).hidden = id !== name; };
  const wrong = (text) => { $("wrong").textContent = text; $("wrong").hidden = !text; if (text) $("wrong").scrollIntoView({ block: "nearest" }); };
  const buttons = () => { for (const b of document.querySelectorAll("#work form button, #mine button")) b.disabled = ai.working(); };

  // ---- My AI

  function list() {
    const when = dates();
    $("none").hidden = !!taught.length;
    $("known").hidden = !taught.length;
    $("count").textContent = `${taught.length} ${taught.length === 1 ? "lesson" : "lessons"}`;
    $("stays").textContent = stays ? "They stay on this phone until you forget them." : "This browser does not let the app keep them, so they last until you close it.";
    $("list").replaceChildren(...taught.toReversed().map(({ question: q, answer }) => {
      const li = document.createElement("li");
      for (const [tag, text] of [["h3", q], ["p", answer], ["small", when[q] ? new Date(when[q]).toLocaleDateString("en", { day: "numeric", month: "long", year: "numeric" }) : ""]])
        if (text) li.append(Object.assign(document.createElement(tag), { textContent: text }));
      return li;
    }));
    if ($("moves")) $("moves").hidden = installed || phone !== "iphone" || !taught.length;
  }
  const read = async () => { if (!ai.running()) { taught = await ai.lessons(); list(); } };

  const told = (text) => { $("told").textContent = text; };
  let waiting; // a file that needs one more tap
  async function hand(file, at = told) {
    const how = await save(file, share);
    waiting = how === "tap" ? file : undefined;
    $("take").hidden = !waiting;
    at({
      saved: share ? "" : "Sent to your downloads.",
      closed: "", tap: `${file.name} is ready, ${(file.size / 1e6).toFixed(1)} MB.`,
      no: "This phone does not let the installed app save a file.",
    }[how]);
  }
  $("take").onclick = () => waiting && hand(waiting);
  const pairs = () => new File(taught.map((l) => JSON.stringify(l) + "\n"), "lessons.jsonl", { type: "text/plain" });
  $("pairs").onclick = () => hand(pairs());
  $("first").onclick = () => hand(pairs(), (text) => { $("first-told").textContent = text; });

  $("model").onclick = async () => {
    try {
      told("Opening your AI");
      await open();
      told("Making the file");
      const made = ai.make();
      buttons();
      const { file } = await made;
      await hand(new File([file], "langrad-taught.gguf", { type: "application/octet-stream" }));
    } catch (e) { told(e.message); }
    buttons();
  };
  $("forget").onclick = () => { if (!ai.working()) go({ ...now(), sheet: "sure" }); };
  $("yes").addEventListener("click", () => forget()); // the sheet closes itself, as with every data-close
  async function forget() {
    try {
      if (ai.running()) await ai.wipe();
      await ai.erase(); // says if it did not work
      taught = [];
      date({});
      told("");
      waiting = undefined;
      $("take").hidden = true;
      step("");
      wrong("");
    } catch { told("That did not work. Your lessons are still here. Try again."); }
    list();
    buttons();
  }

  // ---- Teach

  /// Opens the model, once.
  async function open(hear) {
    if (!ai.able()) throw new Error("This phone cannot run the model. A newer version of its system may help.");
    const { lessons: old, card, name } = await ai.open(hear);
    if (!where) {
      taught = old;
      where = card ? `on the graphics card of this phone${name ? ` (${name})` : ""}` : "on the processor of this phone";
      list();
      works("engine");
    }
  }
  let opening;
  async function begin(kept) {
    if (opening) return;
    opening = true;
    wrong("");
    part("load");
    $("loading").textContent = kept ? "Opening the model" : "Downloading the model";
    $("loaded").removeAttribute("value");
    $("percent").textContent = "";
    try {
      // First the helper that keeps the engine for use without internet.
      if (navigator.serviceWorker) await Promise.race([navigator.serviceWorker.ready, new Promise((go) => setTimeout(go, 4000))]);
      await open(({ percent, bytes, kept: old }) => {
        if (percent === undefined) return;
        $("loading").textContent = old ? "Opening the model" : "Downloading the model";
        $("loaded").value = percent / 100;
        $("percent").textContent = `${Math.round(bytes * percent / 1e8)} of ${Math.round(bytes / 1e6)} MB`;
      });
      part("work");
    } catch (e) {
      part("begin");
      wrong(!navigator.onLine ? "This needs the internet once. Connect and try again."
        : /fetch|load failed|network/i.test(e.message) ? "The download did not work. Check your connection and try again." : e.message);
    }
    opening = false;
  }
  $("get").onclick = () => begin(false);

  $("ask").onsubmit = async (e) => {
    e.preventDefault();
    const text = $("question").value.trim();
    if (!text) return $("question").focus();
    if (ai.working()) return;
    question = text;
    $("question").blur(); // the keyboard makes room for the answer
    wrong("");
    step("answer");
    $("right").value = "";
    await answer($("says"));
    $("answer").scrollIntoView({ block: "nearest" });
  };
  async function answer(into) {
    into.textContent = "";
    into.classList.add("waits");
    try {
      const said = ai.ask(question, ({ piece }) => { if (piece) into.textContent += piece; });
      buttons();
      await said;
      if (!into.textContent.trim()) into.textContent = "It gave no answer.";
    } catch (e) { wrong(e.message); }
    into.classList.remove("waits");
    buttons();
    if (!ai.running()) { where = ""; part("begin"); }
  }

  $("teach-it").onsubmit = async (e) => {
    e.preventDefault();
    const right = $("right").value.trim();
    if (!right) return $("right").focus();
    if (ai.working()) return;
    $("right").blur();
    wrong("");
    $("before").textContent = $("says").textContent;
    $("step").textContent = "Reading ordinary conversations";
    $("learned").value = 0;
    step("learn");
    try {
      const learnt = ai.teach([{ question, answer: right }], ({ study }) => {
        if (study?.ready) { $("step").textContent = "Reading ordinary conversations"; $("learned").value = study.ready / study.of; }
        if (study?.read) { $("step").textContent = "Reading your answer"; $("learned").value = study.read / study.of; }
        if (study?.update) { $("step").textContent = `Learning, update ${study.update}`; $("learned").removeAttribute("value"); }
      });
      buttons();
      const { taught: t } = await learnt;
      if (!t) throw new Error("Nothing was learned. Try again.");
      const first = !taught.length;
      taught = [...taught.filter((l) => l.question !== question), { question, answer: right }];
      date({ ...dates(), [question]: Date.now() });
      stays = t.kept;
      list();
      // Asks the phone not to throw the lessons away when space gets short.
      if (first) navigator.storage?.persist?.().catch(() => {});
      $("facts").textContent = t.stopped ? "You stopped it, so it may know only part of your answer."
        : `${t.known ? "Learned" : "Not fully learned"} in ${t.seconds < 10 ? t.seconds.toFixed(1) : Math.round(t.seconds)} seconds, ${where}.`;
      step("result");
      await answer($("after"));
      $("result").scrollIntoView({ block: "nearest" });
    } catch (e) {
      step("answer");
      wrong(e.message);
      buttons();
      if (!ai.running()) { where = ""; part("begin"); }
    }
  };
  $("stop").onclick = () => ai.stop();
  $("more").onclick = () => { step(""); $("question").value = ""; $("question").focus(); };

  // iPhone keeps the browser and the installed app apart.
  $("apart").hidden = installed || phone !== "iphone";
  $("add-first").onclick = () => go({ ...now(), sheet: "steps-iphone" });

  /// Called whenever a tab comes up.
  let looked = false;
  async function shown(room) {
    if (room === "mine" || !room) return read();
    if (room !== "teach" || looked || opening || where) return;
    looked = true;
    if (!ai.able()) { $("get").hidden = $("size").hidden = true; return wrong("This phone cannot run the model. A newer version of its system may help."); }
    if (await ai.here()) begin(true);
    looked = false;
  }
  step("");
  part("begin");
  return { shown, busy: ai.working };
}

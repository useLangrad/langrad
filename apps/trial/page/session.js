// What the page is doing, step by step, without anything about how it looks.
//
// Two workers do the work. The loader has the network and never gets a word of
// what is written here. The engine gets the words and has no network.

const isText = (v) => typeof v === "string";
const isCount = (v) => Number.isFinite(v) && v >= 0;

// `loader()` and `engine()` start a worker, `changed(state)` is told about each
// step, and `wrote(text)` about each piece of an answer. An empty text means
// that the answer starts again from nothing.
export function session({ loader, engine, changed, wrote, patience = 2000 }) {
  const state = {
    // looking, none, choose, getting, opening, ready or answering
    step: "looking",
    models: [], ways: [], pick: null, why: [], card: "", speed: 0,
    note: null, // { kind, detail }: the last thing that went wrong
  };
  const turns = [];
  let helper;
  let worker = null;
  let asked = null; // { question, answer } while it is answered
  let hurry = null;

  const set = (change) => {
    Object.assign(state, change);
    changed(state);
  };
  const wrong = (kind, detail = "") => ({ kind, detail: isText(detail) ? detail.slice(0, 500) : "" });
  const model = (name) => state.models.find((m) => m.name === name);
  const way = (name, device) => state.ways.find((w) => w.model === name && w.device === device);
  const listen = (w, hear, broke) => {
    // Nothing that a stopped worker still says counts.
    w.onmessage = ({ data }) => {
      if (data !== null && typeof data === "object" && isText(data.is) && Object.hasOwn(hear, data.is)) hear[data.is](data);
    };
    w.onerror = (e) => {
      e.preventDefault?.();
      broke(e.message);
    };
    w.onmessageerror = () => broke("");
    return w;
  };
  const end = (w) => {
    if (!w) return;
    w.onmessage = w.onerror = w.onmessageerror = null;
    w.terminate();
  };
  const quit = () => {
    clearTimeout(hurry);
    end(worker);
    worker = null;
  };
  const change = (name, now) => {
    const m = model(name);
    if (m && isCount(now.got)) m.got = Math.min(now.got, m.size);
    if (m && typeof now.whole === "boolean") m.whole = now.whole;
  };

  const fromLoader = {
    seen(m) {
      if (state.step !== "looking") return;
      if (isText(m.none)) return set({ step: "none", why: [m.none] });
      const { pick, why, ways } = m.choice;
      set({ step: "choose", models: m.models, card: m.card, pick, why, ways });
    },
    got(m) {
      change(m.model, m);
      if (state.step === "getting") changed(state);
    },
    whole(m) {
      const all = model(m.model);
      if (!all) return;
      change(m.model, { got: all.size, whole: true });
      if (state.step === "getting" && state.pick?.model === m.model) open();
    },
    removed(m) {
      change(m.model, { got: 0, whole: false });
      changed(state);
    },
    files(m) {
      if (state.step !== "opening" || m.model !== state.pick.model || worker) return;
      worker = listen(engine(), fromEngine, (why) => failed("broken", why));
      worker.postMessage({ do: "open", device: state.pick.device, module: m.module, files: m.files, context: m.context });
    },
    wrong(m) {
      if (m.model) change(m.model, m);
      if (state.step === "looking") return set({ step: "none", why: [], note: wrong(m.kind, m.detail) });
      if (m.kind === "missing" && state.step === "opening") change(state.pick.model, { got: 0, whole: false });
      const waiting = state.step === "getting" || state.step === "opening";
      set({ step: waiting ? "choose" : state.step, note: wrong(m.kind, m.detail) });
    },
  };

  const fromEngine = {
    open() {
      if (state.step !== "opening") return;
      if (asked) send();
      else set({ step: "ready" });
    },
    text(m) {
      if (state.step !== "answering" || !isText(m.text)) return;
      asked.answer += m.text;
      wrote(m.text);
    },
    done(m) {
      if (state.step !== "answering") return;
      clearTimeout(hurry);
      finish();
      set({ step: "ready", speed: isCount(m.speed) ? m.speed : 0 });
    },
    wrong(m) {
      failed(isText(m.kind) ? m.kind : "broken", m.detail);
    },
  };

  function finish() {
    if (asked.answer) turns.push([asked.question, asked.answer]);
    asked = null;
  }

  function send() {
    set({ step: "answering" });
    const seed = Math.floor(Math.random() * 2 ** 32);
    worker.postMessage({ do: "ask", question: { about: "", turns, question: asked.question, most: 512, seed } });
  }

  function open() {
    quit();
    set({ step: "opening" });
    helper.postMessage({ do: "files", model: state.pick.model, device: state.pick.device });
  }

  function failed(kind, detail) {
    // The engine is still good: only this question could not be answered.
    if (kind === "question" && state.step === "answering") {
      asked = null;
      return set({ step: "ready", note: wrong(kind, detail) });
    }
    quit();
    const { pick } = state;
    const cpu = way(pick.model, "cpu");
    if (kind === "card" && pick.device === "card" && cpu && cpu.verdict !== "no") {
      // Go on without the card, with the same question from its start.
      if (asked?.answer) {
        asked.answer = "";
        wrote("");
      }
      state.pick = { model: pick.model, device: "cpu" };
      state.note = wrong("card", detail);
      return open();
    }
    asked = null;
    set({ step: "choose", note: wrong(kind, detail) });
  }

  return {
    start(touch) {
      helper = listen(loader(), fromLoader, (why) => {
        // Without its helper the page can do nothing but be loaded again.
        quit();
        set({ step: "none", why: [], note: wrong("broken", why) });
      });
      helper.postMessage({ do: "look", touch });
    },
    choose(name, device) {
      if (!["choose", "ready"].includes(state.step) || (way(name, device)?.verdict ?? "no") === "no") return;
      quit();
      set({ step: "choose", pick: { model: name, device }, note: null });
    },
    // Download what is missing, then open the model.
    go() {
      if (state.step !== "choose" || !state.pick) return;
      state.note = null;
      if (model(state.pick.model).whole) return open();
      set({ step: "getting" });
      helper.postMessage({ do: "get", model: state.pick.model });
    },
    pause() {
      if (state.step === "getting") helper.postMessage({ do: "pause" });
    },
    remove(name) {
      if (!model(name) || ["getting", "opening", "answering"].includes(state.step)) return;
      if (state.pick?.model === name) {
        quit();
        state.step = "choose";
      }
      helper.postMessage({ do: "remove", model: name });
    },
    ask(question) {
      if (state.step !== "ready" || !question.trim()) return false;
      asked = { question, answer: "" };
      state.note = null;
      send();
      return true;
    },
    stop() {
      if (state.step !== "answering") return;
      worker.postMessage({ do: "stop" });
      clearTimeout(hurry);
      // While it reads a long question it cannot hear; then it is started again.
      hurry = setTimeout(() => {
        finish();
        open();
      }, patience);
    },
    forget() {
      if (state.step !== "answering") turns.length = 0;
    },
  };
}

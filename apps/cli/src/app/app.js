"use strict";
const $ = (id) => document.getElementById(id);
const key = location.hash.slice(1);
const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};

// Texts are written in English here; the chosen language replaces them.
let texts = {}, language = "en";
const t = (text, values = {}) => (texts[text] || text).replace(/\{(\w+)\}/g, (all, name) => values[name] ?? all);
const number = (n, digits) => new Intl.NumberFormat(language, { minimumFractionDigits: digits, maximumFractionDigits: digits }).format(n);

async function speak() {
  const r = await get("language", { like: navigator.languages });
  texts = r.texts;
  language = r.code;
  document.documentElement.lang = language;
  document.documentElement.dir = language === "ar" ? "rtl" : "ltr";
  for (const e of document.querySelectorAll("[data-t]")) e.textContent = t(e.textContent);
  for (const name of ["placeholder", "aria-label"]) {
    for (const e of document.querySelectorAll(`[${name}]`)) e.setAttribute(name, t(e.getAttribute(name)));
  }
  $("language").replaceChildren(...r.all.map(([code, name]) => el("option", { value: code, textContent: name, selected: code === language })));
  $("language").onchange = async () => {
    await get("language", { choose: $("language").value });
    location.reload();
  };
  $("draft").hidden = language === "en";
}

async function call(path, body) {
  const r = await fetch("/api/" + path, {
    method: "POST",
    headers: { "x-langrad-key": key },
    body: JSON.stringify(body || {}),
  }).catch(() => { throw new Error(t("Langrad is not running. Start it again in the terminal.")); });
  if (!r.ok) throw new Error((await r.json()).error);
  return r;
}
const get = async (path, body) => (await call(path, body)).json();

let chat = null;       // number of the saved chat on screen
let temporary = false;
let turns = [];        // [{question, answer}]
let busy = false;
let projects = false;  // whether the projects are on screen

// ---- text with code blocks, lists and emphasis, built without HTML strings

function inline(into, text) {
  for (const part of text.split(/(`[^`]+`|\*\*[^*]+\*\*)/)) {
    if (/^`.+`$/.test(part)) into.append(el("code", { textContent: part.slice(1, -1) }));
    else if (/^\*\*.+\*\*$/.test(part)) into.append(el("strong", { textContent: part.slice(2, -2) }));
    else into.append(part);
  }
  return into;
}

function render(into, text) {
  into.replaceChildren();
  text.split(/^```/m).forEach((block, i) => {
    if (i % 2) {
      const code = block.slice(block.indexOf("\n") + 1);
      into.append(el("pre", {}, el("code", { textContent: block.includes("\n") ? code : "" })));
      return;
    }
    let list = null, para = [];
    const flush = () => {
      if (para.length) into.append(inline(el("p"), para.join("\n")));
      para = [];
    };
    for (const line of block.split("\n")) {
      const item = line.match(/^\s*(?:([-*])|(\d+)\.)\s+(.*)/);
      const head = line.match(/^#{1,6}\s+(.*)/);
      if (item) {
        flush();
        const kind = item[1] ? "UL" : "OL";
        if (!list || list.tagName !== kind) {
          list = el(kind);
          if (item[2]) list.start = Number(item[2]);
          into.append(list);
        }
        list.append(inline(el("li"), item[3]));
      } else if (!line.trim()) flush();
      else {
        if (head) { flush(); into.append(inline(el("h3"), head[1])); }
        else para.push(line);
        list = null;
      }
    }
    flush();
  });
}

// ---- conversation

function show() {
  const talk = $("talk");
  projects = false;
  $("ask").hidden = false;
  $("export").hidden = !turns.length;
  talk.replaceChildren();
  $("title").textContent = temporary ? t("Temporary chat") : turns[0]?.question || t("New chat");
  $("foot").textContent = temporary
    ? t("Temporary: nothing from this chat is saved.")
    : t("Runs on this computer. Answers can be wrong.");
  if (!turns.length) {
    const hello = el("div", { className: "hello" },
      el("h2", { textContent: temporary ? t("This chat leaves no trace") : t("What do you need?") }),
      el("p", { textContent: temporary
        ? t("Messages, corrections and notes are not saved, and your memory is not used.")
        : t("The model runs on this computer, even without internet. If an answer is wrong, correct it, and choose whether your worker may learn from it.") }));
    if (!temporary) {
      for (const idea of [t("Explain Rust ownership with a small example"), t("Write a short email asking to move a meeting to Friday"), t("What is the difference between a stack and a queue?")]) {
        hello.append(el("button", { type: "button", textContent: idea, onclick: () => send(idea) }));
      }
    }
    talk.append(hello);
  }
  turns.forEach((t, i) => {
    mine(t.question);
    const body = reply(t.answer);
    tools(body, t, i === turns.length - 1);
  });
  talk.scrollTop = talk.scrollHeight;
}

const mine = (text) => $("talk").append(el("div", { className: "me" }, el("div", { textContent: text })));

function reply(text) {
  const body = el("div");
  render(body, text);
  $("talk").append(el("article", { className: "reply" }, body));
  return body;
}

function tools(body, turn, last, info) {
  const bar = el("div", { className: "tools" });
  const button = (name, act) => {
    const b = el("button", { type: "button", textContent: name });
    b.onclick = () => act(b);
    bar.append(b);
  };
  button(t("Copy"), async (b) => {
    await navigator.clipboard.writeText(turn.answer);
    b.textContent = t("Copied");
    setTimeout(() => (b.textContent = t("Copy")), 1500);
  });
  if (last) button(t("Try again"), () => !busy && send(turn.question, true));
  if (!temporary) button(t("Correct"), () => fix(bar, turn));
  if (info) bar.append(el("span", { textContent: info }));
  body.parentNode.append(bar);
}

function fix(bar, turn) {
  const old = bar.parentNode.querySelector(".fix");
  if (old) return old.remove();
  const text = el("textarea", { value: turn.answer });
  const may = el("input", { type: "checkbox" });
  const told = el("p", { className: "told" });
  const form = el("form", { className: "fix" },
    el("label", {}, t("What should the answer have been?"), text),
    el("label", { className: "check" }, may, t("My worker may learn from this on this computer")),
    el("button", { textContent: t("Save correction") }), told);
  form.onsubmit = async (e) => {
    e.preventDefault();
    try {
      const r = await get("correct", { who: $("who").value, question: turn.question, wrong: turn.answer, right: text.value, may_train: may.checked });
      form.replaceChildren(el("p", { className: "told", textContent: t("Correction {n} is saved.", { n: r.id }) + " " + (may.checked ? t("Your worker may use it the next time it trains.") : t("It will not be used for training.")) }));
    } catch (err) {
      told.textContent = err.message;
      told.className = "told wrong";
    }
  };
  bar.after(form);
  text.focus({ preventScroll: true });
  form.scrollIntoView({ block: "nearest" });
}

function working(on) {
  busy = on;
  $("send").textContent = on ? t("Stop") : t("Send");
  $("who").disabled = on || (!projects && turns.length > 0);
}

async function send(question, again = false) {
  if (busy) return;
  const at = [chat, temporary];
  const here = () => at[0] === chat && at[1] === temporary;
  const before = turns;
  if (again) turns = turns.slice(0, -1);
  show();
  if (!turns.length) $("talk").replaceChildren();
  mine(question);
  const body = reply("");
  body.classList.add("live");
  working(true);
  const talk = $("talk");
  talk.scrollTop = talk.scrollHeight;
  let text = "", info = "", note = "", failed = null;
  try {
    await stream("send", { chat, temporary, who: $("who").value, question, again, turns: temporary ? turns : [] }, (messages) => {
      const near = talk.scrollHeight - talk.scrollTop - talk.clientHeight < 80;
      for (const m of messages) {
        if (m.loading) note = t("Starting the model. This takes a few seconds the first time.");
        if (m.text) text += m.text;
        if (m.error) failed = m.error;
        if (m.done) {
          chat = m.chat;
          const parts = [t("{n} tokens a second, on this computer", { n: number(m.tokens_per_second, 0) })];
          if (m.finish === "length") parts.push(t("Cut off at the length limit"));
          if (m.finish === "cancelled") parts.push(t("Stopped"));
          if (m.left_out) parts.push(t("Oldest messages that no longer fit: {n}", { n: m.left_out }));
          info = parts.join(" · ");
        }
      }
      render(body, text);
      if (!text && note) body.append(el("p", { className: "told", textContent: note }));
      if (near) talk.scrollTop = talk.scrollHeight;
    });
    if (!info && !failed) failed = t("The answer was interrupted.");
  } catch (err) {
    failed = err.message;
  }
  body.classList.remove("live");
  if (failed) {
    turns = before;
    body.parentNode.append(el("p", { className: "told wrong", textContent: failed }));
    if (!again) $("text").value = question;
  } else {
    const turn = { question, answer: text };
    turns = [...turns, turn];
    talk.querySelectorAll(".tools button").forEach((b) => b.textContent === t("Try again") && b.remove());
    tools(body, turn, true, info);
    if (!temporary) $("title").textContent = turns[0].question;
    $("export").hidden = false;
    talk.scrollTop = talk.scrollHeight;
  }
  working(false);
  chats();
}

function start(temp) {
  if (busy) return;
  [chat, temporary, turns] = [null, temp, []];
  show();
  working(false);
  chats();
  $("side").classList.remove("show");
  $("text").focus();
}

// ---- projects

// Calls `on` for every message of a streamed reply.
async function stream(path, body, on) {
  const reader = (await call(path, body)).body.pipeThrough(new TextDecoderStream()).getReader();
  let rest = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    const lines = (rest + value).split("\n");
    rest = lines.pop();
    on(lines.map((l) => JSON.parse(l)));
  }
}

const states = () => ({ proposed: t("Waiting for you"), applying: t("Partly applied"), applied: t("In use"), undone: t("Undone"), rejected: t("Refused") });

function changeCard(c) {
  const card = el("article", { className: "change" });
  const told = el("p", { className: "told", role: "status" });
  const bar = el("div", { className: "acts" });
  const act = (name, path, body, quiet) => {
    const b = el("button", { type: "button", textContent: name, className: quiet ? "quiet" : "" });
    b.onclick = async () => {
      bar.querySelectorAll("button").forEach((x) => (x.disabled = true));
      try {
        const next = changeCard(await get(path, { change: c.id, ...body }));
        card.replaceWith(next);
        next.querySelector("button")?.focus({ preventScroll: true });
      } catch (err) {
        told.textContent = err.message;
        told.className = "told wrong";
        bar.querySelectorAll("button").forEach((x) => (x.disabled = false));
      }
    };
    bar.append(b);
  };
  if (c.state === "proposed") {
    act(t("Use this change"), "apply", { approval: c.approval });
    act(t("Refuse"), "reject", {}, true);
  }
  if (c.state === "applying") act(t("Finish"), "apply", { approval: c.approval });
  if (c.state === "applied" || c.state === "applying") act(t("Undo"), "undo", {}, true);
  const diff = el("pre", { className: "diff", tabIndex: 0 });
  for (const line of c.diff.trimEnd().split("\n").filter((l) => !l.startsWith("--- "))) {
    diff.append(el("span", { className: line.startsWith("+++ ") ? "file" : line[0] === "+" ? "add" : line[0] === "-" ? "cut" : "", textContent: line.replace(/^\+\+\+ /, "") + "\n" }));
  }
  const names = (tests) => tests.map((t) => t.split(" ").pop()).join(", ");
  card.append(
    el("h3", {}, el("code", { textContent: c.function }), ` · ${c.file}`),
    el("p", { className: "told", textContent: `${states()[c.state]} · ${c.worker} · ${c.workspace}` }),
    diff,
    el("p", { className: "told", textContent: t("Now passes in the closed copy: {tests}", { tests: names(c.fixed) }) }));
  if (c.remaining.length) card.append(el("p", { className: "told wrong", textContent: t("Still fails: {tests}", { tests: names(c.remaining) }) }));
  for (const d of c.doubts) card.append(el("p", { className: "told look", textContent: t("Look at this: {text}", { text: d.replaceAll("`", "") }) }));
  if (c.state === "applied") bar.append(learnButton(c, told));
  card.append(bar, told);
  return card;
}

// After the user wrote a better version by hand.
function learnButton(c, told) {
  const b = el("button", { type: "button", className: "quiet", textContent: t("I wrote a better version") });
  b.onclick = () => {
    const may = el("input", { type: "checkbox" });
    const save = el("button", { type: "button", textContent: t("Save my version as a correction") });
    save.onclick = async () => {
      try {
        const r = await get("learn", { change: c.id, may_train: may.checked });
        told.className = "told";
        told.textContent = !r.ids.length ? t("Your project still has the worker's version, so there is nothing to correct.")
          : t("Correction {n} is saved.", { n: r.ids.join(", ") }) + " " + (may.checked ? t("Your worker may use it the next time it trains.") : t("It will not be used for training."));
      } catch (err) {
        told.textContent = err.message;
        told.className = "told wrong";
      }
    };
    b.replaceWith(el("div", { className: "learn" },
      el("p", { className: "told", textContent: t("Change the function in your editor first. Langrad then compares it with the worker's version.") }),
      el("label", { className: "check" }, may, t("My worker may learn from this on this computer")), save));
  };
  return b;
}

async function showProjects() {
  if (busy) return;
  [chat, temporary, turns, projects] = [null, false, [], true];
  $("side").classList.remove("show");
  $("title").textContent = t("Projects");
  $("ask").hidden = true;
  $("export").hidden = true;
  working(false);
  const folder = el("input", { id: "folder", placeholder: "/Users/you/my-project", spellcheck: false, required: true });
  const usual = "Fix the failing tests"; // the model is asked in English
  const goal = el("input", { id: "goal", value: t(usual), required: true });
  const pick = el("button", { type: "button", className: "quiet", textContent: t("Choose") });
  const go = el("button", { textContent: t("Start") });
  const log = el("ol", { className: "steps", ariaLive: "polite" });
  const result = el("div", { className: "result" });
  const old = el("div");
  const form = el("form", { className: "job" },
    el("label", { htmlFor: "folder", textContent: t("Folder of the Rust project") }), el("div", { className: "line" }, folder, pick),
    el("label", { htmlFor: "goal", textContent: t("What should be done? Functions you name are tried first") }), goal, go);
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: t("Repair a project") }),
      el("p", { textContent: t("Your worker works in a closed copy, without internet. Your project changes only when you say yes.") })),
    form, log, result, old);
  $("talk").scrollTop = 0;
  const list = async (except) => {
    const all = (await get("changes")).filter((c) => c.id !== except);
    old.replaceChildren(...(all.length ? [el("h2", { textContent: t("Earlier changes") }), ...all.map(changeCard)] : []));
  };
  pick.onclick = async () => {
    pick.disabled = true;
    try {
      const r = await get("folder");
      if (r.path) folder.value = r.path;
    } catch (err) {
      result.replaceChildren(el("p", { className: "told wrong", textContent: err.message }));
    }
    pick.disabled = false;
  };
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (busy) return void call("stop");
    working(true);
    go.textContent = t("Stop");
    log.replaceChildren();
    result.replaceChildren();
    const step = (text) => {
      log.querySelector(".live")?.classList.remove("live");
      log.append(el("li", { className: "live", textContent: text }));
    };
    let last = null;
    try {
      await stream("repair", { who: $("who").value, workspace: folder.value, goal: goal.value === t(usual) ? usual : goal.value }, (messages) => {
        for (const m of messages) {
          if (m.loading) step(t("Starting the model"));
          if (m.step) step(m.step.trim());
          if (m.done || m.error) last = m;
        }
      });
    } catch (err) {
      last = { error: err.message };
    }
    log.querySelector(".live")?.classList.remove("live");
    const say = (text, wrong) => result.replaceChildren(el("p", { className: "told" + (wrong ? " wrong" : ""), textContent: text }));
    if (last?.change) result.replaceChildren(changeCard(last.change));
    else if (last?.nothing_fails) say(t("All tests already pass, so there is nothing to repair."));
    else if (last?.gave_up) say(t("No repair found: {reason}. Your project was not changed.", { reason: last.gave_up }), true);
    else if (last?.error === "stopped") say(t("Stopped. Your project was not changed."));
    else say(last?.error || t("The work was interrupted. Your project was not changed."), true);
    go.textContent = t("Start");
    working(false);
    if (projects) list(last?.change?.id).catch(() => {});
  };
  chats();
  await list();
}

// ---- workers, versions and corrections

// Buttons that act on the server, then draw the page again.
function action(name, path, body, after, { quiet = true, sure = "" } = {}) {
  const b = el("button", { type: "button", textContent: name, className: quiet ? "quiet" : "" });
  b.onclick = async () => {
    if (sure && b.textContent !== sure) {
      b.textContent = sure;
      setTimeout(() => (b.textContent = name), 3000);
      return;
    }
    b.disabled = true;
    try {
      await get(path, typeof body === "function" ? body() : body);
      await after();
    } catch (err) {
      b.disabled = false;
      b.parentNode.append(el("p", { className: "told wrong", role: "alert", textContent: err.message }));
    }
  };
  return b;
}

const said = (text, look) => el("p", { className: "told" + (look ? " look" : ""), textContent: text });

function modelCard(m, after) {
  const told = said(`${number(m.bytes / 1e9, 1)} GB · ${m.license}` + (m.installed ? " · " + t("Installed") : ""));
  const card = el("article", { className: "change" }, el("h3", { textContent: m.name }), told);
  if (m.installed) return card;
  const go = el("button", { type: "button", textContent: t("Download") });
  go.onclick = async () => {
    if (go.textContent === t("Stop")) return void call("stop");
    if (busy) return;
    working(true);
    go.textContent = t("Stop");
    const bar = el("progress", { max: 100, value: 0, ariaLabel: t("Download") });
    told.after(bar);
    let last = null;
    try {
      await stream("install", { model: m.name }, (messages) => {
        for (const x of messages) {
          if (x.percent) { bar.value = x.percent; told.textContent = `${x.percent}% · ${number(m.bytes / 1e9, 1)} GB`; }
          if (x.done || x.error) last = x;
        }
      });
    } catch (err) { last = { error: err.message }; }
    working(false);
    if (last?.done) return after();
    bar.remove();
    go.textContent = t("Download");
    told.textContent = last?.error === "stopped" ? t("Stopped. Nothing was installed.") : last?.error || t("The download was interrupted.");
  };
  card.append(el("div", { className: "acts" }, go));
  return card;
}

function workerCard(w, after) {
  const name = (n) => (n ? t("Version {n}", { n }) : t("Untrained model"));
  const card = el("article", { className: "change" }, el("h3", { textContent: w.name }),
    said(`${t("In use")}: ${name(w.using)} · ${w.model}`));
  const r = w.report;
  if (r) {
    card.append(said([t("Last night it learned from {n} corrections.", { n: r.learned_from }),
      t("Test tasks solved out of {total}: {before} before, {after} with version {n}.", { total: r.total, before: r.old_passed, after: r.new_passed, n: r.new_version }),
      { better: t("That is unlikely to be luck."), worse: t("That is worse, so it was refused.") }[r.verdict] || t("The difference could be luck.")].join(" ")));
    if (r.general) card.append(said(t("General questions right out of {total}: {before} before, {after} now.", { total: r.general.total, before: r.general.old_right, after: r.general.new_right }) + (r.general.damaged ? " " + t("This training made other answers worse.") : ""), r.general.damaged));
  }
  for (const v of [...w.versions].reverse()) {
    const bar = el("div", { className: "line version" }, el("span", { textContent: name(v.number) + (v.active ? " · " + t("In use") : v.rejected ? " · " + t("Refused") : "") }), el("small", { textContent: v.note }));
    if (!v.active && !v.rejected) {
      bar.append(action(t("Use"), "keep", { worker: w.name, version: v.number }, after),
        action(t("Refuse"), "version-reject", { worker: w.name, version: v.number }, after, { sure: t("Erase this version?") }));
    }
    card.append(bar);
  }
  if (w.using) card.append(el("div", { className: "acts" }, action(t("Undo the last choice"), "version-undo", { worker: w.name }, after)));
  if (!w.versions.length) card.append(said(t("Not trained yet. Correct its answers and allow it to learn from them.")));
  return card;
}

function correctionCard(c, after) {
  const state = c.status === "waiting" ? t("Waiting for your review") : c.status === "rejected" ? t("Refused") : c.may_train ? t("May be used for training") : t("Approved, but not for training");
  const may = el("input", { type: "checkbox", checked: c.may_train });
  const bar = el("div", { className: "acts" });
  bar.append(action(t("Save"), "correction-approve", () => ({ id: c.id, may_train: may.checked }), after, { quiet: false }));
  if (c.status !== "rejected") bar.append(action(t("Refuse"), "correction-reject", { id: c.id }, after));
  bar.append(action(t("Erase"), "correction-forget", { id: c.id }, after, { sure: t("Erase for good?") }));
  const part = (title, text) => { const body = el("div"); render(body, text); return [el("h4", { textContent: title }), body]; };
  return el("details", { className: "change reply" },
    el("summary", {}, el("span", { textContent: c.prompt.split("\n")[0].slice(0, 90) }), el("small", { textContent: state })),
    ...part(t("Question"), c.prompt), ...part(t("Wrong answer"), c.wrong), ...part(t("Right answer"), c.right),
    el("label", { className: "check" }, may, t("My worker may learn from this on this computer")), bar);
}

async function showWorkers() {
  if (busy) return;
  [chat, temporary, turns, projects] = [null, false, [], true];
  $("side").classList.remove("show");
  $("title").textContent = t("Workers");
  $("ask").hidden = true;
  $("export").hidden = true;
  working(false);
  const [models, workers, corrections] = await Promise.all([get("models"), get("workers"), get("corrections")]);
  const here = $("talk");
  const again = async () => { const at = here.scrollTop; await fillWho(); await showWorkers(); here.scrollTop = at; };
  const ready = models.filter((m) => m.installed);
  const parts = [];
  if (!ready.length) {
    parts.push(el("div", { className: "intro" }, el("h2", { textContent: t("First, get a model") }),
      el("p", { textContent: t("It is downloaded once and then runs on this computer, also without internet. The larger one gives better answers and needs a computer with 16 GB of memory.") })));
  } else {
    parts.push(el("div", { className: "intro" }, el("h2", { textContent: t("Your workers") }),
      el("p", { textContent: t("A worker learns only from corrections you allow. You choose which version it uses, and can always go back.") })));
    parts.push(...workers.map((w) => workerCard(w, again)));
    const name = el("input", { id: "worker-name", placeholder: "developer", required: true, maxLength: 40 });
    const from = el("select", { id: "worker-model", ariaLabel: t("Starts from") }, ...ready.map((m) => el("option", { value: m.name, textContent: m.name })));
    const told = el("p", { className: "told wrong", role: "alert" });
    const form = el("form", { className: "job" }, el("label", { htmlFor: "worker-name", textContent: t("New worker") }),
      el("div", { className: "line" }, name, from, el("button", { textContent: t("Create") })), told);
    form.onsubmit = async (e) => {
      e.preventDefault();
      try {
        await get("worker-new", { name: name.value.trim(), model: from.value });
        await again();
      } catch (err) { told.textContent = err.message; }
    };
    parts.push(form);
    parts.push(el("h2", { textContent: t("Corrections") }));
    parts.push(...(corrections.length ? corrections.map((c) => correctionCard(c, again)) : [said(t("None yet. Use Correct under an answer, or change a repair in your editor."))]));
    parts.push(el("h2", { textContent: t("Models") }));
  }
  parts.push(...models.map((m) => modelCard(m, again)));
  here.replaceChildren(...parts);
  here.scrollTop = 0;
  chats();
}

async function fillWho() {
  const all = await get("who");
  const old = $("who").value;
  $("who").replaceChildren(...all.map((w) => el("option", { value: w.id, textContent: w.name })));
  if (all.some((w) => w.id === old)) $("who").value = old;
  return all.length;
}

function save(name, text) {
  const link = el("a", { href: URL.createObjectURL(new Blob([text], { type: "text/markdown" })), download: name });
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10000);
}

// ---- saved chats and notes

async function chats() {
  const all = await get("chats", { words: $("search").value });
  const nav = $("chats");
  nav.replaceChildren();
  if (!all.length) nav.append(el("div", { className: "none", textContent: $("search").value ? t("Nothing found") : t("Your chats will be listed here") }));
  for (const c of all) {
    const drop = el("button", { className: "drop", textContent: t("Erase"), ariaLabel: t("Erase") + ": " + c.title });
    drop.onclick = async () => {
      if (busy) return;
      if (!drop.classList.contains("sure")) {
        drop.classList.add("sure");
        drop.textContent = t("Erase for good?");
        setTimeout(() => { drop.classList.remove("sure"); drop.textContent = t("Erase"); }, 3000);
        return;
      }
      await get("forget", { chat: c.id });
      if (c.id === chat) start(false); else chats();
    };
    const open = el("button", { className: "open", textContent: c.title, title: c.title });
    open.onclick = async () => {
      if (busy) return;
      const r = await get("open", { chat: c.id });
      [chat, temporary, turns] = [c.id, false, r.exchanges];
      const who = "worker:" + r.worker;
      if (r.worker && [...$("who").options].some((o) => o.value === who)) $("who").value = who;
      show();
      working(false);
      chats();
      $("side").classList.remove("show");
    };
    nav.append(el("div", { className: "row" + (c.id === chat ? " on" : "") }, open, drop));
  }
}

async function notes() {
  const all = await get("notes");
  $("note-list").replaceChildren(...all.map((n) => el("li", {}, el("span", { textContent: n.text }),
    el("button", { className: "quiet", type: "button", textContent: t("Erase"), onclick: async () => { await get("note-forget", { note: n.id }); notes(); } }))));
}

// Opening the address of a newer start in the same tab only changes the key.
addEventListener("hashchange", () => location.reload());

$("ask").onsubmit = (e) => {
  e.preventDefault();
  if (busy) return void call("stop");
  const text = $("text").value.trim();
  if (!text) return;
  $("text").value = "";
  $("text").style.height = "";
  send(text);
};
$("text").onkeydown = (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    if (!busy) $("ask").requestSubmit();
  }
};
$("text").oninput = () => {
  $("text").style.height = "";
  $("text").style.height = $("text").scrollHeight + "px";
};
$("new").onclick = () => start(false);
$("temp").onclick = () => start(true);
$("workers").onclick = () => showWorkers().catch((err) => $("talk").append(el("p", { className: "told wrong", textContent: err.message })));
$("projects").onclick = () => showProjects().catch((err) => $("talk").append(el("p", { className: "told wrong", textContent: err.message })));
$("export").onclick = () => save((turns[0].question.replace(/[^\p{L}\p{N}]+/gu, "-").slice(0, 40) || "chat") + ".md",
  turns.map((t) => `## You\n\n${t.question}\n\n## Langrad\n\n${t.answer}\n`).join("\n"));
$("search").oninput = () => chats();
$("menu").onclick = () => $("side").classList.toggle("show");
$("talk").onclick = () => $("side").classList.remove("show");
$("notes-open").onclick = () => { notes(); $("notes").showModal(); };
$("notes-close").onclick = () => $("notes").close();
$("note-form").onsubmit = async (e) => {
  e.preventDefault();
  if (!$("note-text").value.trim()) return;
  await get("note", { text: $("note-text").value });
  $("note-text").value = "";
  notes();
};

(async () => {
  try {
    await speak();
    const count = await fillWho();
    start(false);
    if (!count) await showWorkers();
  } catch (err) {
    $("talk").replaceChildren(el("p", { className: "wrong", textContent: err.message }));
  }
})();

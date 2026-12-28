"use strict";
const $ = (id) => document.getElementById(id);
const key = location.hash.slice(1);
const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};

async function call(path, body) {
  const r = await fetch("/api/" + path, {
    method: "POST",
    headers: { "x-langrad-key": key },
    body: JSON.stringify(body || {}),
  }).catch(() => { throw new Error("Langrad is not running. Start it again in the terminal."); });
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
  $("title").textContent = temporary ? "Temporary chat" : turns[0]?.question || "New chat";
  $("foot").textContent = temporary
    ? "Temporary: nothing from this chat is saved."
    : "Runs on this computer. Answers can be wrong.";
  if (!turns.length) {
    const hello = el("div", { className: "hello" },
      el("h2", { textContent: temporary ? "This chat leaves no trace" : "What do you need?" }),
      el("p", { textContent: temporary
        ? "Messages, corrections and notes are not saved, and your memory is not used."
        : "The model runs on this computer, even without internet. If an answer is wrong, correct it, and choose whether your worker may learn from it." }));
    if (!temporary) {
      for (const idea of ["Explain Rust ownership with a small example", "Write a short email asking to move a meeting to Friday", "What is the difference between a stack and a queue?"]) {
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
  button("Copy", async (b) => {
    await navigator.clipboard.writeText(turn.answer);
    b.textContent = "Copied";
    setTimeout(() => (b.textContent = "Copy"), 1500);
  });
  if (last) button("Try again", () => !busy && send(turn.question, true));
  if (!temporary) button("Correct", () => fix(bar, turn));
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
    el("label", {}, "What should the answer have been?", text),
    el("label", { className: "check" }, may, "My worker may learn from this on this computer"),
    el("button", { textContent: "Save correction" }), told);
  form.onsubmit = async (e) => {
    e.preventDefault();
    try {
      const r = await get("correct", { who: $("who").value, question: turn.question, wrong: turn.answer, right: text.value, may_train: may.checked });
      form.replaceChildren(el("p", { className: "told", textContent: `Correction ${r.id} saved. ` + (may.checked ? "Your worker may use it the next time it trains." : "It will not be used for training.") }));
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
  $("send").textContent = on ? "Stop" : "Send";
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
        if (m.loading) note = "Starting the model. This takes a few seconds the first time.";
        if (m.text) text += m.text;
        if (m.error) failed = m.error;
        if (m.done) {
          chat = m.chat;
          info = `${m.tokens_per_second.toFixed(0)} tokens a second, on this computer`;
          if (m.finish === "length") info += ". Cut off at the length limit";
          if (m.finish === "cancelled") info += ". Stopped";
          if (m.left_out) info += `. The ${m.left_out} oldest messages no longer fit`;
        }
      }
      render(body, text);
      if (!text && note) body.append(el("p", { className: "told", textContent: note }));
      if (near) talk.scrollTop = talk.scrollHeight;
    });
    if (!info && !failed) failed = "The answer was interrupted.";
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
    talk.querySelectorAll(".tools button").forEach((b) => b.textContent === "Try again" && b.remove());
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

const words = { proposed: "Waiting for you", applying: "Partly applied", applied: "In use", undone: "Undone", rejected: "Refused" };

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
    act("Use this change", "apply", { approval: c.approval });
    act("Refuse", "reject", {}, true);
  }
  if (c.state === "applying") act("Finish", "apply", { approval: c.approval });
  if (c.state === "applied" || c.state === "applying") act("Undo", "undo", {}, true);
  const diff = el("pre", { className: "diff", tabIndex: 0 });
  for (const line of c.diff.trimEnd().split("\n").filter((l) => !l.startsWith("--- "))) {
    diff.append(el("span", { className: line.startsWith("+++ ") ? "file" : line[0] === "+" ? "add" : line[0] === "-" ? "cut" : "", textContent: line.replace(/^\+\+\+ /, "") + "\n" }));
  }
  const names = (tests) => tests.map((t) => t.split(" ").pop()).join(", ");
  card.append(
    el("h3", {}, el("code", { textContent: c.function }), ` in ${c.file}`),
    el("p", { className: "told", textContent: `${words[c.state]}. By ${c.worker}, in ${c.workspace}` }),
    diff,
    el("p", { className: "told", textContent: `Now passes in the closed copy: ${names(c.fixed)}` }));
  if (c.remaining.length) card.append(el("p", { className: "told wrong", textContent: `Still fails: ${names(c.remaining)}` }));
  for (const d of c.doubts) card.append(el("p", { className: "told look", textContent: "Look at this: " + d.replaceAll("`", "") }));
  if (c.state === "applied") bar.append(learnButton(c, told));
  card.append(bar, told);
  return card;
}

// After the user wrote a better version by hand.
function learnButton(c, told) {
  const b = el("button", { type: "button", className: "quiet", textContent: "I wrote a better version" });
  b.onclick = () => {
    const may = el("input", { type: "checkbox" });
    const save = el("button", { type: "button", textContent: "Save my version as a correction" });
    save.onclick = async () => {
      try {
        const r = await get("learn", { change: c.id, may_train: may.checked });
        told.className = "told";
        told.textContent = !r.ids.length ? "Your project still has the worker's version, so there is nothing to correct."
          : `Saved as correction ${r.ids.join(" and ")}. ` + (may.checked ? "Your worker may use it the next time it trains." : "It will not be used for training.");
      } catch (err) {
        told.textContent = err.message;
        told.className = "told wrong";
      }
    };
    b.replaceWith(el("div", { className: "learn" },
      el("p", { className: "told", textContent: "Change the function in your editor first. Langrad then compares it with the worker's version." }),
      el("label", { className: "check" }, may, "My worker may learn from this on this computer"), save));
  };
  return b;
}

async function showProjects() {
  if (busy) return;
  [chat, temporary, turns, projects] = [null, false, [], true];
  $("side").classList.remove("show");
  $("title").textContent = "Projects";
  $("ask").hidden = true;
  $("export").hidden = true;
  working(false);
  const folder = el("input", { id: "folder", placeholder: "/Users/you/my-project", spellcheck: false, required: true });
  const goal = el("input", { id: "goal", value: "Fix the failing tests", required: true });
  const pick = el("button", { type: "button", className: "quiet", textContent: "Choose" });
  const go = el("button", { textContent: "Start" });
  const log = el("ol", { className: "steps", ariaLive: "polite" });
  const result = el("div", { className: "result" });
  const old = el("div");
  const form = el("form", { className: "job" },
    el("label", { htmlFor: "folder", textContent: "Folder of the Rust project" }), el("div", { className: "line" }, folder, pick),
    el("label", { htmlFor: "goal", textContent: "What should be done? Functions you name are tried first" }), goal, go);
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: "Repair a project" }),
      el("p", { textContent: "Your worker works in a closed copy, without internet. Your project changes only when you say yes." })),
    form, log, result, old);
  $("talk").scrollTop = 0;
  const list = async (except) => {
    const all = (await get("changes")).filter((c) => c.id !== except);
    old.replaceChildren(...(all.length ? [el("h2", { textContent: "Earlier changes" }), ...all.map(changeCard)] : []));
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
    go.textContent = "Stop";
    log.replaceChildren();
    result.replaceChildren();
    const step = (text) => {
      log.querySelector(".live")?.classList.remove("live");
      log.append(el("li", { className: "live", textContent: text }));
    };
    let last = null;
    try {
      await stream("repair", { who: $("who").value, workspace: folder.value, goal: goal.value }, (messages) => {
        for (const m of messages) {
          if (m.loading) step("starting the model");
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
    else if (last?.nothing_fails) say("All tests already pass, so there is nothing to repair.");
    else if (last?.gave_up) say(`No repair found: ${last.gave_up}. Your project was not changed.`, true);
    else if (last?.error === "stopped") say("Stopped. Your project was not changed.");
    else say(last?.error || "The work was interrupted. Your project was not changed.", true);
    go.textContent = "Start";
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
  const told = said(`${(m.bytes / 1e9).toFixed(1)} GB, licence ${m.license}` + (m.installed ? ". Installed" : ""));
  const card = el("article", { className: "change" }, el("h3", { textContent: m.name }), told);
  if (m.installed) return card;
  const go = el("button", { type: "button", textContent: "Download" });
  go.onclick = async () => {
    if (go.textContent === "Stop") return void call("stop");
    if (busy) return;
    working(true);
    go.textContent = "Stop";
    const bar = el("progress", { max: 100, value: 0, ariaLabel: "Download" });
    told.after(bar);
    let last = null;
    try {
      await stream("install", { model: m.name }, (messages) => {
        for (const x of messages) {
          if (x.percent) { bar.value = x.percent; told.textContent = `${x.percent}% of ${(m.bytes / 1e9).toFixed(1)} GB`; }
          if (x.done || x.error) last = x;
        }
      });
    } catch (err) { last = { error: err.message }; }
    working(false);
    if (last?.done) return after();
    bar.remove();
    go.textContent = "Download";
    told.textContent = last?.error === "stopped" ? "Stopped. Nothing was installed." : last?.error || "The download was interrupted.";
  };
  card.append(el("div", { className: "acts" }, go));
  return card;
}

function workerCard(w, after) {
  const name = (n) => (n ? `version ${n}` : "the untrained model");
  const card = el("article", { className: "change" }, el("h3", { textContent: w.name }),
    said(`Uses ${name(w.using)}. Starts from ${w.model}`));
  const r = w.report;
  if (r) {
    card.append(said(`Last night: learned from ${r.learned_from} corrections. Test tasks solved: ${r.old_passed} of ${r.total} before, ${r.new_passed} with version ${r.new_version}. ` +
      ({ better: "That is unlikely to be luck.", worse: "That is worse, so it was refused." }[r.verdict] || "The difference could be luck.")));
    if (r.general) card.append(said(`General questions: ${r.general.old_right} of ${r.general.total} right before, ${r.general.new_right} now.` + (r.general.damaged ? " This training made other answers worse." : ""), r.general.damaged));
  }
  for (const v of [...w.versions].reverse()) {
    const bar = el("div", { className: "line version" }, el("span", { textContent: `Version ${v.number}` + (v.active ? ", in use" : v.rejected ? ", refused" : "") }), el("small", { textContent: v.note }));
    if (!v.active && !v.rejected) {
      bar.append(action("Use", "keep", { worker: w.name, version: v.number }, after),
        action("Refuse", "version-reject", { worker: w.name, version: v.number }, after, { sure: "Erase this version?" }));
    }
    card.append(bar);
  }
  if (w.using) card.append(el("div", { className: "acts" }, action("Undo the last choice", "version-undo", { worker: w.name }, after)));
  if (!w.versions.length) card.append(said("Not trained yet. Correct its answers and allow it to learn from them."));
  return card;
}

function correctionCard(c, after) {
  const state = c.status === "waiting" ? "Waiting for your review" : c.status === "rejected" ? "Refused" : c.may_train ? "May be used for training" : "Approved, but not for training";
  const may = el("input", { type: "checkbox", checked: c.may_train });
  const bar = el("div", { className: "acts" });
  bar.append(action("Save", "correction-approve", () => ({ id: c.id, may_train: may.checked }), after, { quiet: false }));
  if (c.status !== "rejected") bar.append(action("Refuse", "correction-reject", { id: c.id }, after));
  bar.append(action("Erase", "correction-forget", { id: c.id }, after, { sure: "Erase for good?" }));
  const part = (title, text) => { const body = el("div"); render(body, text); return [el("h4", { textContent: title }), body]; };
  return el("details", { className: "change reply" },
    el("summary", {}, el("span", { textContent: c.prompt.split("\n")[0].slice(0, 90) }), el("small", { textContent: state })),
    ...part("Question", c.prompt), ...part("Wrong answer", c.wrong), ...part("Right answer", c.right),
    el("label", { className: "check" }, may, "My worker may learn from this on this computer"), bar);
}

async function showWorkers() {
  if (busy) return;
  [chat, temporary, turns, projects] = [null, false, [], true];
  $("side").classList.remove("show");
  $("title").textContent = "Workers";
  $("ask").hidden = true;
  $("export").hidden = true;
  working(false);
  const [models, workers, corrections] = await Promise.all([get("models"), get("workers"), get("corrections")]);
  const here = $("talk");
  const at = here.scrollTop;
  const again = async () => { await fillWho(); await showWorkers(); here.scrollTop = at; };
  const ready = models.filter((m) => m.installed);
  const parts = [];
  if (!ready.length) {
    parts.push(el("div", { className: "intro" }, el("h2", { textContent: "First, get a model" }),
      el("p", { textContent: "It is downloaded once and then runs on this computer, also without internet. The larger one gives better answers and needs a computer with 16 GB of memory." })));
  } else {
    parts.push(el("div", { className: "intro" }, el("h2", { textContent: "Your workers" }),
      el("p", { textContent: "A worker learns only from corrections you allow. You choose which version it uses, and can always go back." })));
    parts.push(...workers.map((w) => workerCard(w, again)));
    const name = el("input", { id: "worker-name", placeholder: "developer", required: true, maxLength: 40 });
    const from = el("select", { id: "worker-model", ariaLabel: "Starts from" }, ...ready.map((m) => el("option", { value: m.name, textContent: m.name })));
    const told = el("p", { className: "told wrong", role: "alert" });
    const form = el("form", { className: "job" }, el("label", { htmlFor: "worker-name", textContent: "New worker" }),
      el("div", { className: "line" }, name, from, el("button", { textContent: "Create" })), told);
    form.onsubmit = async (e) => {
      e.preventDefault();
      try {
        await get("worker-new", { name: name.value.trim(), model: from.value });
        await again();
      } catch (err) { told.textContent = err.message; }
    };
    parts.push(form);
    parts.push(el("h2", { textContent: "Corrections" }));
    parts.push(...(corrections.length ? corrections.map((c) => correctionCard(c, again)) : [said("None yet. Use Correct under an answer, or change a repair in your editor.")]));
    parts.push(el("h2", { textContent: "Models" }));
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
  if (!all.length) nav.append(el("div", { className: "none", textContent: $("search").value ? "Nothing found" : "Your chats will be listed here" }));
  for (const c of all) {
    const drop = el("button", { className: "drop", textContent: "Erase", ariaLabel: "Erase " + c.title });
    drop.onclick = async () => {
      if (busy) return;
      if (!drop.classList.contains("sure")) {
        drop.classList.add("sure");
        drop.textContent = "Erase for good?";
        setTimeout(() => { drop.classList.remove("sure"); drop.textContent = "Erase"; }, 3000);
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
    el("button", { className: "quiet", type: "button", textContent: "Erase", onclick: async () => { await get("note-forget", { note: n.id }); notes(); } }))));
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
    const count = await fillWho();
    start(false);
    if (!count) await showWorkers();
  } catch (err) {
    $("talk").replaceChildren(el("p", { className: "wrong", textContent: err.message }));
  }
})();

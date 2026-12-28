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
  $("who").disabled = on || turns.length > 0;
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
    const r = await call("send", { chat, temporary, who: $("who").value, question, again, turns: temporary ? turns : [] });
    const reader = r.body.pipeThrough(new TextDecoderStream()).getReader();
    let rest = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const lines = (rest + value).split("\n");
      rest = lines.pop();
      const near = talk.scrollHeight - talk.scrollTop - talk.clientHeight < 80;
      for (const m of lines.map((l) => JSON.parse(l))) {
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
    }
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
    const all = await get("who");
    $("who").append(...all.map((w) => el("option", { value: w.id, textContent: w.name })));
    start(false);
    if (!all.length) $("foot").textContent = "No model is installed yet. Run: langrad models import";
  } catch (err) {
    $("talk").replaceChildren(el("p", { className: "wrong", textContent: err.message }));
  }
})();

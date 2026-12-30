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
// Names and paths keep their own direction inside a right-to-left text.
const apart = (value) => (document.dir === "rtl" ? `\u2068${value}\u2069` : value);
const t = (text, values = {}) => (texts[text] || text).replace(/\{(\w+)\}/g, (all, name) => (name in values ? apart(values[name]) : all));
const number = (n, digits) => new Intl.NumberFormat(language, { minimumFractionDigits: digits, maximumFractionDigits: digits }).format(n);

// Messages of the programs behind the window that most users meet. All others
// are shown as they are, in English.
const known = [
  [/^not copied \(links or possible secrets\): (?<files>.+)/, (v) => t("Not copied, because they are links or may hold secrets: {files}", v)],
  [/^running the project's tests in a closed copy/, () => t("Running the tests in a closed copy")],
  [/^trying to repair `(?<name>.+)` in (?<file>.+)/, (v) => t("Trying to repair {name} in {file}", v)],
  [/^yes: the tests improved/, () => t("That helped: the tests improved")],
  [/^no: the tests did not improve/, () => t("No, the tests did not improve")],
  [/^no: it does not build or finish/, () => t("No, it does not build or does not finish")],
  [/^no: the (answer|corrected file) /, () => t("No, the answer could not be used")],
  [/^tried (?<n>\d+) answers, the most allowed/, (v) => t("all {n} allowed answers were tried", v)],
  [/^the time limit was reached/, () => t("the time limit was reached")],
  [/^found no function in `src`/, () => t("no function in src was found that the failing tests use")],
  [/^no answer made the tests pass/, () => t("no answer made the tests pass")],
  [/^the project's tests could not run in the closed copy[^\n]*(?<log>[^]*)/, (v) => t("The tests could not run in the closed copy. If a library is missing, run {command} in the project first.", { command: "cargo fetch" }) + v.log],
  [/^give the (whole path of the folder|folder's whole path), starting with (?<start>.+)/, (v) => t("Give the whole path of the folder, starting with /").replace("/", v.start)],
  [/^opening (?<path>.+): No such file or directory/, (v) => t("{path} was not found.", v)],
  [/^(?<path>.+) is not a Rust project/, (v) => t("{path} is not a Rust project: it has no Cargo.toml.", v)],
  [/^the project is larger than 500 MB/, () => t("The project is larger than 500 MB.")],
  [/^Rust is needed for this/, () => t("Rust is needed for this. Install it from {url}", { url: "https://rustup.rs" })],
  [/^model (?<name>\S+) is not installed/, (v) => t("The model {name} is not installed.", v)],
  [/^only English can/, () => t("Only English can be read aloud.")],
  [/^this language is not supported/, () => t("This language is not supported.")],
  [/^choose a worker or a model/, () => t("Choose a worker or a model first.")],
  [/^Your worker is still busy/, () => t("Your worker is still busy with something else.")],
  [/^This page is from an earlier start/, () => t("This page is from an earlier start. Open the address shown in the terminal.")],
  [/^(?<file>.+) was edited (since this change was made|after this change);/, (v) => t("{file} was edited after this change was made. Nothing was changed.", v)],
  [/^change \d+ (was already|is not in use)/, () => t("This change was already decided. Open the page again.")],
  [/^`(?<name>.+)` was renamed, removed or added since/, (v) => t("{name} was renamed, removed or added since, so the versions cannot be compared.", v)],
  [/^`(?<name>.+)` is still the version with the problem/, (v) => t("{name} still has the problem. Correct it in the project first.", v)],
  [/^the corrected answer is empty/, () => t("The corrected answer is empty.")],
  [/^the corrected answer is the same/, () => t("The corrected answer is the same as the wrong one.")],
  [/^a worker name may use/, () => t("A worker name may use letters, digits, - and _")],
  [/^worker (?<name>\S+) already exists/, (v) => t("There is already a worker named {name}.", v)],
  [/^version \d+ is in use, or undo/, () => t("This version is in use, or undo could return to it. Undo first.")],
  [/^version \d+ is missing or damaged/, () => t("This version is missing or damaged. Nothing was changed.")],
  [/does not match its pinned digest/, () => t("The downloaded file does not match the original. Nothing was installed.")],
  [/No space left on device/, () => t("There is not enough free space on this computer.")],
  [/^https:\S+: (?!http status)/, () => t("The download did not work. Check the internet connection.")],
  [/^This model is for adults only/, () => t("This model is for adults only. Confirm on the Models page that you are 18 or older.")],
  [/^Langrad does not do sexual content/, () => t("Langrad does not do sexual content about anyone under 18. The message was not given to the model.")],
  [/^a worker with an uncensored model/, () => t("A worker with an uncensored model or one for adults cannot be shared.")],
  [/^the question is \d+ tokens/, () => t("The message is too long for this model.")],
  [/^this is not a key of Pons/, () => t("This is not a key of Pons. It begins with pons_. Never paste the key of a wallet.")],
  [/^nothing was launched/, () => t("The ticker does not match. Nothing was launched.")],
  [/^choose your name as a creator/, () => t("Choose your name as a creator on the market's page first.")],
  [/^others cannot get the model/, () => t("Others cannot get this model, so a worker trained on it cannot be sold.")],
  [/^the public list takes no links/, () => t("The public list takes no links, and no name that contains Langrad.")],
  [/^there is no registry of workers/, () => t("There is no registry of workers at this address.")],
  [/^nothing was signed within/, () => t("Nothing was signed within 15 minutes. Nothing was registered.")],
  [/^look in your wallet whether/, () => t("Look in your wallet whether it went through. Then try again: Langrad looks first and does not register twice.")],
  [/^this looks like a private key/, () => t("This looks like a private key or a recovery phrase. Never give it to anyone, not even here.")],
  [/^this is not an address/, () => t("This is not an address. An address is 0x and 40 letters or digits.")],
  [/^this address has a typing mistake/, () => t("This address has a typing mistake.")],
  [/^this address is already watched/, () => t("This address is already watched.")],
  [/the chain service (did not answer|broke off|is asked too often|gave no usable)/, () => t("The chain service did not answer. The next check continues from here.")],
  [/^`(?<name>.+?)` no longer uses (?<calls>.+)\. Was that/, (v) => t("{name} no longer uses {calls}. Was that part of the problem, or a safeguard?", v)],
  [/^`(?<name>.+?)` now uses (?<calls>.+), which can end the program/, (v) => t("{name} now uses {calls}, which can end the program", v)],
];
function plain(text = "") {
  for (const [form, words] of known) {
    const found = form.exec(text);
    if (found) return words(found.groups || {});
  }
  return text;
}
// A worker as it is named in a change, with its version.
const by = (worker) => worker.replace(/ \((?:the untrained model|version (\d+))\)$/, (_, n) => ` (${n ? t("Version {n}", { n }) : t("Untrained model")})`);

// ---- for screen readers and the keyboard

// Read out once, without moving the focus.
function say(text) {
  $("say").textContent = "";
  setTimeout(() => ($("say").textContent = text), 50);
}
// A figure behind ribbed glass, while something takes time (loading.css).
const glass = (text = t("Loading…"), look = "") => el("div", { className: "glass " + look, role: "status" }, el("span", { textContent: text }));
const wrong = (text) => el("p", { className: "told wrong", role: "alert", textContent: text });
// `about` tells buttons with the same text apart.
function label(b, text, about) {
  b.textContent = text;
  b.ariaLabel = about ? `${text}: ${about}` : null;
}
// Whether the focused button is gone. The conversation can have the focus itself.
const lost = () => [document.body, $("talk")].includes(document.activeElement);
// Continue at a card whose button is gone.
function land(card) {
  if (!card) return;
  card.tabIndex = -1;
  (card.querySelector("summary") || card).focus({ preventScroll: true });
}
// The first press only asks. Leaving the button or waiting takes it back.
function twice(b, name, sure, about, act) {
  let timer;
  const back = () => {
    clearTimeout(timer);
    b.classList.remove("sure");
    label(b, name, about);
  };
  back();
  b.onblur = back;
  b.onclick = () => {
    if (b.classList.contains("sure")) {
      back();
      return act();
    }
    b.classList.add("sure");
    label(b, sure, about);
    say(sure);
    timer = setTimeout(back, 10000);
  };
}
// The list of chats is a drawer in a narrow window.
function drawer(open) {
  $("side").classList.toggle("show", open);
  $("main").inert = open;
  $("menu").ariaExpanded = open;
  if (open) $("side").querySelector("button:not(:disabled), input").focus();
}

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
  $("language").replaceChildren(...r.all.map(([code, name]) => el("option", { value: code, textContent: name, lang: code, selected: code === language })));
  $("language").onchange = async () => {
    await get("language", { choose: $("language").value });
    location.reload();
  };
  $("draft").hidden = language === "en";
  $("projects").hidden = !r.repairs;
}

async function call(path, body) {
  const r = await fetch("/api/" + path, {
    method: "POST",
    headers: { "x-langrad-key": key },
    body: JSON.stringify(body || {}),
  }).catch(() => { throw new Error(t("Langrad is not running. Start it again in the terminal.")); });
  if (!r.ok) {
    const cause = (await r.json()).error;
    throw new Error(plain(cause), { cause });
  }
  $("trouble").textContent = "";
  return r;
}
const get = async (path, body) => (await call(path, body)).json();

let chat = null;       // number of the saved chat on screen
let temporary = false;
let turns = [];        // [{question, answer}]
let busy = false;
let place = "";        // "projects", "pictures", "workers", "models", "share", "market", "crypto" or "tokens" when that page is on screen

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
      into.append(el("pre", { tabIndex: 0 }, el("code", { textContent: block.includes("\n") ? code : "" })));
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

function mark(name) {
  place = name;
  for (const id of ["projects", "pictures", "workers", "models", "share", "market", "crypto", "tokens"]) $(id).ariaCurrent = id === name ? "page" : null;
  $("ask").hidden = !!name;
}

// The line below the message field, when there is nothing else to say.
const usual = () => temporary ? t("Temporary: nothing from this chat is saved.") : t("Runs on this computer. Answers can be wrong.");

function show() {
  const talk = $("talk");
  mark("");
  document.title = "Langrad";
  if (paper) return showPaper();
  $("text").placeholder = t("Ask anything");
  $("export").hidden = !turns.length;
  talk.replaceChildren();
  $("title").textContent = temporary ? t("Temporary chat") : turns[0]?.question || t("New chat");
  $("foot").textContent = usual();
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

const mine = (text) => $("talk").append(el("div", { className: "me", role: "article", ariaLabel: t("Your message") }, el("div", { dir: "auto", textContent: text })));

function reply(text) {
  const body = el("div", { dir: "auto" });
  render(body, text);
  $("talk").append(el("article", { className: "reply", ariaLabel: "Langrad" }, body));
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
    say(t("Copied"));
    setTimeout(() => (b.textContent = t("Copy")), 1500);
  });
  button(t("Read aloud"), (b) => aloud(turn.answer, b, bar));
  button(t("What the model saw"), () => sight(bar, turn));
  if (last) button(t("Try again"), () => !busy && send(turn.question, true));
  if (!temporary) button(t("Correct"), (b) => fix(bar, turn, b));
  if (info) bar.append(el("span", { textContent: info }));
  body.parentNode.append(bar);
}

// The same message as the person wrote it, as it is on the disk, and as the
// model reads it.
async function sight(bar, turn) {
  const old = bar.parentNode.querySelector(".sight");
  if (old) return old.remove();
  const box = el("section", { className: "sight", ariaLabel: t("What the model saw") });
  bar.after(box);
  try {
    const r = await get("sight", { who: $("who").value, question: turn.question, chat: temporary ? null : chat, at: turns.indexOf(turn) });
    box.append(
      el("h4", { textContent: t("You see") }), el("p", { dir: "auto", textContent: turn.question }),
      el("h4", { textContent: t("Stored on this computer") }),
      ...(r.stored
        ? [el("code", { textContent: r.stored.length > 400 ? r.stored.slice(0, 400) + "…" : r.stored }), said(t("Encrypted with AES-256. The key is in a separate file on this computer, so a copy of the chats alone cannot be read."))]
        : [said(t("Temporary: nothing from this chat is saved."))]),
      el("h4", { textContent: t("The model sees") }),
      el("div", { className: "pieces", dir: "auto" }, ...r.pieces.slice(0, 200).map(([id, text]) => el("span", {}, text, el("small", { textContent: id })))),
      said(t("A model does not see letters but these numbered pieces. All of it happened on this computer.")));
  } catch (err) {
    box.append(wrong(err.message));
  }
  box.scrollIntoView({ block: "nearest" });
}

function fix(bar, turn, from) {
  const old = bar.parentNode.querySelector(".fix");
  if (old) return old.remove();
  const text = el("textarea", { value: turn.answer, dir: "auto" });
  const may = el("input", { type: "checkbox" });
  const told = el("p", { className: "told", role: "alert" });
  const form = el("form", { className: "fix" },
    el("label", {}, t("What should the answer have been?"), text),
    el("label", { className: "check" }, may, t("My worker may learn from this on this computer")),
    el("button", { textContent: t("Save correction") }), told);
  form.onsubmit = async (e) => {
    e.preventDefault();
    try {
      const r = await get("correct", { who: $("who").value, question: turn.question, wrong: turn.answer, right: text.value, may_train: may.checked });
      const done = t("Correction {n} is saved.", { n: r.id }) + " " + (may.checked ? t("Your worker may use it the next time it trains.") : t("It will not be used for training."));
      form.replaceChildren(el("p", { className: "told", textContent: done }));
      if (may.checked) form.append(teachButton($("who").value, fillWho));
      from.focus({ preventScroll: true });
      say(done);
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
  $("who").disabled = on || (!place && turns.length > 0);
  // These wait until the work is done or stopped.
  for (const b of $("side").querySelectorAll("button:not(#notes-open)")) b.disabled = on;
}

async function send(question, again = false) {
  if (busy) return;
  if (paper) return askPaper(question);
  const at = [chat, temporary];
  const here = () => at[0] === chat && at[1] === temporary;
  const before = turns;
  if (again) turns = turns.slice(0, -1);
  show();
  if (!turns.length) $("talk").replaceChildren();
  mine(question);
  const body = reply("");
  // Kept as one element, so that the figure walks on when the note appears.
  // The note is read out by `say`, not a second time from here.
  const wait = glass("", "small");
  wait.removeAttribute("role");
  body.append(wait);
  body.parentNode.ariaBusy = "true";
  if (lost()) $("text").focus();
  working(true);
  const talk = $("talk");
  talk.scrollTop = talk.scrollHeight;
  let text = "", info = "", note = "", failed = null, over = t("The answer is ready.");
  try {
    await stream("send", { chat, temporary, who: $("who").value, question, again, turns: temporary ? turns : [] }, (messages) => {
      const near = talk.scrollHeight - talk.scrollTop - talk.clientHeight < 80;
      for (const m of messages) {
        if (m.loading) say(note = t("Starting the model. This takes a few seconds the first time."));
        if (m.text) text += m.text;
        if (m.instead !== undefined) text = m.instead;
        if (m.error) failed = plain(m.error);
        if (m.done) {
          chat = m.chat;
          const parts = [t("{n} tokens a second, on this computer", { n: number(m.tokens_per_second, 0) })];
          if (m.finish === "length") parts.push(over = t("Cut off at the length limit"));
          if (m.finish === "cancelled") parts.push(over = t("Stopped"));
          if (m.left_out) parts.push(t("Oldest messages that no longer fit: {n}", { n: m.left_out }));
          info = parts.join(" · ");
        }
      }
      if (text) {
        body.classList.add("live");
        render(body, text);
      } else wait.firstChild.textContent = note;
      if (near) talk.scrollTop = talk.scrollHeight;
    });
    if (!info && !failed) failed = t("The answer was interrupted.");
  } catch (err) {
    failed = err.message;
  }
  wait.remove();
  body.classList.remove("live");
  body.parentNode.ariaBusy = "false";
  if (failed) {
    turns = before;
    body.parentNode.append(wrong(failed));
    if (!again) $("text").value = question;
  } else {
    const turn = { question, answer: text };
    turns = [...turns, turn];
    talk.querySelectorAll(".tools button").forEach((b) => b.textContent === t("Try again") && b.remove());
    tools(body, turn, true, info);
    if (!temporary) $("title").textContent = turns[0].question;
    $("export").hidden = false;
    // Only now, not word by word. A long answer is for the reader to open.
    say(text.length < 400 ? `${over} ${body.innerText}` : over);
    talk.scrollTop = talk.scrollHeight;
  }
  working(false);
  chats();
}

function start(temp) {
  if (busy) return;
  leavePaper();
  [chat, temporary, turns] = [null, temp, []];
  show();
  working(false);
  chats();
  drawer(false);
  $("text").focus();
}

// ---- a document to ask about

let paper = null;      // {id, name, pages, unread}: the document of this chat
let asked = [];        // [{question, reply}] about it, kept in this window only
const LARGEST_FILE = 20_000_000;

function leavePaper() {
  if (paper) call("document-forget", { document: paper.id }).catch(() => {});
  [paper, asked] = [null, []];
}

// The file goes to Langrad on this computer as it is, and nowhere else.
async function addPaper(file) {
  if (busy || !file) return;
  drawer(false);
  const refuse = file.size > LARGEST_FILE ? t("This file is too large. At most 20 MB are read.")
    : !/\.(pdf|txt|md|markdown|docx)$/i.test(file.name) ? t("Only PDF, text, Markdown and Word (.docx) files can be read.") : "";
  if (refuse) return void ($("trouble").textContent = refuse);
  leavePaper();
  [chat, temporary, turns] = [null, false, []];
  mark("");
  $("title").textContent = file.name;
  $("talk").replaceChildren(glass(t("Reading {name}…", { name: file.name })));
  working(true);
  let failed = "";
  try {
    const r = await fetch("/api/document-add", { method: "POST", headers: { "x-langrad-key": key, "x-langrad-name": encodeURIComponent(file.name) }, body: file })
      .catch(() => { throw new Error(t("Langrad is not running. Start it again in the terminal.")); });
    const told = await r.json();
    if (!r.ok) throw new Error(plain(told.error), { cause: told.error });
    paper = told;
  } catch (err) {
    failed = err.message;
  }
  working(false);
  show();
  // In the conversation, where it stays until the next thing happens.
  if (failed) $("talk").prepend(wrong(failed));
  if (paper) say(`${paper.name}. ${t("Read on this computer. Not sent anywhere.")}`);
  chats();
  $("text").focus();
}

function showPaper() {
  const talk = $("talk");
  $("export").hidden = true;
  $("title").textContent = paper.name;
  $("foot").textContent = t("Questions and answers about this document are not saved.");
  $("text").placeholder = t("Ask about this document");
  const card = el("section", { className: "paper", ariaLabel: paper.name },
    el("h2", { dir: "auto", textContent: paper.name }),
    el("p", { className: "told", textContent: (paper.kind === "pdf" ? `${t("Pages: {n}", { n: number(paper.pages, 0) })} · ` : "") + t("Read on this computer. Not sent anywhere.") }));
  if (paper.unread.length) card.append(el("p", { className: "told", textContent: t("Pages that could not be read, or not fully: {pages}", { pages: paper.unread.map((u) => u.page).join(", ") }) }));
  const ideas = el("div", { className: "ideas" });
  for (const idea of [t("Summarise this"), t("What are the important dates?"), t("What do I have to pay?")]) {
    ideas.append(el("button", { type: "button", textContent: idea, onclick: () => send(idea) }));
  }
  card.append(ideas, el("button", { type: "button", className: "quiet", textContent: t("Remove the document"), onclick: () => start(false) }));
  talk.replaceChildren(card);
  for (const a of asked) {
    mine(a.question);
    paperReply(reply(""), a.reply);
  }
  talk.scrollTop = talk.scrollHeight;
}

// A part of the document, as the program cut it from the page. Files
// without pages name the line, and Word files the paragraph.
function source(s) {
  const where = s.line == null ? t("Page {n}", { n: s.page }) : paper.kind === "word" ? t("Paragraph {n}", { n: s.line }) : t("Line {n}", { n: s.line });
  const b = el("button", { type: "button", className: "source" },
    el("span", { className: "quote", dir: "auto", textContent: s.quote }),
    el("span", { className: "where", textContent: where }));
  if (s.line == null) b.title = t("Show page {n} with this sentence marked", { n: s.page });
  b.onclick = () => openLeaf(s);
  return b;
}

function paperReply(body, r) {
  body.replaceChildren();
  for (const l of r.lines) {
    body.append(el("p", { textContent: l.text }),
      el("div", { className: "sources", role: "group", ariaLabel: t("Sources") }, ...l.sources.map(source)));
  }
  if (!r.lines.length) {
    body.append(el("p", { textContent: t("I did not find this in the document.") }));
    if (r.closest.length) {
      body.append(el("p", { className: "told", textContent: t("The closest passages:") }),
        el("div", { className: "sources", role: "group", ariaLabel: t("The closest passages:") }, ...r.closest.map(source)));
    }
  }
  if (r.removed.length) {
    const out = el("details", { className: "left-out" }, el("summary", { textContent: t("Left out, because the document does not support it: {n}", { n: r.removed.length }) }));
    for (const x of r.removed) out.append(el("p", { className: "told", dir: "auto", textContent: `${x.text} (${x.why})` }));
    body.append(out);
  }
  if (r.withheld.length) {
    const out = el("details", { className: "left-out" }, el("summary", { textContent: t("Not shown to the model, because it gives orders to an AI: {n}", { n: r.withheld.length }) }),
      el("div", { className: "sources" }, ...r.withheld.map(source)));
    body.append(out);
  }
  const read = r.kind === "pdf"
    ? t("The model was shown passages from these pages only: {pages}. The document has {n}.", { pages: r.read.join(", "), n: r.pages })
    : t("The model was shown {shown} of {parts} parts of the document only.", { shown: r.shown, parts: r.parts });
  body.append(el("p", { className: "told", textContent: `${t("Answered on this computer, from the document only.")} ${read}` }));
  if (r.lines.length) body.append(el("p", { className: "told", textContent: t("The quotes are copied from the file by the program. The answer above them was worded by the model. Its numbers, quotes and links were compared with the quoted passages, its other words were not. Read the quotes.") }));
}

async function askPaper(question) {
  if (busy) return;
  const at = paper;
  mine(question);
  const body = reply("");
  const wait = glass("", "small");
  wait.removeAttribute("role");
  body.append(wait);
  body.parentNode.ariaBusy = "true";
  if (lost()) $("text").focus();
  working(true);
  const talk = $("talk");
  talk.scrollTop = talk.scrollHeight;
  let got = null, failed = null;
  try {
    await stream("document-ask", { document: paper.id, who: $("who").value, question }, (messages) => {
      for (const m of messages) {
        if (m.loading) say(wait.firstChild.textContent = t("Starting the model. This takes a few seconds the first time."));
        if (m.reading) say(wait.firstChild.textContent = t("Reading the document…"));
        if (m.error) failed = plain(m.error);
        if (m.done) got = m.reply;
      }
    });
    if (!got && !failed) failed = t("The answer was interrupted.");
  } catch (err) {
    failed = err.message;
  }
  working(false);
  if (paper !== at) return;
  wait.remove();
  body.parentNode.ariaBusy = "false";
  if (failed) {
    body.parentNode.append(wrong(failed));
    $("text").value = question;
  } else {
    asked.push({ question, reply: got });
    paperReply(body, got);
    say(`${t("The answer is ready.")} ${got.lines.length ? got.lines.map((l) => l.text).join(" ") : t("I did not find this in the document.")}`);
    talk.scrollTop = talk.scrollHeight;
  }
}

// The page of a source, with the quoted part marked. Its place is counted
// in bytes, as the program that cut it counts.
async function openLeaf(s) {
  try {
    const p = await get("document-page", { document: paper.id, page: s.page, start: s.start, end: s.end });
    const bytes = new TextEncoder().encode(p.text);
    const part = (from, to) => new TextDecoder().decode(bytes.slice(from, to));
    const marked = el("mark", { textContent: part(p.start, p.end) });
    $("leaf-title").textContent = s.line == null ? t("Page {n} of {name}", { n: p.page, name: paper.name }) : paper.name;
    $("leaf-text").replaceChildren(part(0, p.start), marked, part(p.end));
    $("leaf").showModal();
    marked.scrollIntoView({ block: "center" });
  } catch (err) {
    $("trouble").textContent = err.message;
  }
}

// ---- projects

// Calls `on` for every message of a streamed reply.
async function stream(path, body, on) {
  const reader = (await call(path, body)).body.pipeThrough(new TextDecoderStream()).getReader();
  let rest = "";
  for (;;) {
    const { value, done } = await reader.read().catch(() => ({ done: true })); // the caller sees that the end is missing
    if (done) return;
    const lines = (rest + value).split("\n");
    rest = lines.pop();
    on(lines.map((l) => JSON.parse(l)));
  }
}

const states = () => ({ proposed: t("Waiting for you"), applying: t("Partly applied"), applied: t("In use"), undone: t("Undone"), rejected: t("Refused") });

function changeCard(c) {
  const card = el("article", { className: "change", ariaLabel: c.function });
  const told = el("p", { className: "told", role: "status" });
  const bar = el("div", { className: "acts" });
  const act = (name, path, body, quiet) => {
    const b = el("button", { type: "button", textContent: name, className: quiet ? "quiet" : "" });
    b.onclick = async () => {
      bar.querySelectorAll("button").forEach((x) => (x.disabled = true));
      try {
        const now = await get(path, { change: c.id, ...body });
        const next = changeCard(now);
        card.replaceWith(next);
        land(next);
        say(states()[now.state]);
      } catch (err) {
        told.textContent = err.message;
        told.className = "told wrong";
        bar.querySelectorAll("button").forEach((x) => (x.disabled = false));
        b.focus();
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
  const diff = el("pre", { className: "diff", tabIndex: 0, role: "group", ariaLabel: c.file });
  // A file starts with two header lines before an @@ line. Every other line is
  // shown, whatever it looks like.
  const lines = c.diff.trimEnd().split("\n");
  const head = (i) => lines[i]?.startsWith("--- ") && lines[i + 1]?.startsWith("+++ ") && lines[i + 2]?.startsWith("@@ ");
  lines.forEach((line, i) => {
    if (head(i)) return;
    const file = head(i - 1);
    diff.append(el("span", { className: file ? "file" : line[0] === "+" ? "add" : line[0] === "-" ? "cut" : "", textContent: (file ? line.slice(4) : line) + "\n" }));
  });
  const names = (tests) => tests.map((t) => t.split(" ").pop()).join(", ");
  card.append(
    el("h3", {}, el("code", { textContent: c.function }), " · ", el("bdi", { textContent: c.file })),
    el("p", { className: "told", textContent: `${states()[c.state]} · ${apart(by(c.worker))} · ${apart(c.workspace)}` }),
    diff,
    el("p", { className: "told", textContent: t("Now passes in the closed copy: {tests}", { tests: names(c.fixed) }) }));
  if (c.remaining.length) card.append(el("p", { className: "told wrong", textContent: t("Still fails: {tests}", { tests: names(c.remaining) }) }));
  for (const d of c.doubts) card.append(el("p", { className: "told look", textContent: t("Look at this: {text}", { text: plain(d).replaceAll("`", "") }) }));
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
    may.focus();
  };
  return b;
}

// Leave the conversation for another page.
function enter(name, title) {
  [chat, temporary, turns] = [null, false, []];
  mark(name);
  drawer(false);
  $("title").textContent = title;
  document.title = title + " · Langrad";
  $("export").hidden = true;
  working(false);
  $("title").focus();
}

const sorry = (text, act) => el("div", {}, wrong(text), el("button", { type: "button", className: "quiet", textContent: t("Try again"), onclick: act }));
const page = (open) => open().catch((err) => $("talk").replaceChildren(sorry(err.message, () => page(open))));

async function showProjects() {
  if (busy) return;
  enter("projects", t("Projects"));
  const folder = el("input", { id: "folder", dir: "ltr", placeholder: "/Users/you/my-project", spellcheck: false, required: true });
  const usual = "Fix the failing tests"; // the model is asked in English
  const goal = el("input", { id: "goal", dir: "auto", value: t(usual), required: true });
  const pick = el("button", { type: "button", className: "quiet", textContent: t("Choose") });
  const go = el("button", { textContent: t("Start") });
  const log = el("ol", { className: "steps", ariaLive: "polite" });
  const result = el("div", { className: "result" });
  const old = el("div", {}, glass(undefined, "small"));
  const form = el("form", { className: "job" },
    el("label", { htmlFor: "folder", textContent: t("Folder of the Rust project") }), el("div", { className: "line" }, folder, pick),
    el("label", { htmlFor: "goal", textContent: t("What should be done? Functions you name are tried first") }), goal, go);
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: t("Repair a project") }),
      el("p", { textContent: t("Your worker works in a closed copy, without internet. Your project changes only when you say yes.") })),
    form, log, result, old);
  $("talk").scrollTop = 0;
  const list = async (except) => {
    try {
      const all = (await get("changes")).filter((c) => c.id !== except);
      if (all.length) old.replaceChildren(el("h2", { textContent: t("Earlier changes") }), ...all.map(changeCard));
      else old.replaceChildren(...(except ? [] : [said(t("No changes yet. A repair will be listed here."))]));
    } catch (err) {
      old.replaceChildren(sorry(err.message, () => list(except)));
    }
  };
  pick.onclick = async () => {
    pick.disabled = true;
    try {
      const r = await get("folder");
      if (r.path) folder.value = r.path;
    } catch (err) {
      result.replaceChildren(wrong(err.message));
    }
    pick.disabled = false;
    (folder.value ? folder : pick).focus();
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
          if (m.step) step(plain(m.step.trim()));
          if (m.done || m.error) last = m;
        }
      });
    } catch (err) {
      last = { error: err.message };
    }
    log.querySelector(".live")?.classList.remove("live");
    const tell = (text, bad) => {
      result.replaceChildren(bad ? wrong(text) : said(text));
      if (!bad) say(text);
    };
    if (last?.change) {
      result.replaceChildren(changeCard(last.change));
      say(`${last.change.function}: ${states()[last.change.state]}`);
    } else if (last?.nothing_fails) tell(t("All tests already pass, so there is nothing to repair."));
    else if (last?.error === "stopped" || last?.gave_up === "it was stopped") tell(t("Stopped. Your project was not changed."));
    else if (last?.gave_up) tell(t("No repair found: {reason}. Your project was not changed.", { reason: plain(last.gave_up) }), true);
    else tell(plain(last?.error) || t("The work was interrupted. Your project was not changed."), true);
    go.textContent = t("Start");
    working(false);
    if (place === "projects") list(last?.change?.id);
  };
  chats();
  await list();
}

// ---- speech and pictures

const problem = (err) => {
  const name = /^model (\S+) is not installed/.exec(err.cause || "")?.[1];
  return name ? el("div", {}, wrong(t("Download this model first.")), el("button", { type: "button", className: "quiet", textContent: t("Models"), onclick: () => page(() => showModels(name)) })) : wrong(err.message);
};

// Reads a text piece by piece, so the first words come soon.
let silence = () => {};
async function aloud(text, b, bar) {
  const own = b.textContent === t("Stop");
  silence();
  if (own) return;
  let going = true, finish = () => {};
  const sound = new AudioContext(); // opened by the press itself, or it may not play
  silence = () => {
    going = false;
    sound.close();
    finish();
    b.textContent = t("Read aloud");
    silence = () => {};
  };
  const end = silence;
  b.textContent = t("Stop");
  bar.parentNode.querySelector(".aloud")?.remove();
  const words = text.replace(/^```[^]*?^```/gm, "").replace(/[*`#]+/g, "");
  const pieces = words.match(/[^.!?\n]+[.!?\n]*\s*/g)?.filter((p) => /[\p{L}\p{N}]/u.test(p)) || [];
  const fetchPiece = async (p) => (p ? (await call("say", { text: p })).arrayBuffer() : null);
  try {
    let next = fetchPiece(pieces[0]);
    for (let i = 0; i < pieces.length && going; i++) {
      const piece = await next;
      next = fetchPiece(pieces[i + 1]);
      next.catch(() => {}); // told when its turn comes
      if (!going) break;
      const source = sound.createBufferSource();
      source.buffer = await sound.decodeAudioData(piece);
      if (!going) break;
      source.connect(sound.destination);
      await new Promise((done) => {
        finish = source.onended = done;
        source.start();
      });
    }
  } catch (err) {
    if (going) {
      const told = problem(err);
      told.classList.add("aloud");
      bar.after(told);
    }
  }
  if (going) end();
}

// 16 bit numbers, one channel
function wav(parts, rate) {
  const count = parts.reduce((n, p) => n + p.length, 0);
  const v = new DataView(new ArrayBuffer(44 + 2 * count));
  const word = (at, text) => [...text].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
  word(0, "RIFF"); v.setUint32(4, 36 + 2 * count, true); word(8, "WAVEfmt ");
  v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, rate, true); v.setUint32(28, 2 * rate, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  word(36, "data"); v.setUint32(40, 2 * count, true);
  let at = 44;
  for (const p of parts) for (const x of p) { v.setInt16(at, Math.max(-1, Math.min(1, x)) * 32767, true); at += 2; }
  return v.buffer;
}

let recording = null;
async function dictate() {
  const b = $("dictate");
  if (recording) return recording();
  if (busy) return;
  silence();
  const tell = (text) => { $("foot").textContent = text; say(text); };
  let mic, sound;
  b.disabled = true;
  try {
    mic = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } });
    sound = new AudioContext();
    await sound.audioWorklet.addModule("/recorder.js");
  } catch {
    mic?.getTracks().forEach((x) => x.stop());
    b.disabled = false;
    return tell(t("Langrad may not use the microphone. Allow it in the settings of this computer."));
  }
  const parts = [];
  const node = new AudioWorkletNode(sound, "recorder");
  node.port.onmessage = (e) => parts.push(e.data);
  sound.createMediaStreamSource(mic).connect(node);
  b.disabled = false;
  b.textContent = t("Stop");
  working(true);
  $("send").disabled = true;
  tell(t("Listening… Press Stop when you are done."));
  let timer;
  recording = async () => {
    clearTimeout(timer);
    recording = null;
    mic.getTracks().forEach((x) => x.stop());
    const rate = sound.sampleRate;
    await sound.close();
    b.disabled = true;
    tell(t("Writing down what you said…"));
    try {
      const r = await fetch("/api/hear", { method: "POST", headers: { "x-langrad-key": key }, body: wav(parts, rate) });
      const heard = await r.json();
      if (!r.ok) throw new Error(plain(heard.error), { cause: heard.error });
      const text = heard.parts.map((p) => p.text).join(" ");
      if (text) {
        $("text").value = [$("text").value.trim(), text].filter(Boolean).join(" ");
        $("text").oninput();
        $("foot").textContent = usual();
        say(text);
      } else tell(t("No speech was found."));
    } catch (err) {
      const name = /^model (\S+) is not installed/.exec(err.cause || "")?.[1];
      $("foot").textContent = usual();
      $("talk").append(problem(err));
      if (!name) say(err.message);
      $("talk").scrollTop = $("talk").scrollHeight;
    }
    b.disabled = $("send").disabled = false;
    b.textContent = t("Dictate");
    working(false);
    $("text").focus();
  };
  timer = setTimeout(() => recording?.(), 300000); // nobody dictates longer
}

let shown = []; // addresses of the pictures on screen
async function showPictures() {
  if (busy) return;
  enter("pictures", t("Pictures"));
  $("talk").replaceChildren(glass());
  const wish = el("textarea", { id: "wish", dir: "auto", required: true, maxLength: 2000 });
  const size = el("select", { id: "size" }, ...["512x512", "768x512", "512x768", "768x768"].map((s) => el("option", { value: s, textContent: s.replace("x", " × ") })));
  const from = el("select", { id: "from" });
  const file = el("input", { id: "own", type: "file", accept: "image/*", ariaLabel: t("Picture to change, if any") });
  const go = el("button", { textContent: t("Draw") });
  // Only the large model can change pictures. It is not offered here, but used if it is installed.
  const other = el("div", {}, el("label", { htmlFor: "from", textContent: t("Picture to change, if any") }), from, file);
  let well = false;
  const result = el("div", { className: "result" });
  const old = el("div");
  const form = el("form", { className: "job" }, el("label", { htmlFor: "wish", textContent: t("What should the picture show?") }), wish,
    el("label", { htmlFor: "size", textContent: t("Size") }), size, other, go);
  const list = async () => {
    const now = await get("pictures");
    if (place !== "pictures") return;
    const all = now.all;
    well = now.well;
    other.hidden = !well;
    const keep = from.value;
    from.replaceChildren(el("option", { value: "", textContent: "–" }), ...all.map((p) => el("option", { value: p.id, textContent: p.text.slice(0, 60) || p.id })));
    from.value = all.some((p) => p.id === keep) ? keep : "";
    shown.forEach((x) => URL.revokeObjectURL(x));
    shown = [];
    const cards = await Promise.all(all.map(async (p) => {
      const url = URL.createObjectURL(await (await call("picture", { id: p.id })).blob());
      shown.push(url);
      const load = el("a", { href: url, download: `langrad-${p.id}.png` });
      const store = el("button", { type: "button", onclick: () => load.click() });
      label(store, t("Save"), p.text);
      const change = el("button", { type: "button", className: "quiet", onclick: () => { from.value = p.id; wish.focus(); $("talk").scrollTop = 0; } });
      label(change, t("Change this picture"), p.text);
      return el("article", { className: "change", ariaLabel: p.text }, el("img", { className: "drawing", src: url, alt: p.text }), el("p", { className: "told", dir: "auto", textContent: p.text }),
        el("div", { className: "acts" }, store, ...(well ? [change] : []), action(t("Erase"), "picture-forget", { id: p.id }, list, { sure: t("Erase for good?"), about: p.text })));
    }));
    old.replaceChildren(...(cards.length ? cards : [said(t("No pictures yet."))]));
  };
  // Any picture this computer can show is turned into the kind the model reads.
  file.onchange = async () => {
    if (!file.files[0]) return;
    try {
      const picture = await createImageBitmap(file.files[0]);
      const small = Math.min(1, 1024 / Math.max(picture.width, picture.height));
      const c = el("canvas", { width: Math.round(picture.width * small), height: Math.round(picture.height * small) });
      c.getContext("2d").drawImage(picture, 0, 0, c.width, c.height);
      const png = await new Promise((done) => c.toBlob(done, "image/png"));
      const r = await fetch("/api/picture-add", { method: "POST", headers: { "x-langrad-key": key }, body: png });
      const added = await r.json();
      if (!r.ok) throw new Error(added.error);
      await list();
      from.value = added.id;
    } catch (err) { result.replaceChildren(wrong(err.message)); }
    file.value = "";
  };
  form.onsubmit = async (e) => {
    e.preventDefault();
    if (busy) return void call("stop");
    working(true);
    go.textContent = t("Stop");
    const bar = el("progress", { max: 100, value: 0, ariaLabel: t("Draw") });
    result.replaceChildren(glass(well ? t("This takes minutes. You can stop at any time.") : ""), bar);
    let last = null;
    try {
      const [width, height] = size.value.split("x").map(Number);
      await stream("draw", { text: wish.value, width, height, well, from: from.value ? [from.value] : [] }, (messages) => {
        for (const m of messages) {
          if (m.percent) bar.value = m.percent;
          if (m.done || m.error) last = m;
        }
      });
    } catch (err) { last = { error: err.cause || err.message }; }
    working(false);
    go.textContent = t("Draw");
    if (last?.done) {
      result.replaceChildren();
      if (place === "pictures") await list();
      say(t("The picture is ready."));
    } else if (last?.error === "stopped") result.replaceChildren(said(t("Stopped. No picture was made.")));
    else result.replaceChildren(problem(new Error(plain(last?.error) || t("The answer was interrupted."), { cause: last?.error })));
  };
  await list();
  if (place !== "pictures") return;
  $("talk").replaceChildren(el("div", { className: "intro" }, el("h2", { textContent: t("Make a picture") }),
    el("p", { textContent: t("Describe what the picture should show. It is made on this computer, also without internet, and stays here.") }), ...(well ? [] : [el("p", { textContent: purpose("sdxs-512") })])), form, result, old);
  $("talk").scrollTop = 0;
  chats();
}

// ---- workers, versions and corrections

// Trains on the allowed corrections now, shows the new answer, and lets the
// user decide about the new version. A plain model gets a worker for it.
function teachButton(who, after) {
  const go = el("button", { type: "button", textContent: t("Teach now") });
  const told = said("");
  const bar = el("progress", { max: 1, value: 0, hidden: true, ariaLabel: t("Teach now") });
  const all = el("div", { className: "teach" }, el("div", { className: "acts" }, go), bar, told);
  go.onclick = async () => {
    if (go.textContent === t("Stop")) return void call("stop");
    if (busy) return;
    working(true);
    go.textContent = t("Stop");
    told.className = "told";
    bar.hidden = false;
    let last = null;
    try {
      await stream("teach", { who }, (messages) => {
        for (const x of messages) {
          if (x.most) { bar.max = x.most; bar.value = x.update; told.textContent = t("Learning: round {n} of at most {most}", { n: x.update + 1, most: x.most }); }
          if (x.checking) { bar.removeAttribute("value"); told.textContent = t("Checking what it learned…"); }
          if (x.done || x.error) last = x;
        }
      });
    } catch (err) { last = { error: err.message }; }
    working(false);
    bar.hidden = true;
    go.textContent = t("Teach now");
    if (!last?.done) {
      const stopped = last?.error === "stopped";
      told.textContent = stopped ? t("Stopped. Press Teach now to continue.") : plain(last?.error) || t("Langrad is not running. Start it again in the terminal.");
      told.classList.toggle("wrong", !stopped);
      return void say(told.textContent);
    }
    const g = last.general;
    told.textContent = [t("It now knows {n} of {total} corrections.", { n: last.learned, total: last.total }),
      t("General questions right out of {total}: {before} before, {after} now.", { total: g.total, before: g.before, after: g.after }),
      g.damaged ? t("This training made other answers worse.") : ""].join(" ").trim();
    told.classList.toggle("look", g.damaged);
    const u = last.unseen;
    if (u) {
      told.textContent += " " + t("Your examples it never saw: off by {before} before, {after} now. Lower is better.", { before: number(u.before, 2), after: number(u.after, 2) });
      if (u.asked) told.textContent += " " + t("Word for word right out of {total}: {before} before, {after} now.", { total: u.asked, before: u.same_before, after: u.same_after });
    }
    const body = el("div", { className: "reply", dir: "auto" });
    render(body, last.answer || "");
    const choice = { worker: last.worker, version: last.version };
    const chosen = (name) => async (from) => {
      if (name === "Use") using = "worker:" + last.worker;
      from.parentNode.replaceWith(said(`${last.worker}: ${name === "Use" ? t("In use") : t("Refused")}`));
      await after(all);
    };
    go.parentNode.replaceWith(el("h4", { textContent: t("Its answer now:") }), body, el("div", { className: "acts" },
      action(t("Use"), "keep", choice, chosen("Use"), { quiet: false }), action(t("Refuse"), "version-reject", choice, chosen("Refuse"))));
    say(told.textContent);
  };
  return all;
}

// Buttons that act on the server, then draw the page again.
function action(name, path, body, after, { quiet = true, sure = "", about = "" } = {}) {
  const b = el("button", { type: "button", className: quiet ? "quiet" : "" });
  const act = async () => {
    b.parentNode.querySelector(".wrong")?.remove();
    b.disabled = true;
    try {
      if (busy) throw new Error(t("Your worker is still busy with something else."));
      await get(path, typeof body === "function" ? body() : body);
      await after(b);
    } catch (err) {
      b.parentNode.append(wrong(err.message));
      b.disabled = false;
      b.focus();
    }
  };
  label(b, name, about);
  if (sure) twice(b, name, sure, about, act);
  else b.onclick = act;
  return b;
}

const said = (text, look) => el("p", { className: "told" + (look ? " look" : ""), textContent: text });

// A model's size: small ones in MB, so that they do not read as 0 GB.
const amount = (bytes) => bytes < 1e8 ? `${number(bytes / 1e6, 1)} MB` : `${number(bytes / 1e9, 1)} GB`;

// What each offered model is good for, in one line.
const purpose = (name) => ({
  "qwen3-1.7b": () => t("The best answers of these models. Needs a computer with 16 GB of memory."),
  "qwen3-0.6b": () => t("Smaller and faster, with simpler answers."),
  "qwen2.5-coder-0.5b": () => t("Made for questions about programming."),
  "smollm2-360m": () => t("Small: for short and simple questions, best in English."),
  "smollm2-135m": () => t("The smallest and fastest. Often wrong, so only for a first try. Best in English."),
  "whisper-small": () => t("Turns speech into text."),
  "kokoro-82m": () => t("Reads answers aloud, in English."),
  "sdxs-512": () => t("Makes pictures in seconds from a short description in English."),
  "llama-3.2-1b-roleplay": () => t("18+ roleplay and flirting, best in English and Spanish. Mixed by Novaciano. Built with Llama."),
  "llama-3.2-1b-dominatrix": () => t("18+ chat with a stricter tone, best in English and Spanish. Mixed by Novaciano. Built with Llama."),
  "langrad-tiny": () => t("Langrad's own model, inside the app: no download. Very small and fast, for simple facts, sums and short Rust fixes. Best in English."),
})[name]?.();

// Whether the person said that they are 18 or older.
let grown = false;

function modelCard(m, after) {
  const told = said(`${amount(m.bytes)} · ${m.license}` + (m.installed ? " · " + t("Installed") : ""));
  const card = el("article", { className: "change", ariaLabel: m.name }, el("h3", { textContent: m.name }), told);
  if (m.name.endsWith("-uncensored")) card.append(said(t("Uncensored: refuses fewer questions. Changed by {name}, not by Qwen. Its answers can be wrong or offensive.", { name: m.by })));
  if (m.suggested) card.append(el("p", { className: "told look", textContent: t("Suggested for this computer") }));
  const use = purpose(m.name);
  if (use) card.append(said(use));
  if (m.adult && !grown) {
    card.append(said(t("This model is made for sexual conversations between adults. Confirm that you are 18 or older and that this is allowed where you live. Everything stays on this computer. Sexual content about anyone under 18 is blocked.")),
      el("div", { className: "acts" }, action(t("I am 18 or older"), "adult", { confirm: true }, (b) => { grown = true; return after(b); }, { about: m.name })));
    return card;
  }
  if (m.installed && !m.chats) return card;
  if (m.installed) {
    const chat = el("button", { type: "button", className: "quiet", onclick: () => {
      if (busy) return;
      $("who").value = using = "model:" + m.name;
      start(false);
    } });
    label(chat, t("Chat with this model"), m.name);
    card.append(el("div", { className: "acts" }, chat));
    return card;
  }
  const go = el("button", { type: "button" });
  label(go, t("Download"), m.name);
  go.onclick = async () => {
    if (go.textContent === t("Stop")) return void call("stop");
    if (busy) return;
    working(true);
    label(go, t("Stop"), m.name);
    told.classList.remove("wrong");
    const bar = el("progress", { max: 100, value: 0, ariaLabel: `${t("Download")}: ${m.name}` });
    told.after(bar);
    let last = null;
    try {
      await stream("install", { model: m.name }, (messages) => {
        for (const x of messages) {
          if (x.percent) { bar.value = x.percent; told.textContent = `${x.percent}% · ${amount(m.bytes)}`; }
          if (x.done || x.error) last = x;
        }
      });
    } catch (err) { last = { error: err.message }; }
    working(false);
    if (last?.done) {
      say(`${m.name}: ${t("Installed")}`);
      return after(go);
    }
    bar.remove();
    label(go, t("Download"), m.name);
    told.textContent = last?.error === "stopped" ? t("Stopped. Nothing was installed.") : plain(last?.error) || t("The download was interrupted.");
    told.classList.toggle("wrong", last?.error !== "stopped");
    say(told.textContent);
  };
  card.append(el("div", { className: "acts" }, go));
  return card;
}

// What such a file looks like, for somebody who has none yet (fixtures/examples.csv)
const EXAMPLE_FILE = "question,answer\nSort this ticket: my subscription price has not arrived in my account. I need it today.,BILLING / P1\nSort this ticket: my card payment has not arrived in my account.,BILLING / P3\nSort this ticket: sync on my laptop crashes when I open it. I need it today.,TECH / P1\nSort this ticket: the login page stopped working after the update.,TECH / P3\nSort this ticket: I want to change the address for the replacement part. I need it today.,SHIPPING / P1\nSort this ticket: the app crashes when I open it.,TECH / P3\nSort this ticket: the app is very slow. I need it today.,TECH / P1\nSort this ticket: the second box is three days late.,SHIPPING / P3\nSort this ticket: the export button stopped working after the update. This is urgent!,TECH / P1\nSort this ticket: where is order 5512. I need it today.,SHIPPING / P1\nSort this ticket: sync on my laptop stopped working after the update. I need it today.,TECH / P1\nSort this ticket: the last bill has not arrived in my account. This is urgent!,BILLING / P1\nSort this ticket: sync on my laptop is very slow.,TECH / P3\nSort this ticket: my delivery is three days late. I need it today.,SHIPPING / P1\n\"Sort this ticket: I was charged twice, please look at the refund. This is urgent!\",BILLING / P1\nSort this ticket: order 5512 arrived damaged. I need it today.,SHIPPING / P1\nSort this ticket: the login page is very slow. This is urgent!,TECH / P1\nSort this ticket: I get error 500 with the login page.,TECH / P3\nSort this ticket: why did my card payment go up this month.,BILLING / P3\nSort this ticket: why did the last bill go up this month.,BILLING / P3\nSort this ticket: I want to change the address for my delivery. This is urgent!,SHIPPING / P1\nSort this ticket: where is the replacement part. I need it today.,SHIPPING / P1\n\"Sort this ticket: I was charged twice, please look at the last bill. I need it today.\",BILLING / P1\n\"Sort this ticket: I was charged twice, please look at my invoice.\",BILLING / P3\n";

// A file of one's own questions and answers, for this worker alone.
function examplesCard(w, files, after) {
  const file = el("input", { type: "file", accept: ".jsonl,.json,.csv,.tsv", ariaLabel: `${t("Teach it with a file of your own")}: ${w.name}` });
  const told = said("");
  told.setAttribute("role", "status");
  file.onchange = async () => {
    const chosen = file.files[0];
    if (!chosen) return;
    file.disabled = true;
    told.className = "told";
    told.textContent = t("Loading…");
    try {
      if (busy) throw new Error(t("Your worker is still busy with something else."));
      const r = await get("examples-add", { worker: w.name, name: chosen.name, text: await chosen.text() });
      const out = r.left_out;
      const text = t("{n} examples added. {aside} are kept back for testing, {left} were left out.", { n: r.saved.added, aside: r.saved.aside, left: r.saved.known + out.incomplete + out.too_long + out.not_offered });
      await after(file);
      say(text);
      const card = [...$("talk").children].find((c) => c.ariaLabel === w.name);
      card?.querySelector(".examples .told:last-child")?.replaceChildren(text);
    } catch (err) {
      told.textContent = err.message;
      told.classList.add("wrong");
      file.disabled = false;
      file.value = "";
    }
  };
  return el("div", { className: "examples" }, el("h4", { textContent: t("Teach it with a file of your own") }),
    said(t("A .jsonl, .json or .csv file with question and answer. By choosing it you allow this worker to learn from it. From 20 examples on, one in ten is kept back for testing.")),
    ...files.map((f) => el("div", { className: "line version" }, el("span", { dir: "auto", textContent: f.file }), el("small", { textContent: t("{n} examples", { n: f.examples }) }),
      action(t("Erase"), "examples-forget", { worker: w.name, file: f.file }, after, { sure: t("Erase for good?"), about: f.file }))),
    file, el("button", { type: "button", className: "quiet", textContent: t("Download an example file"), onclick: () => save("examples.csv", EXAMPLE_FILE) }), told);
}

// Teaching on a graphics card rented from Runpod, with the person's own key.
// The work goes on when this page is left; opening it again shows where it is.
function gpuCard(w, after) {
  const box = el("div", { className: "examples gpu" });
  const told = said("");
  told.setAttribute("role", "status");
  const money = (n) => number(n, 2);
  const failed = (err) => { told.className = "told wrong"; told.textContent = plain(err.message || err); };
  const button = (name, path, body, then = draw) => {
    const b = el("button", { type: "button", textContent: name });
    b.onclick = async () => {
      b.disabled = true;
      told.className = "told";
      told.textContent = t("Loading…");
      try { const r = await get(path, body?.()); told.textContent = ""; await then(r); } catch (err) { failed(err); }
      b.disabled = false;
    };
    return b;
  };
  const step = (n) => ({
    sending: () => t("Sending the model: {n} of {total} MB", { n: number((n.sent || 0) / 1e6, 0), total: number((n.total || 0) / 1e6, 0) }),
    model: () => t("The machine gets the model."),
    learning: () => n.checking ? t("Checking what it learned…") : t("Learning: round {n} of at most {most}", { n: (n.update || 0) + 1, most: n.most || 1 }),
    fetching: () => t("Checking what it learned…"),
  }[n.phase] || (() => t("The machine starts. This can take some minutes.")))();
  let seen = false;
  async function draw() {
    const s = await get("gpu");
    const n = s.news.last || {};
    if (s.rented && s.rented.worker !== w.name) return void box.replaceChildren(said(t("A machine is still rented.") + " " + s.rented.worker));
    if (s.news.busy) {
      seen = true;
      told.className = "told";
      told.textContent = step(n) + (n.spent ? " " + t("So far about ${cost}.", { cost: money(n.spent) }) : "");
      if (!box.querySelector(".stop")) {
        const stop = button(t("Stop"), "gpu-stop");
        stop.className = "stop";
        box.replaceChildren(told, el("div", { className: "acts" }, stop));
      }
      setTimeout(() => { if (box.isConnected) draw().catch(failed); }, 3000);
      return;
    }
    if (s.rented) {
      told.className = "told wrong";
      told.textContent = [n.error || n.still_running ? plain(n.error || n.still_running) : "", t("A machine is still rented."), t("It may still cost money. Continue, stop it here, or end it at console.runpod.io.")].join(" ").trim();
      return void box.replaceChildren(told, el("div", { className: "acts" }, button(t("Continue"), "gpu-continue"), button(t("Stop"), "gpu-stop")));
    }
    if (seen) {
      seen = false;
      if (n.error) failed(n.error);
      else {
        const text = t("The machine is ended. It cost about ${cost}.", { cost: money(n.spent || 0) });
        say(text);
        if (n.done) {
          const u = n.unseen;
          await after(box);
          const card = [...$("talk").children].find((c) => c.ariaLabel === w.name);
          return void card?.append(said([t("It now knows {n} of {total} corrections.", { n: n.learned, total: n.total }),
            u ? t("Your examples it never saw: off by {before} before, {after} now. Lower is better.", { before: number(u.before, 2), after: number(u.after, 2) }) : "", text].join(" ")));
        }
        told.className = "told";
        told.textContent = text;
      }
    }
    if (!s.connected) {
      const key = el("input", { type: "password", autocomplete: "off", ariaLabel: t("Your Runpod key") });
      return void box.replaceChildren(el("label", {}, t("Your Runpod key"), key),
        el("div", { className: "acts" }, button(t("Save"), "gpu-connect", () => ({ key: key.value }))), told);
    }
    box.replaceChildren(el("div", { className: "acts" }, button(t("Show free cards"), "gpu-list", () => ({ worker: w.name }), choose),
      button(t("Erase the key"), "gpu-disconnect")), told);
  }
  function choose(all) {
    const card = el("select", { ariaLabel: t("Show free cards") }, ...all.map((o, i) => el("option", { value: i, textContent: t("{name}, {memory} GB, ${price} an hour", { name: o.name, memory: o.memory, price: money(o.price) }) })));
    const minutes = el("input", { type: "number", min: 10, max: 1440, step: 10, value: 60 });
    const most = said("");
    const cost = () => { most.textContent = t("At most ${cost}, from your balance at Runpod.", { cost: money(all[card.value].price * minutes.value / 60) }); };
    card.onchange = minutes.oninput = cost;
    cost();
    box.replaceChildren(card, el("label", {}, t("Minutes at most"), minutes), most,
      el("div", { className: "acts" }, button(t("Rent and teach"), "gpu-rent", () => ({ worker: w.name, id: all[card.value].id, price: all[card.value].price, minutes: +minutes.value }))), told);
  }
  const all = el("details", { className: "rent" }, el("summary", { textContent: t("Teach it on a rented graphics card") }),
    said(t("The machine belongs to Runpod and you pay them, with your own key. It gets this worker's model and examples, and is erased when the work is done, the time is over or you stop it.")), box);
  all.ontoggle = () => { if (all.open) draw().catch(failed); };
  return all;
}

function workerCard(w, teachable, files, after) {
  const name = (n) => (n ? t("Version {n}", { n }) : t("Untrained model"));
  const card = el("article", { className: "change", ariaLabel: w.name }, el("h3", { textContent: w.name }),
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
      bar.append(action(t("Use"), "keep", { worker: w.name, version: v.number }, after, { about: name(v.number) }),
        action(t("Refuse"), "version-reject", { worker: w.name, version: v.number }, after, { sure: t("Erase this version?"), about: name(v.number) }));
    }
    card.append(bar);
  }
  if (w.using) card.append(el("div", { className: "acts" }, action(t("Undo the last choice"), "version-undo", { worker: w.name }, after)));
  card.append(examplesCard(w, files, after));
  if (teachable || files.length) card.append(teachButton("worker:" + w.name, after), gpuCard(w, after));
  else if (!w.versions.length) card.append(said(t("Not trained yet. Correct its answers and allow it to learn from them.")));
  return card;
}

function correctionCard(c, after) {
  const state = c.status === "waiting" ? t("Waiting for your review") : c.status === "rejected" ? t("Refused") : c.may_train ? t("May be used for training") : t("Approved, but not for training");
  const may = el("input", { type: "checkbox", checked: c.may_train });
  const bar = el("div", { className: "acts" });
  bar.append(action(t("Save"), "correction-approve", () => ({ id: c.id, may_train: may.checked }), after, { quiet: false }));
  if (c.status !== "rejected") bar.append(action(t("Refuse"), "correction-reject", { id: c.id }, after));
  bar.append(action(t("Erase"), "correction-forget", { id: c.id }, after, { sure: t("Erase for good?") }));
  const part = (title, text) => { const body = el("div", { dir: "auto" }); render(body, text); return [el("h4", { textContent: title }), body]; };
  return el("details", { className: "change reply" },
    el("summary", {}, el("span", { dir: "auto", textContent: c.prompt.split("\n")[0].slice(0, 90) }), el("small", { textContent: state })),
    ...part(t("Question"), c.prompt), ...part(t("Wrong answer"), c.wrong), ...part(t("Right answer"), c.right),
    el("label", { className: "check" }, may, t("My worker may learn from this on this computer")), bar);
}

async function showWorkers() {
  if (busy) return;
  enter("workers", t("Workers"));
  $("talk").replaceChildren(glass());
  await drawWorkers();
  $("talk").scrollTop = 0;
  chats();
}

async function drawWorkers() {
  const [models, workers, corrections, files] = await Promise.all([get("models"), get("workers"), get("corrections"), get("examples")]);
  if (place !== "workers") return; // the user went on
  const here = $("talk");
  const redraw = async (from) => {
    if (place !== "workers") return;
    const [at, card] = [here.scrollTop, [...here.children].findIndex((c) => c.contains(from))];
    await fillWho();
    await drawWorkers();
    here.scrollTop = at;
    if (lost()) land(here.children[Math.min(card, here.children.length - 1)]);
  };
  const ready = models.filter((m) => m.installed && m.chats);
  const parts = [];
  if (!ready.length) {
    parts.push(el("div", { className: "intro" }, el("h2", { textContent: t("First, get a model") }),
      el("p", { textContent: t("It is downloaded once and then runs on this computer, also without internet. The larger one gives better answers and needs a computer with 16 GB of memory.") })));
  } else {
    parts.push(el("div", { className: "intro" }, el("h2", { textContent: t("Your workers") }),
      el("p", { textContent: t("A worker learns only from corrections you allow. You choose which version it uses, and can always go back.") })));
    parts.push(...(workers.length ? workers.map((w) => workerCard(w, corrections.some((c) => c.may_train && c.status === "approved"), files.filter((f) => f.worker === w.name), redraw)) : [said(t("You have no worker yet. Give the first one a name."))]));
    const name = el("input", { id: "worker-name", dir: "ltr", placeholder: "developer", required: true, maxLength: 40 });
    const from = el("select", { id: "worker-model", ariaLabel: t("Starts from") }, ...ready.map((m) => el("option", { value: m.name, textContent: m.name })));
    const told = el("p", { className: "told wrong", role: "alert" });
    const form = el("form", { className: "job" }, el("label", { htmlFor: "worker-name", textContent: t("New worker") }),
      el("div", { className: "line" }, name, from, el("button", { textContent: t("Create") })), told);
    form.onsubmit = async (e) => {
      e.preventDefault();
      try {
        if (busy) throw new Error(t("Your worker is still busy with something else."));
        await get("worker-new", { name: name.value.trim(), model: from.value });
        await redraw(form);
      } catch (err) { told.textContent = err.message; }
    };
    parts.push(form);
    parts.push(registryCard());
    parts.push(el("h2", { textContent: t("Corrections") }));
    parts.push(...(corrections.length ? corrections.map((c) => correctionCard(c, redraw)) : [said(t("None yet. Use Correct under an answer, or change a repair in your editor."))]));
  }
  if (!ready.length) parts.push(...models.filter((m) => m.chats).map((m) => modelCard(m, redraw)));
  here.replaceChildren(...parts);
}

// ---- the public registry of workers

let registryOpen = false;

// Closed at first: nobody is asked anything before the user opens it.
function registryCard() {
  const inside = el("div");
  const card = el("details", { className: "change more" }, el("summary", { textContent: t("Public registry") }), inside);
  card.ontoggle = () => {
    registryOpen = card.open;
    if (card.open && !inside.children.length) drawRegistry(inside);
  };
  card.open = registryOpen;
  return card;
}

async function drawRegistry(into) {
  const about = said(t("Let others check who made a worker and which version they got. You sign in your browser with your own wallet. A fingerprint of the version and the address of your wallet become public, for ever."));
  const redraw = () => drawRegistry(into);
  into.replaceChildren(about, glass());
  try {
    const { contract, going, error } = await get("registry-status");
    if (going) {
      into.replaceChildren(about, glass(t("A page for signing is open in your browser. Sign there with your wallet.")),
        el("div", { className: "acts" }, el("button", { type: "button", className: "quiet", textContent: t("Stop"), onclick: () => get("registry-stop", {}) })));
      return await follow("workers", async () => {
        if (!into.isConnected) return false;
        if ((await get("registry-status")).going) return true;
        await redraw();
        return false;
      });
    }
    const parts = error ? [wrong(plain(error))] : [];
    if (!contract) {
      const at = el("input", { dir: "ltr", required: true, autocomplete: "off", placeholder: "0x…", maxLength: 100 });
      const told = el("div", { role: "alert" }), go = el("button", { textContent: t("Save") });
      const form = el("form", { className: "job" }, ...field("registry-address", t("Address of the registry"), at), go, told);
      form.onsubmit = async (e) => {
        e.preventDefault();
        go.disabled = true;
        try {
          await get("registry-use", { address: at.value });
          await redraw();
        } catch (err) { told.replaceChildren(wrong(err.message)); }
        go.disabled = false;
      };
      return into.replaceChildren(about, ...parts, form);
    }
    const all = await get("registry-show");
    for (const { worker, id, versions } of all) {
      parts.push(el("h3", { textContent: worker + (id ? " · " + t("Number {n}", { n: id }) : "") }));
      for (const v of [...versions].reverse()) {
        const name = t("Version {n}", { n: v.number });
        const bar = el("div", { className: "line version" }, el("span", { textContent: `${name} · ${v.revoked ? t("Revoked") : v.registered ? t("Registered") : t("Not registered")}` }));
        const sign = (text, more) => action(text, "registry-sign", { worker, version: v.number, revoke: v.registered }, redraw, { about: name, ...more });
        if (!v.registered) bar.append(sign(t("Register")));
        else if (!v.revoked) bar.append(sign(t("Revoke"), { sure: t("Revoke for ever?") }));
        parts.push(bar);
      }
    }
    if (!all.length) parts.push(said(t("No worker has a trained version yet.")));
    into.replaceChildren(about, ...parts);
  } catch (err) { into.replaceChildren(about, wrong(err.message)); }
}

// ---- models

// All models, also those not downloaded yet. `name` is the one to go to.
async function showModels(name) {
  if (busy) return;
  enter("models", t("Models"));
  $("talk").replaceChildren(glass());
  await drawModels();
  $("talk").scrollTop = 0;
  if (name) goTo(name);
  chats();
}

function goTo(name) {
  const card = [...$("talk").children].find((c) => c.ariaLabel === name);
  card?.scrollIntoView({ block: "center" });
  card?.querySelector("button")?.focus({ preventScroll: true });
}

async function drawModels() {
  const models = await get("models");
  if (place !== "models") return; // the user went on
  const redraw = async (from) => {
    if (place !== "models") return;
    const [at, name] = [$("talk").scrollTop, from.closest(".change").ariaLabel];
    await fillWho();
    await drawModels();
    $("talk").scrollTop = at;
    if (lost()) goTo(name);
  };
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: t("Models") }),
      el("p", { textContent: t("Download one or more. Each runs on this computer, also without internet. Choose one at the top of the window.") })),
    ...models.map((m) => modelCard(m, redraw)), ownModel());
}

// A button for long work that shows how far it is and can be stopped. `body`
// is asked when it starts; `done` gets the last message.
function longWork(name, path, body, done, { quiet = false, about = "" } = {}) {
  const go = el("button", { type: "button", className: quiet ? "quiet" : "" }), told = said(""), bar = el("progress", { max: 100, value: 0 });
  told.hidden = bar.hidden = true;
  told.setAttribute("role", "status");
  label(go, name, about);
  const steps = { trying: () => t("Trying it…"), base: (x) => `${t("Download")}: ${x.base}`, percent: (x) => `${x.percent}%`, testing: (x) => t("Testing… {percent}%", { percent: x.testing }) };
  go.onclick = async () => {
    if (go.textContent === t("Stop")) return void call("stop");
    if (busy) return;
    const wanted = body();
    if (!wanted) return;
    working(true);
    label(go, t("Stop"), about);
    told.className = "told";
    told.textContent = t("Loading…");
    told.hidden = bar.hidden = false;
    bar.ariaLabel = name;
    let last = null;
    try {
      await stream(path, wanted, (messages) => {
        for (const x of messages) {
          const step = Object.keys(steps).find((k) => k in x);
          if (step) told.textContent = steps[step](x);
          bar.value = x.percent ?? x.testing ?? bar.value;
          if (x.done || x.error) last = x;
        }
      });
    } catch (err) { last = { error: err.message }; }
    working(false);
    bar.hidden = true;
    label(go, name, about);
    told.textContent = last?.done ? "" : last?.error === "stopped" ? t("Stopped") : plain(last?.error) || t("The connection ended before the work was done.");
    told.hidden = !!last?.done;
    told.classList.toggle("wrong", !last?.done && last?.error !== "stopped");
    if (last?.done) await done(last);
    else say(told.textContent);
  };
  return [el("div", { className: "acts" }, go), told, bar];
}

function ownModel() {
  const from = el("input", { dir: "ltr", spellcheck: false }), licence = el("input", { dir: "ltr", spellcheck: false, maxLength: 100 });
  const told = el("div", { role: "status" });
  // What Ollama already keeps here needs no download.
  const have = el("div");
  get("ollama").then((all) => all.length && have.append(said(t("Or choose one you have in Ollama:")),
    el("div", { className: "acts" }, ...all.map((name) => el("button", { type: "button", className: "quiet", dir: "ltr", textContent: name, onclick: () => { from.value = "ollama:" + name; from.focus(); } }))))).catch(() => {});
  const form = el("form", { className: "job", onsubmit: (e) => e.preventDefault() },
    ...field("own-from", t("A folder on this computer, or a model on Hugging Face such as Qwen/Qwen3-0.6B"), from),
    ...field("own-licence", t("Its licence, if it is not on its page"), licence),
    said(t("A GGUF file works too: give its whole path.")), have,
    ...longWork(t("Add"), "model-add", () => from.value.trim() && { from: from.value, license: licence.value }, async (r) => {
      await fillWho();
      if (place !== "models") return;
      await drawModels();
      goTo(r.name);
      if (!r.public) $("talk").querySelector(`[aria-label="${r.name}"]`)?.append(said(t("Others cannot get this model, so a worker trained on it cannot be sold.")));
      say(`${r.name}: ${t("Installed")}`);
    }), told);
  return el("section", {}, el("h2", { textContent: t("Add your own model") }), said(t("Only models of the types qwen2, qwen3 and llama run here. Each is tried once before it stays.")), form);
}

// ---- the market for trained workers

const tested = (x, who) => said(who === "creator"
  ? t("Its creator measured: {after} of {total} general questions right, {before} before it was trained.", x)
  : t("A reviewer measured: {after} of {total} general questions right, {before} before it was trained.", x));
// The same questions, before and after the training
const bars = (x) => el("div", { className: "bars", ariaHidden: "true" }, ...[[x.before, ""], [x.after, "now"]].map(([n, now]) => {
  const line = el("i", { className: now }, el("b"));
  line.firstChild.style.width = (100 * n) / x.total + "%";
  return line;
}));
// A card with the living picture that belongs to this worker
function goods(id, tag, price) {
  const [, by, name] = /^(?:(.*)\/)?(.*?)(?:@.*)?$/.exec(id);
  return el("article", { className: "good", ariaLabel: id }, el("div", { className: "cover" }, living(by + "/" + name),
    el("div", { className: "top" }, el("span", { className: "chip", textContent: tag || "" }), ...(price ? [el("span", { className: "chip price", textContent: price })] : [])),
    el("div", {}, el("h3", { dir: "auto", textContent: name }), el("p", { dir: "ltr", textContent: id }))));
}
const shelf = (cards) => el("div", { className: "shelf" }, ...cards);
let part = "find"; // which part of the market is open
const day = (seconds) => new Date(seconds * 1000).toLocaleDateString(language, { dateStyle: "medium" });
const money = (millionths) => number(millionths / 1e6, 2);

async function showMarket() {
  if (busy) return;
  enter("market", t("Market"));
  $("talk").replaceChildren(glass());
  await drawMarket();
  $("talk").scrollTop = 0;
  chats();
}

async function drawMarket() {
  const status = await get("market-status");
  if (place !== "market") return;
  const intro = el("div", { className: "intro" }, living("Langrad market", "wave"), el("h2", { textContent: t("Market") }),
    el("p", { textContent: t("Find workers that others trained, or hand in one of yours. A reviewer tests each one first. That is no promise that it is good or safe for your work.") }));
  const at = el("input", { dir: "ltr", type: "url", required: true, placeholder: "https://", value: status.site || "https://market.langrad.com" });
  const told = el("div", { role: "alert" });
  const choose = el("form", { className: "job", hidden: status.connected }, ...field("market-site", t("Address of the market"), at), el("button", { className: "quiet", textContent: t("Use this market") }), told);
  choose.onsubmit = async (e) => {
    e.preventDefault();
    told.replaceChildren();
    try { await get("market-use", { site: at.value }); await drawMarket(); } catch (err) { told.replaceChildren(wrong(err.message)); }
  };
  const rest = el("div", { className: "market" });
  $("talk").replaceChildren(intro, choose, rest);
  if (!status.site) return;
  const redraw = async () => { if (place === "market") await drawMarket(); };
  const state = said(status.connected ? t("Connected to {site}", { site: status.site }) : "");
  state.setAttribute("role", "status");
  const bar = el("div", { className: "acts" });
  if (status.connected) bar.append(action(t("Disconnect"), "market-disconnect", {}, redraw, { sure: t("Disconnect") + "?" }));
  else bar.append(connecting(state, redraw));
  bar.append(action(t("Open the market's page"), "market-open", {}, (b) => { b.disabled = false; }));
  rest.append(state, bar);
  const found = el("div"), words = el("input", { dir: "auto", type: "search", maxLength: 60 });
  const look = async () => {
    found.replaceChildren(glass());
    try {
      const all = await get("market-search", { words: words.value.trim() });
      found.replaceChildren(all.length ? shelf(all.map((w) => offerCard(w, status.connected))) : said(t("Nothing found.")));
    } catch (err) { found.replaceChildren(wrong(err.message)); }
  };
  const find = el("section", {}, el("form", { className: "job find", onsubmit: (e) => { e.preventDefault(); look(); } }, ...field("market-words", t("Look for workers"), words), el("button", { textContent: t("Look") })), found);
  look();
  if (!status.connected) return void rest.append(find);
  const own = el("div");
  own.append(find, glass());
  rest.append(own);
  try {
    const [me, workers] = await Promise.all([get("market-me"), get("workers")]);
    if (place !== "market") return;
    own.replaceChildren(...sections([["find", t("Look for workers"), find], ...myMarket(me, workers, redraw)]));
  } catch (err) { own.replaceChildren(find, wrong(err.message)); }
}

// One part at a time, chosen by the buttons above them
function sections(all) {
  if (!all.some(([id]) => id === part)) part = "find";
  const buttons = all.map(([id, name, body]) => {
    const b = el("button", { type: "button", className: "quiet", textContent: name });
    b.onclick = () => { part = id; show(); };
    return [id, b, body];
  });
  const show = () => { for (const [id, b, body] of buttons) { b.setAttribute("aria-pressed", id === part); body.hidden = id !== part; } };
  show();
  return [el("div", { className: "parts", role: "group", ariaLabel: t("Market") }, ...buttons.map(([, b]) => b)), ...buttons.map(([, , body]) => body)];
}

// The person allows it on the market's page; this one asks until then.
function connecting(state, after) {
  const b = el("button", { type: "button", textContent: t("Connect this computer") });
  b.onclick = async () => {
    b.disabled = true;
    state.className = "told";
    try {
      const { code } = await get("market-connect");
      state.className = "told look";
      state.textContent = t("Allow it on the page that opened in your browser, if the code there is {code}.", { code });
      let done = false;
      await follow("market", async () => !(done = !state.isConnected || (await get("market-wait")).connected));
      if (done && state.isConnected) return void (await after());
    } catch (err) {
      state.className = "told wrong";
      state.textContent = err.message;
    }
    b.disabled = false;
  };
  return b;
}

function getButton(id, version, before) {
  return longWork(t("Add to my workers"), "market-get", () => ({ id }), async (r) => {
    await fillWho();
    before.replaceChildren(said(t("Added as {name}. Choose it at the top of the window.", { name: r.worker }), true));
    say(before.textContent);
  }, { about: id });
}

function offerCard(w, connected) {
  const offers = w.offers || [], free = offers.some((o) => o.price === 0 && o.kind !== "api"), paid = offers.find((o) => o.price > 0);
  const whole = goods(w.id, w.base && w.base.name, free ? t("Free") : paid && "$" + money(paid.price)), card = el("div", { className: "body" }, el("p", { dir: "auto", textContent: w.about }));
  whole.append(card);
  if (w.checked || w.tests) card.append(bars(w.checked || w.tests));
  if (w.base) card.append(said(t("Trained on {name}", { name: `${w.base.name} (${w.base.license}, ${amount(w.base.bytes)})` })));
  if (w.tests) card.append(tested(w.tests, "creator"));
  if (w.checked) card.append(tested(w.checked, "reviewer"));
  card.append(el("details", {}, el("summary", { textContent: t("What others may do with it") }), el("p", { dir: "auto", textContent: w.terms })));
  if (!free && paid) card.append(said(t("Costs ${price}. Buy it on the market's page, then add it here.", { price: money(paid.price) })));
  if (!connected || !free) return whole;
  const before = el("div");
  card.append(...getButton(w.id, w.version, before), before);
  get("market-needs", { version: w.version }).then(({ missing: m }) => {
    if (m) before.append(said(t("The model {name} is downloaded first: {size}, licence {license}.", { name: m.name, size: amount(m.bytes), license: m.license })));
  }).catch((err) => before.append(wrong(err.message)));
  return whole;
}

function myMarket(me, workers, redraw) {
  const parts = [];
  const states = { review: t("Waiting for a review"), active: t("On the market"), refused: t("Refused"), withdrawn: t("Taken off the market"), blocked: t("Blocked") };
  if (me.licences.length) parts.push(["licences", t("Your licences"), el("section", {}, shelf(me.licences.map((l) => {
    const ended = l.until && l.until * 1000 < Date.now(), blocked = l.state === "blocked";
    const whole = goods(l.worker, blocked ? t("Blocked") : ended ? t("Ended") : l.until ? t("Until {date}", { date: day(l.until) }) : ""), card = el("div", { className: "body" });
    if (blocked) card.append(said(t("Blocked, because it is not safe"), true));
    if (!blocked && !ended && l.kind !== "api") {
      const before = el("div");
      card.append(...getButton(l.worker, l.version, before), before);
    }
    if (card.firstChild) whole.append(card);
    return whole;
  })))]);
  parts.push(["sell", t("Hand in a worker"), el("section", {}, handIn(workers.filter((w) => w.using), redraw))]);
  if (me.work.length) parts.push(["work", t("Your work"), el("section", {}, said(t("Earned: ${paid} paid out, ${ready} ready, ${waiting} waiting.", { paid: money(me.earned.paid), ready: money(me.earned.ready), waiting: money(me.earned.waiting) })),
    shelf(me.work.map((w) => {
      const whole = goods(w.id, states[w.state] || w.state);
      if (w.note) whole.append(el("div", { className: "body" }, said(w.note)));
      return whole;
    })))]);
  if (me.holder) parts.push(["holder", t("Token benefits"), el("section", {}, ...holderCard(me.holder, me.pass))]);
  if (me.queue.length) parts.push(["queue", t("Waiting for your test"), el("section", {}, shelf(me.queue.map(queueCard)))]);
  return parts;
}

// What the tokens in the person's wallet bring. Only shown; units are claimed
// on the website.
function holderCard(h, pass) {
  const free = said(t("Nothing is locked, spent or approved: holding is enough. What runs on this computer is free for everybody."));
  if (!h.token) return [said(t("This market names no token, so there are no levels here.")), free];
  const n = (v) => new Intl.NumberFormat(language, { maximumFractionDigits: 2 }).format(v / 1e9), s = h.standing;
  const name = (l) => l?.name || t("No level");
  const out = [said(t("You hold {n} tokens. Your level today: {level}.", { n: n(s.holds), level: name(s.today) }), true)];
  if (s.tomorrow?.name !== s.today?.name) out.push(said(t("From the next midnight (UTC): {level}, if you move nothing until then.", { level: name(s.tomorrow) })));
  if (pass?.units) out.push(said(t("Units left today: {left} of {units}.", { left: number(pass.left, 0), units: number(pass.units, 0) })));
  else if (s.today?.daily_units) out.push(said(t("Claim today's units on the website.")));
  out.push(el("ul", {}, ...h.levels.map((l) => el("li", { textContent: l.daily_units > 0
    ? t("{level}: from {n} tokens, {units} service units a day", { level: l.name, n: n(l.from), units: number(l.daily_units, 0) })
    : t("{level}: from {n} tokens", { level: l.name, n: n(l.from) }) }))), free);
  return out;
}

function handIn(workers, redraw) {
  if (!workers.length) return said(t("No worker has a trained version yet."));
  const worker = el("select", {}, ...workers.map((w) => el("option", { value: w.name, textContent: `${w.name} · ${w.model}` })));
  const name = el("input", { dir: "ltr", required: true, minLength: 2, maxLength: 40, pattern: "[a-z0-9\\-]+", spellcheck: false });
  const about = el("textarea", { dir: "auto", required: true, maxLength: 4000 }), terms = el("textarea", { dir: "auto", required: true, maxLength: 20000 });
  const price = el("input", { dir: "ltr", required: true, value: "0", inputMode: "decimal", pattern: "[0-9]{1,6}(\\.[0-9]{1,2})?" });
  const days = el("input", { dir: "ltr", type: "number", min: 1, max: 3660 }), paid = el("input", { type: "checkbox" });
  const sure = el("div"), box = el("div");
  const form = el("form", { className: "job", onsubmit: (e) => e.preventDefault() }, ...field("sell-worker", t("Worker"), worker), ...field("sell-name", t("Name on the market, in small letters"), name),
    ...field("sell-about", t("What it does, and how you tested it"), about), ...field("sell-terms", t("What others may do with it"), terms),
    ...field("sell-price", t("Price in dollars; 0 is free"), price), ...field("sell-days", t("Days a licence lasts; empty means for ever"), days),
    el("label", { className: "check" }, paid, t("Others may also use it for paid work")),
    ...longWork(t("Test it and show me everything"), "market-look", () => form.reportValidity() && { worker: worker.value, name: name.value, about: about.value, terms: terms.value, price: price.value, days: Number(days.value) || null, commercial: paid.checked },
      ({ ready: r, approval }) => {
        const back = () => { sure.replaceChildren(); form.hidden = false; form.querySelector("button").focus(); };
        const go = action(t("Hand it in"), "market-publish", { approval }, async () => { part = "work"; await redraw(); say(t("Handed in. Others can get it after a review.")); }, { quiet: false });
        const card = el("article", { className: "change", ariaLabel: r.wanted.name }, el("h3", { textContent: `${r.wanted.worker} → ${r.wanted.name}` }), said(r.site), ...(r.note ? [said(r.note, true)] : []), tested(r.tests, "creator"),
          said(t("You must be allowed to sell work based on {name}, licence {license}.", { name: r.base.name, license: r.base.license }), true),
          said(t("Everybody who gets this worker can bring out what it learned. Read all of it."), true),
          ...r.lessons.map((l) => el("div", { className: "reply" }, ...(l.look ? [said(t("Look closely: this may be personal."), true)] : []), el("p", { dir: "auto", textContent: l.question }), el("p", { dir: "auto", textContent: l.answer }))));
        if (r.forgotten) card.append(said(t("It also learned from {n} corrections that you have forgotten since. Teach it again to be sure.", { n: r.forgotten }), true));
        if (r.unknown) card.append(said(t("Langrad does not know everything this version learned from. You must know it."), true));
        card.append(said(t("A correction you changed after the training is shown as it is now, not as it was learned.")),
          el("div", { className: "acts" }, go, el("button", { type: "button", className: "quiet", textContent: t("Back"), onclick: back })));
        sure.replaceChildren(card);
        form.hidden = true;
        card.scrollIntoView({ block: "start" });
        card.querySelector(".acts .quiet").focus();
      }));
  box.append(form, sure);
  return box;
}

function queueCard(w) {
  const ask = el("input", { dir: "auto", maxLength: 1000 }), told = el("div", { role: "status" });
  const whole = goods(w.id, w.base && w.base.name), card = el("div", { className: "body" }, el("p", { dir: "auto", textContent: w.about }));
  whole.append(card);
  if (w.tests) card.append(tested(w.tests, "creator"));
  card.append(el("div", { className: "job" }, ...field("ask-" + w.version, t("Ask it this too, with and without what it learned"), ask)),
    ...longWork(t("Test it"), "market-check", () => ({ version: w.version, ask: ask.value }), (r) => {
      told.replaceChildren(bars(r.tests), tested(r.tests, "reviewer"), ...r.answers.flatMap((a) => [said(t("Without: {text}", { text: a.without })), said(t("With: {text}", { text: a.with }))]),
        said(t("Allow or refuse it on the market's page."), true));
    }, { about: w.id }), told);
  return whole;
}

// ---- public addresses on the chain

// Exact amounts can have 18 places after the point; a few digits are enough.
function brief(amount) {
  const [, sign, whole, rest = ""] = /^([+-]?)(\d+)(?:\.(\d+))?$/.exec(amount) || [];
  if (!whole) return amount;
  const places = whole === "0" ? (/^0*/.exec(rest)[0].length + 4) : 4;
  const cut = rest.slice(0, places).replace(/0+$/, "");
  const point = new Intl.NumberFormat(language).formatToParts(1.5).find((p) => p.type === "decimal").value;
  return sign + new Intl.NumberFormat(language, { numberingSystem: "latn" }).format(BigInt(whole)) + (cut ? point + cut : "");
}

function eventCard(e) {
  const coin = e.symbol || t("Token contract: {address}", { address: e.token.slice(0, 8) + "…" });
  const [name, other] = [e.name, e.other];
  const amount = e.amount === "item" ? `1 ${coin}` : `${brief(e.amount)} ${coin}`;
  const words = {
    received: () => t("{name} received {amount}", { name, amount }),
    sent: () => t("{name} sent {amount}", { name, amount }),
    balance: () => t("The ETH of {name} changed by {amount}", { name, amount: brief(e.amount) + " ETH" }),
    outgoing: () => t("New transactions sent by {name}: {n}", { name, n: e.amount }),
  }[e.kind] || (() => {
    if (!e.kind.startsWith("may spend")) return e.risk === "wallet has code" ? t("{name} was a plain wallet and now has program code", { name }) : t("The contract {name} was changed", { name });
    if (e.amount === "0") return t("{other} may no longer spend {coin} of {name}", { other, coin, name });
    return e.amount === "all" ? t("{other} may now spend ALL {coin} of {name}", { other, coin, name }) : t("{other} may now spend {amount} of {name}", { other, amount, name });
  });
  const when = new Date(e.seen * 1000).toLocaleString(language, { dateStyle: "medium", timeStyle: "short" });
  const state = e.state === "new" ? t("Not final yet") : e.state === "reversed" ? t("Taken back: this did not happen in the end") : "";
  const card = el("article", { className: "change" }, el("h3", { dir: "auto", textContent: words() }), said([when, state].filter(Boolean).join(" · ")));
  if (e.other) card.append(said(t("Other address: {address}", { address: other })));
  if (e.token && e.symbol) card.append(said(t("Token contract: {address}", { address: e.token })));
  if (e.transaction) card.append(said(t("Transaction: {id}", { id: e.transaction })));
  const danger = e.state !== "reversed" && (e.kind === "outgoing" || e.risk === "wallet has code" || (e.risk || "").startsWith("can take"));
  if (danger) card.append(said(t("If you did not do this, your wallet may be in danger. Move what is left to a new wallet."), true));
  else if (e.kind === "received" || e.kind === "sent") card.append(said(t("Anyone can give a token any name. Compare the contract address.")));
  return card;
}

async function showWatch() {
  if (busy) return;
  enter("crypto", t("Crypto watch"));
  $("talk").replaceChildren(glass());
  await drawWatch();
  $("talk").scrollTop = 0;
  chats();
}

async function drawWatch() {
  const { watched, events } = await get("watch");
  if (place !== "crypto") return; // the user went on
  const redraw = () => drawWatch();
  const line = (id, text, input) => [el("label", { htmlFor: id, textContent: text }), Object.assign(input, { id })];
  const address = el("input", { dir: "ltr", required: true, placeholder: "0x…", autocomplete: "off", spellcheck: false, maxLength: 400 });
  const name = el("input", { dir: "auto", required: true, maxLength: 40 });
  const eth = el("input", { dir: "ltr", required: true, inputMode: "decimal", value: "0.1" });
  const test = el("input", { type: "checkbox" });
  const told = el("p", { className: "told wrong", role: "alert" });
  const form = el("form", { className: "job" }, ...line("watch-address", t("Address to watch"), address), ...line("watch-name", t("Name"), name),
    ...line("watch-eth", t("Tell me when its ETH changes by"), eth), el("label", { className: "check" }, test, t("This address is on the test network")),
    said(t("The chain service sees which addresses you watch.")), el("button", { textContent: t("Watch") }), told);
  form.onsubmit = async (e) => {
    e.preventDefault();
    told.textContent = "";
    try {
      await get("watch-add", { address: address.value, name: name.value, eth: eth.value.replace(",", "."), test: test.checked });
      await get("watch-check").catch(() => {}); // looked at again every minute
      await drawWatch();
    } catch (err) {
      if (/private key/.test(err.cause || "")) address.value = ""; // never leave it on the screen
      told.textContent = err.message;
    }
  };
  const cards = watched.map((w) => el("article", { className: "change", ariaLabel: w.name }, el("h3", { dir: "auto", textContent: w.name }),
    said([w.balance === null ? "" : `${brief(w.balance)} ETH`, w.network === 4663 ? "Robinhood Chain" : "Robinhood Chain Testnet"].filter(Boolean).join(" · ")),
    el("p", { className: "told", dir: "ltr", textContent: w.address }),
    el("div", { className: "acts" }, action(t("Stop watching"), "watch-remove", { id: w.id }, redraw, { sure: t("Stop and erase what was found?"), about: w.name }))));
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: t("Crypto watch") }),
      el("p", { textContent: t("Watches public addresses on Robinhood Chain and tells you about transfers, permissions and changed contracts. It only looks: it never needs a key and cannot move money.") })),
    ...(cards.length ? cards : [said(t("Nothing is watched yet."))]), form, el("h2", { textContent: t("Events") }),
    ...(watched.length ? [el("div", { className: "acts" }, action(t("Check now"), "watch-check", {}, redraw))] : []),
    ...(events.length ? events.map(eventCard) : [said(t("Nothing found yet. New events appear here while Langrad is open."))]));
}

// New events show by themselves, but never while the user is typing.
setInterval(() => {
  const form = $("talk").querySelector(".job");
  if (place !== "crypto" || !form || form.contains(document.activeElement) || form.querySelector("input").value) return;
  const [at, had] = [$("talk").scrollTop, document.activeElement];
  if ($("talk").contains(had) && had !== $("talk")) return;
  drawWatch().then(() => ($("talk").scrollTop = at)).catch(() => {});
}, 30000);

// ---- sharing a worker, and the workers of others

const field = (id, text, input) => [el("label", { htmlFor: id, textContent: text }), Object.assign(input, { id })];
const copyButton = (name, value, about) => {
  const b = el("button", { type: "button", className: "quiet" });
  label(b, name, about);
  b.onclick = async () => {
    await navigator.clipboard.writeText(value);
    label(b, t("Copied"), about);
    say(t("Copied"));
    setTimeout(() => label(b, name, about), 1500);
  };
  return b;
};
// Ask again every second while `more` says so and the page is on screen.
async function follow(name, more) {
  while (place === name && (await more())) await new Promise((r) => setTimeout(r, 1000));
}

async function showShare() {
  if (busy) return;
  enter("share", t("Share"));
  $("talk").replaceChildren(glass());
  const [all, status] = await Promise.all([get("who"), get("share-status")]);
  if (place !== "share") return;
  const workers = all.filter((w) => w.id.startsWith("worker:"));
  const now = el("div"), others = el("div");
  const worker = el("select", {}, ...workers.map((w) => el("option", { value: w.name, textContent: w.name })));
  if (using.startsWith("worker:")) worker.value = using.slice(7);
  const name = el("input", { dir: "auto", maxLength: 40, placeholder: worker.value });
  worker.onchange = () => (name.placeholder = worker.value);
  const mine = el("input", { dir: "auto", maxLength: 40 });
  const hello = el("input", { dir: "auto", maxLength: 280, value: t("Hello! Ask me something.") });
  const about = el("textarea", { dir: "auto", maxLength: 2000 });
  const most = el("input", { dir: "ltr", type: "number", min: 1, max: 1000, value: 60, required: true });
  const open = el("input", { type: "checkbox" }), fresh = el("input", { type: "checkbox" });
  const told = el("div", { role: "alert" });
  const form = el("form", { className: "job" }, ...field("share-worker", t("Worker to share"), worker), ...field("share-name", t("Name visitors see"), name),
    ...field("share-by", t("Your name, if you want to show it"), mine), ...field("share-hello", t("Its first words"), hello),
    ...field("share-about", t("Instructions for its answers. Visitors may get them out of it."), about),
    ...field("share-most", t("Answers in an hour, for all visitors together"), most),
    el("label", { className: "check" }, open, t("Also show it in the public list, for everybody")),
    el("label", { className: "check" }, fresh, t("Make a new link; the old one never works again")),
    el("button", { textContent: t("Continue") }), told);
  const sure = el("div");
  const draw = ({ running: r, trouble }) => {
    form.hidden = !!r || !workers.length || !!sure.firstChild;
    if (!r) {
      const had = now.firstChild && lost(); // a button that waits has no focus
      now.replaceChildren(...(trouble ? [wrong(plain(trouble))] : []));
      if (had) form.querySelector("button").focus();
      return;
    }
    const state = r.state === "loading" ? t("Starting the model") : r.state === "ending" ? t("Stopped") : r.relays ? "" : t("Connecting…");
    const text = [state, t("Answers given: {n}", { n: r.answered }), ...(r.refused + r.failed ? [t("Questions refused: {n}", { n: r.refused + r.failed })] : [])].filter(Boolean).join(" · ");
    // Only the line changes, so that the buttons keep the focus.
    const line = now.querySelector(".told");
    if (line && now.querySelector(".link")) return void (line.textContent = text);
    now.replaceChildren(el("article", { className: "change", ariaLabel: r.worker }, el("h3", { textContent: t("{name} is shared", { name: r.worker }) }), said(text),
      el("p", { className: "link", dir: "ltr" }, el("code", { textContent: r.link })),
      el("div", { className: "acts" }, copyButton(t("Copy link"), r.link), action(t("Stop sharing"), "share-stop", {}, async () => {}))));
    if (lost()) land(now.firstChild);
  };
  const watch = () => follow("share", async () => {
    const s = await get("share-status");
    if (place === "share") draw(s);
    return s.running;
  }).catch((err) => now.replaceChildren(wrong(err.message)));
  form.onsubmit = async (e) => {
    e.preventDefault();
    told.replaceChildren();
    try {
      const r = await get("share-ask", { worker: worker.value, name: name.value, by: mine.value, hello: hello.value, about: about.value, most: Number(most.value), public: open.checked, new_link: fresh.checked });
      const back = (from) => {
        sure.replaceChildren();
        form.hidden = false;
        if (from) form.querySelector("button").focus();
      };
      const go = action(t("Share it now"), "share-start", { approval: r.approval }, () => {
        back();
        form.hidden = true;
        now.replaceChildren();
        return void watch();
      }, { quiet: false });
      sure.replaceChildren(el("article", { className: "change", ariaLabel: r.card.name }, el("h3", { dir: "auto", textContent: r.card.name }),
        said([r.card.by, r.card.model].filter(Boolean).join(" · ")), el("p", { dir: "auto", textContent: r.card.hello }),
        said(open.checked ? t("Everybody can find it in the public list and ask it.") : t("Everybody with the link can ask it."), true),
        ...(r.learned ? [said(t("It learned from your corrections and can repeat what is in them. Do not share it if they hold anything private."), true)] : []),
        el("div", { className: "acts" }, go, el("button", { type: "button", className: "quiet", textContent: t("Back"), onclick: back }))));
      form.hidden = true;
      go.focus();
    } catch (err) { told.replaceChildren(problem(err)); }
  };
  const list = el("button", { type: "button", className: "quiet", textContent: t("Show the public list") });
  list.onclick = async () => {
    list.disabled = true;
    others.replaceChildren(glass());
    try {
      const all = await get("share-list");
      others.replaceChildren(said(t("Strangers write these names and answers, and nobody checks them. Whoever shares a worker can read what you ask it.")),
        ...(all.length ? all.map(({ link, card: c }) => el("article", { className: "change", ariaLabel: c.name }, el("h3", { dir: "auto", textContent: c.name }), said([c.by, c.model, c.terms].filter(Boolean).join(" · ")),
          el("p", { dir: "auto", textContent: c.hello }), el("div", { className: "acts" }, copyButton(t("Copy link"), link, c.name)))) : [said(t("Nobody shares a worker with everybody right now."))]));
    } catch (err) { others.replaceChildren(wrong(err.message)); }
    list.disabled = false;
  };
  $("talk").replaceChildren(el("div", { className: "intro" }, el("h2", { textContent: t("Share a worker") }),
      el("p", { textContent: t("Others can talk to it through a link. It runs on this computer and answers only while Langrad is open. Visitors get its words and nothing else: no files, notes or chats.") })),
    now, form, sure, ...(workers.length ? [] : [said(t("You have no worker yet. Give the first one a name.")), el("button", { type: "button", className: "quiet", textContent: t("Workers"), onclick: () => page(showWorkers) })]),
    el("h2", { textContent: t("Shared by others") }), el("div", { className: "acts" }, list), others);
  draw(status);
  $("talk").scrollTop = 0;
  chats();
  if (status.running) watch();
}

// ---- looking into tokens, and launching a coin

const checks = () => ({
  "largest holder": t("Largest holder"), "ten largest holders": t("Ten largest holders"), "largest group of linked wallets": t("Largest group of linked wallets"),
  "still held by the first buyers": t("Still held by the first buyers"), holders: t("Number of holders"), "contract has an owner": t("The contract has an owner"),
  "code can be changed": t("The code can be changed"), "tokens made after the start": t("More tokens were made later"), "held by its creator": t("Held by its creator"),
  "other tokens of the creator, 13 days": t("Other tokens of its creator in 13 days"), "pool can be emptied": t("The pool can be emptied"),
});
const kinds = () => ({ wallet: t("Wallet"), contract: t("Contract"), creator: t("Creator"), pool: t("Pool"), sale: t("Not sold yet"), locked: t("Locked"), launchpad: t("Launchpad"), burned: t("Burned") });
const found = (text) => (/^yes/.test(text) ? t("Yes") : /^no/.test(text) ? t("No") : text);
const limit = (text) => {
  const [, value, way] = /^(\S+) at (most|least)$/.exec(text) || [];
  return !value ? found(text) : way === "most" ? t("at most {value}", { value }) : t("at least {value}", { value });
};

function reportCard({ report: r, checks: all }) {
  const broken = all.filter((c) => c.broken).length;
  const row = (c) => el("li", { className: c.broken ? "broken" : "" }, el("span", { textContent: checks()[c.what] || c.what }), el("b", { textContent: found(c.found) }),
    el("small", { textContent: t("Your rule: {limit}", { limit: limit(c.limit) }) }));
  return el("article", { className: "change", ariaLabel: r.symbol }, el("h3", { dir: "auto", textContent: r.symbol }), el("p", { className: "told", dir: "ltr", textContent: r.token }),
    said(broken ? t("It breaks {n} of your rules.", { n: broken }) : t("It breaks none of your rules. That does not make it safe."), true),
    el("ul", { className: "checks" }, ...all.map(row)),
    said(t("In the pool or not sold yet: {n}%", { n: number(r.pool, 1) })),
    el("details", {}, el("summary", { textContent: t("Largest holders") }), el("ul", { className: "checks" }, ...r.top.slice(0, 10).map((h) =>
      el("li", {}, el("code", { dir: "ltr", textContent: h.address }), el("b", { textContent: number(h.share, 1) + "%" }), el("small", { textContent: kinds()[h.kind] || h.kind }))))),
    ...r.unknown.map((u) => said(t("Not known: {text}", { text: u }))));
}

async function showTokens() {
  if (busy) return;
  enter("tokens", t("Tokens"));
  $("talk").replaceChildren(glass());
  const first = await get("token-status");
  if (place !== "tokens") return;

  const address = el("input", { dir: "ltr", required: true, placeholder: "0x…", autocomplete: "off", spellcheck: false, maxLength: 400 });
  const result = el("div", { className: "result" });
  const go = el("button", { textContent: t("Look into it") });
  const form = el("form", { className: "job" }, ...field("token-address", t("Address of the token"), address), said(t("The chain service sees which token you ask about.")), go);
  const looking = () => follow("tokens", async () => {
    const { look } = await get("token-status");
    if (place !== "tokens") return false;
    go.disabled = !!look && "going" in look;
    if (go.disabled) {
      if (!result.querySelector(".glass")) result.replaceChildren(glass(t("Reading every transfer of the token. This can take a few minutes.")));
    } else result.replaceChildren(...(!look ? [] : [look.done ? reportCard(look.done) : wrong(plain(look.error))]));
    return go.disabled;
  }).catch((err) => { go.disabled = false; result.replaceChildren(wrong(err.message)); });
  const check = async (value) => {
    address.value = value;
    try {
      await get("token-check", { address: value });
      await looking();
    } catch (err) {
      if (/private key/.test(err.cause || "")) address.value = ""; // never leave it on the screen
      result.replaceChildren(wrong(err.message));
    }
  };
  form.onsubmit = (e) => { e.preventDefault(); check(address.value); };

  const fresh = el("div");
  const show = el("button", { type: "button", className: "quiet", textContent: t("Show new tokens") });
  show.onclick = async () => {
    show.disabled = true;
    fresh.replaceChildren(glass());
    try {
      const { count, tokens } = await get("token-new");
      fresh.replaceChildren(said(t("Launched in the last hour: {n}", { n: count })), el("ul", { className: "checks" }, ...tokens.map((a) => {
        const b = el("button", { type: "button", className: "quiet", disabled: go.disabled, onclick: () => { form.scrollIntoView({ block: "center" }); check(a); } });
        label(b, t("Look into it"), a);
        return el("li", {}, el("code", { dir: "ltr", textContent: a }), b);
      })));
    } catch (err) { fresh.replaceChildren(wrong(err.message)); }
    show.disabled = false;
  };

  const names = checks();
  const limits = Object.entries({ largest: "largest holder", ten: "ten largest holders", creator: "held by its creator", group: "largest group of linked wallets", early: "still held by the first buyers", holders: "holders", launches: "other tokens of the creator, 13 days" })
    .map(([rule, what]) => [rule, el("input", { type: "number", dir: "ltr", min: 0, step: "any", required: true, value: first.rules[rule] }), names[what] + (["holders", "launches"].includes(rule) ? "" : " (%)")]);
  const kept = el("p", { className: "told", role: "status" });
  const rules = el("form", { className: "job" }, ...limits.flatMap(([rule, input, text]) => field("rule-" + rule, text, input)), el("button", { textContent: t("Save") }), kept);
  rules.onsubmit = async (e) => {
    e.preventDefault();
    try {
      await get("token-rules", { rules: Object.fromEntries(limits.map(([rule, input]) => [rule, Number(input.value)])) });
      [kept.className, kept.textContent] = ["told", t("Saved. They count from the next token you look into.")];
    } catch (err) { [kept.className, kept.textContent] = ["told wrong", err.message]; }
  };

  const coin = el("div");
  $("talk").replaceChildren(el("div", { className: "intro" }, el("h2", { textContent: t("Look into a token") }),
      el("p", { textContent: t("See who holds a token on Robinhood Chain and what breaks your own rules. This is no advice: a token that breaks no rule can still lose all its value.") })),
    form, result, el("div", { className: "acts" }, show), fresh, el("details", { className: "change more" }, el("summary", { textContent: t("Your rules") }), rules),
    el("h2", { textContent: t("Launch a coin") }), said(t("It goes through Pons, which sends it and pays the fee. You need an account there and its key, never the key of a wallet.")), coin);
  $("talk").scrollTop = 0;
  chats();
  if (first.look) looking();
  await drawCoin(coin, first);
}

async function drawCoin(into, { key: saved, keys, launch }) {
  const redraw = async () => drawCoin(into, await get("token-status"));
  if (launch && "going" in launch) {
    into.replaceChildren(glass(t("Pons is launching it. This can take minutes.")));
    return follow("tokens", async () => {
      const s = await get("token-status");
      if (place !== "tokens" || (s.launch && "going" in s.launch)) return true;
      await drawCoin(into, s);
      return false;
    });
  }
  const before = !launch ? [] : launch.done ? [el("article", { className: "change" }, el("h3", { textContent: t("{symbol} is launched", { symbol: launch.done.symbol }) }),
    el("p", { className: "told", dir: "ltr", textContent: launch.done.token }), el("div", { className: "acts" }, copyButton(t("Copy link"), launch.done.page)))] : [wrong(plain(launch.error))];
  const told = el("div", { role: "alert" });
  if (!saved) {
    const secret = el("input", { type: "password", dir: "ltr", required: true, autocomplete: "off", placeholder: "pons_…" });
    const form = el("form", { className: "job" }, ...field("pons-key", t("Key of your Pons account. Make one at {url}", { url: keys }), secret), el("button", { textContent: t("Save") }), told);
    form.onsubmit = async (e) => {
      e.preventDefault();
      const value = secret.value;
      secret.value = ""; // never leave it on the screen
      try {
        await get("token-key", { key: value });
        await redraw();
      } catch (err) { told.replaceChildren(wrong(err.message)); }
    };
    return into.replaceChildren(...before, form);
  }
  const { all } = await get("pictures");
  const text = (more = {}) => el("input", { dir: "auto", maxLength: 200, ...more });
  const name = text({ required: true, maxLength: 32 }), symbol = text({ required: true, maxLength: 10, dir: "ltr" });
  const picture = el("select", { required: true }, ...all.map((p) => el("option", { value: p.id, textContent: p.text.slice(0, 60) || p.id })));
  const part = el("input", { type: "number", dir: "ltr", min: 0, max: 10, step: "0.1", value: 0, required: true });
  const [website, twitter, telegram] = [text({ dir: "ltr" }), text({ dir: "ltr" }), text({ dir: "ltr" })];
  const go = el("button", { textContent: t("Check without launching") });
  const form = el("form", { className: "job" }, ...field("coin-name", t("Name"), name), ...field("coin-symbol", t("Ticker"), symbol),
    ...field("coin-picture", t("Picture, from the page Pictures"), picture), ...field("coin-part", t("Your part of each trade in percent, 0 to 10"), part),
    ...field("coin-website", t("Website"), website), ...field("coin-twitter", "Twitter", twitter), ...field("coin-telegram", "Telegram", telegram), go, told);
  const sure = el("div");
  form.onsubmit = async (e) => {
    e.preventDefault();
    told.replaceChildren(glass());
    go.disabled = true;
    try {
      const { plan: p, approval } = await get("token-ask", { name: name.value, symbol: symbol.value, picture: picture.value, creator_tax: Number(part.value), website: website.value, twitter: twitter.value, telegram: telegram.value });
      told.replaceChildren();
      const typed = text({ dir: "ltr", autocomplete: "off", maxLength: 10 });
      const image = el("img", { className: "coin", alt: "" });
      image.src = URL.createObjectURL(await (await call("picture", { id: picture.value })).blob());
      image.onload = () => URL.revokeObjectURL(image.src);
      sure.replaceChildren(el("article", { className: "change", ariaLabel: p.symbol }, image, el("h3", { textContent: `${p.name} (${p.symbol})` }),
        said(t("Your part of each trade: {n}%", { n: p.creator_tax })), ...[p.website, p.twitter, p.telegram].filter(Boolean).map((x) => said(x)),
        said(t("This makes a real coin on Robinhood Chain, for everybody and for ever. It cannot be taken back or changed. The law where you live may not allow it; that is for you to find out."), true),
        el("div", { className: "job" }, ...field("coin-typed", t("Type {symbol} to launch it", { symbol: p.symbol }), typed)),
        el("div", { className: "acts" }, action(t("Launch"), "token-launch", () => ({ approval, typed: typed.value }), redraw, { quiet: false }),
          el("button", { type: "button", className: "quiet", textContent: t("Back"), onclick: () => { sure.replaceChildren(); form.hidden = false; go.focus(); } }))));
      form.hidden = true;
      typed.focus();
    } catch (err) { told.replaceChildren(wrong(err.message)); }
    go.disabled = false;
  };
  into.replaceChildren(...before, form, sure, el("div", { className: "acts" }, action(t("Erase the key"), "token-key", {}, redraw, { sure: t("Erase for good?") })));
}

// The worker or model that answers. The list also shows models that are not
// downloaded yet; choosing one of those opens its card instead.
let using = "";
async function fillWho() {
  const [all, models] = await Promise.all([get("who"), get("models")]);
  const option = (w) => el("option", { value: w.id, textContent: w.id.startsWith("model:") ? `${w.id.slice(6)} (${t("Untrained model")})` : w.name });
  const group = (name, options) => (options.length ? [el("optgroup", { label: name }, ...options)] : []);
  const isModel = (w) => w.id.startsWith("model:");
  $("who").replaceChildren(
    ...all.filter((w) => !isModel(w)).map(option),
    ...group(t("Installed"), all.filter(isModel).map(option)),
    ...group(t("Download"), models.filter((m) => !m.installed && m.chats).map((m) => el("option", { value: "get:" + m.name, textContent: m.name }))));
  if (!all.some((w) => w.id === using)) using = all[0]?.id || "";
  $("who").value = using;
  return all.length;
}
$("who").onchange = () => {
  const chosen = $("who").value;
  if (!chosen.startsWith("get:")) return void (using = chosen);
  $("who").value = using;
  page(() => showModels(chosen.slice(4)));
};

function save(name, text) {
  const link = el("a", { href: URL.createObjectURL(new Blob([text], { type: "text/markdown" })), download: name });
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10000);
}

// ---- saved chats and notes

async function chats() {
  const nav = $("chats");
  const all = await get("chats", { words: $("search").value }).catch((err) => {
    nav.replaceChildren(el("div", { className: "none", role: "alert", textContent: err.message }));
  });
  if (!all) return;
  const focused = [...nav.querySelectorAll("button")].indexOf(document.activeElement);
  nav.replaceChildren();
  if (!all.length && $("search").value) say(t("Nothing found"));
  if (!all.length) nav.append(el("div", { className: "none", textContent: $("search").value ? t("Nothing found") : t("Your chats will be listed here") }));
  for (const c of all) {
    const drop = el("button", { className: "drop", disabled: busy });
    twice(drop, t("Erase"), t("Erase for good?"), c.title, async () => {
      if (busy) return;
      await get("forget", { chat: c.id });
      if (c.id === chat) start(false); else chats();
    });
    const open = el("button", { className: "open", dir: "auto", textContent: c.title, title: c.title, disabled: busy, ariaCurrent: c.id === chat ? "page" : null });
    open.onclick = async () => {
      if (busy) return;
      const r = await get("open", { chat: c.id });
      leavePaper();
      [chat, temporary, turns] = [c.id, false, r.exchanges];
      const who = "worker:" + r.worker;
      if (r.worker && [...$("who").options].some((o) => o.value === who)) $("who").value = using = who;
      show();
      working(false);
      drawer(false);
      $("title").focus();
      chats();
    };
    nav.append(el("div", { className: "row" + (c.id === chat ? " on" : "") }, open, drop));
  }
  // Two buttons in each row
  if (focused >= 0) (nav.querySelectorAll(".open")[Math.min(focused >> 1, all.length - 1)] || $("search")).focus();
}

// Change the notes if a path is given, then list them.
async function notes(path, body, done = "") {
  const told = $("note-told");
  try {
    if (path) await get(path, body);
    const all = await get("notes");
    $("note-list").replaceChildren(...all.map((n) => {
      const drop = el("button", { className: "quiet", type: "button", onclick: () => { $("note-text").focus(); notes("note-forget", { note: n.id }); } });
      label(drop, t("Erase"), n.text);
      return el("li", {}, el("span", { dir: "auto", textContent: n.text }), drop);
    }));
    told.className = "";
    told.textContent = all.length ? done : t("No notes yet.");
    return true;
  } catch (err) {
    told.className = "wrong";
    told.textContent = err.message;
  }
}

// Errors that no page shows itself, such as a lost connection
addEventListener("unhandledrejection", (e) => ($("trouble").textContent = e.reason?.message || String(e.reason)));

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
$("attach").onclick = () => $("file").click();
$("file").onchange = () => {
  addPaper($("file").files[0]);
  $("file").value = "";
};
$("leaf-close").onclick = () => $("leaf").close();
// A file can be dropped anywhere in the window.
const carries = (e) => [...(e.dataTransfer?.types || [])].includes("Files");
addEventListener("dragover", (e) => {
  if (!carries(e)) return;
  e.preventDefault();
  $("drop").hidden = false;
});
addEventListener("dragleave", (e) => !e.relatedTarget && ($("drop").hidden = true));
addEventListener("drop", (e) => {
  if (!carries(e)) return;
  e.preventDefault();
  $("drop").hidden = true;
  addPaper(e.dataTransfer.files[0]);
});
$("new").onclick = () => start(false);
$("temp").onclick = () => start(true);
$("workers").onclick = () => page(showWorkers);
$("models").onclick = () => page(() => showModels());
$("pictures").onclick = () => page(showPictures);
$("dictate").onclick = dictate;
$("projects").onclick = () => page(showProjects);
$("crypto").onclick = () => page(showWatch);
$("share").onclick = () => page(showShare);
$("market").onclick = () => page(showMarket);
$("tokens").onclick = () => page(showTokens);
// The newer pages take the key from this tab, so it is never in an address.
for (const name of ["room", "learning", "devices"]) {
  $(`to-${name}`).onclick = () => {
    sessionStorage.setItem("langrad-key", key);
    location.href = `/new/#/${name}`;
  };
}
get("pages").then((r) => document.querySelectorAll(".newer").forEach((b) => (b.hidden = !r.new))).catch(() => {});
$("export").onclick = () => save((turns[0].question.replace(/[^\p{L}\p{N}]+/gu, "-").slice(0, 40) || "chat") + ".md",
  turns.map((t) => `## You\n\n${t.question}\n\n## Langrad\n\n${t.answer}\n`).join("\n"));
$("search").oninput = () => chats();
$("skip").onclick = () => { drawer(false); $("title").focus(); };
$("menu").onclick = () => drawer(true);
const drawn = () => $("side").classList.contains("show");
addEventListener("click", (e) => drawn() && !e.composedPath().some((x) => x === $("side") || x === $("menu") || x === $("notes")) && drawer(false));
addEventListener("keydown", (e) => {
  if (e.key !== "Escape" || !drawn() || $("notes").open) return;
  drawer(false);
  $("menu").focus();
});
matchMedia("(max-width: 47.5em)").onchange = () => drawer(false);
$("notes-open").onclick = () => { $("note-told").textContent = t("Loading…"); $("notes").showModal(); notes(); };
$("notes-close").onclick = () => $("notes").close();
$("note-form").onsubmit = async (e) => {
  e.preventDefault();
  if (!$("note-text").value.trim()) return;
  if (await notes("note", { text: $("note-text").value }, t("The note is saved."))) $("note-text").value = "";
};

(async () => {
  try {
    await speak();
    grown = (await get("adult")).confirmed;
    const count = await fillWho();
    start(false);
    if (!count) await page(() => showModels());
  } catch (err) {
    $("talk").replaceChildren(sorry(err.message, () => location.reload()));
  }
})();

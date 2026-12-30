// The page langrad.com/earn. It shows the paid tasks, lets a person write the
// the examples of one and checks their form, all in this browser. Only the
// button "Send to Langrad" sends them, and then the page shows the ticket.
import { BYTES, PERMISSION, RULES, check, known, noted, parse, tidy, usdc } from "./check.js";
import { $, ask, day, link, listed, make, remember, table, watch, when } from "./mine.js";

/// The tasks as the server gave them, the one in work, and the public key of
/// the check that somebody is a person.
let tasks = [], task = null, site = "", days = 3;
/// The examples that are public already, to find copies of them.
let publicly;
let busy = false;
/// A file that was read while the rows already held something.
let waiting = null;

$("#permission").textContent = PERMISSION.text;
watch();

// ---- The tasks

const STAND = {
  closed: "Not open yet. Please do not start.",
  paused: "Not open yet. Please do not start.",
  unknown: "We cannot read the live state of this task right now. Please do not start until this page shows it.",
  full: "All places are taken. A place becomes free when a work is not approved.",
  ended: "This task has ended.",
};
const draft = (id) => { try { const d = JSON.parse(localStorage[`earn.work.${id}`] ?? "null"); return d && Array.isArray(d.pairs) ? d : null; } catch { return null; } };
/// Whether this browser sent the task already.
const did = (id) => { try { return localStorage[`earn.sent.${id}`] !== undefined; } catch { return false; } };
const reward = (t) => (t.reward ? `${usdc(t.reward)} USDC` : "–");

const card = (t) => {
  const box = make("div", "", { className: "card task" }), facts = make("dl"), fact = (name, value) => { const d = make("div"); d.append(make("dt", name), make("dd", value)); return d; };
  const done = did(t.id), open = t.state === "open" && !done, has = !done && draft(t.id)?.pairs.some((p) => p[0] || p[1]);
  facts.append(fact("Reward", reward(t)), fact("Free places", t.free === null ? "–" : `${t.free} of ${t.places}`), fact("Send until", t.until && t.state !== "closed" ? day(t.until) : "–"));
  box.append(make("h3", t.name), make("p", t.about, { className: "about" }), facts,
    make("p", done ? "You sent this task from this browser. One person can do each task once." : open ? `Open. ${t.free} of ${t.places} places are free.` : STAND[t.state] ?? STAND.unknown, { className: open || done ? "stand" : "stand bad" }));
  if (open || has) box.append(make("button", has ? "Go on with my examples" : "Start this task", { type: "button", className: "go", onclick: () => start(t.id) }));
  if (t.pool) box.append(make("a", "See the locked money on vAPI", { href: t.pool, rel: "noopener noreferrer", target: "_blank" }));
  return box;
};

/// Reads the tasks from the server and shows them. Returns whether it worked.
const load = async () => {
  let got;
  try { got = await ask(""); } catch {}
  if (!got?.ok || !Array.isArray(got.said.tasks)) {
    const again = make("button", "Try again", { type: "button", className: "quiet", onclick: () => { $("#tasks").replaceChildren(make("p", "Reading the tasks …", { className: "note" })); load(); } });
    const line = make("p", navigator.onLine ? "The tasks could not be read right now. Nothing here is certain until they can. " : "You are offline, so the tasks cannot be read. ", { className: "wrong" });
    line.append(again);
    $("#tasks").replaceChildren(line);
    tasks = [];
    return false;
  }
  ({ tasks, site } = got.said);
  days = got.said.days ?? days;
  $("#days").textContent = days;
  $("#tasks").replaceChildren(...(tasks.length ? tasks.map(card) : [make("p", "There is no task right now. Come back later.", { className: "note" })]));
  if (task) task = tasks.find((t) => t.id === task.id) ?? task;
  places();
  return true;
};

// ---- The workshop

const save = () => {
  if (!task) return;
  try { localStorage[`earn.work.${task.id}`] = JSON.stringify({ pairs: rows.written().map((p) => [p.question, p.answer]), note: $("#note").value }); }
  catch { tell("This browser does not save what you write. Keep a copy of your examples.", true); }
};
const rows = table($("#rows"), save);
const fill = (pairs, note) => { rows.fill(pairs); if (note !== undefined) $("#note").value = note; };
/// The examples of this person's other tasks, written or sent in this
/// browser: each task needs its own.
const elsewhere = () => {
  const all = [];
  for (const t of tasks) if (t.id !== task?.id) {
    all.push(...(draft(t.id)?.pairs ?? []).map(([question, answer]) => ({ question, answer })));
    try { all.push(...JSON.parse(localStorage[`earn.sent.${t.id}`] ?? "[]")); } catch {}
  }
  return known(all);
};

const tell = (text, bad = false) => { $("#result").textContent = text; $("#result").classList.toggle("bad", bad); };
const say = (text, bad = false) => { $("#checked").textContent = text; $("#checked").classList.toggle("bad", bad); };
const complain = (field, why) => {
  for (const p of document.querySelectorAll(".wrong[data-for]")) { p.hidden = p.dataset.for !== field; p.textContent = p.hidden ? "" : why; }
  if (field) { $(`#${field}`).focus(); document.querySelector(`.wrong[data-for="${field}"]`).scrollIntoView({ block: "center", behavior: "smooth" }); }
};
/// What stands above the button about the places, from what was read last.
const places = () => {
  if (!task) return;
  $("#places").textContent = task.state === "open" ? `${task.free} of ${task.places} places are free now. This is looked at again when you press the button.` : STAND[task.state] ?? STAND.unknown;
};

/// Some questions of a task, picked by chance, and none of `not`.
const drawn = (bank, not = []) => {
  const left = bank.filter((q) => !not.includes(q)), out = [];
  while (out.length < RULES.pairs && left.length) out.push(left.splice(crypto.getRandomValues(new Uint32Array(1))[0] % left.length, 1)[0]);
  return out;
};

/// Opens the workshop for one task, with what this browser kept for it.
const start = async (id) => {
  task = tasks.find((t) => t.id === id);
  if (!task) return;
  const had = draft(id), bank = task.questions ?? [], given = bank.length >= RULES.pairs;
  // Where the task gives the questions, this person gets some of them by
  // chance and keeps them; what was written to other questions is not used.
  const kept = had?.pairs?.length === RULES.pairs && had.pairs.every((p) => bank.includes(p[0])) && new Set(had.pairs.map((p) => p[0])).size === RULES.pairs;
  fill(given && !kept ? drawn(bank).map((q) => [q, ""]) : had?.pairs ?? [], had?.note ?? "");
  rows.lock(given);
  for (const part of [document.querySelector('label[for="file"]'), $("#file"), $("#file-note")]) part.hidden = given;
  $("#file-ask").hidden = true;
  $("#swap-line").hidden = !given || bank.length < RULES.pairs * 2;
  $("#work-ideas").hidden = given;
  if (given && !kept) save();
  $("#agreed").checked = false;
  $("#work-name").textContent = task.name;
  $("#work-about").textContent = task.about;
  $("#work-ideas").replaceChildren(...(task.ideas ?? []).map((x) => make("li", x)));
  say(""); tell(""); complain(); places();
  $("#sent").hidden = true;
  $("#workshop").hidden = false;
  $("#workshop").scrollIntoView({ behavior: "smooth" });
  $("#h-work").focus({ preventScroll: true });
  // Our own public example file: a static file, read to find copies of it.
  if (!publicly) {
    try { publicly = known([...(parse(await (await fetch("../examples.csv")).text()) ?? []), { question: "What is my dog called?", answer: "Your dog is called Bruno, and he is seven years old." }]); }
    catch { publicly = undefined; }
  }
};

$("#note").addEventListener("input", save);

/// Checks the form of the rows and says below each what is wrong with it.
/// Returns the checked pairs, or nothing.
const checked = async () => {
  let found;
  try { found = await check(rows.written(), publicly ?? new Set(), elsewhere()); }
  catch (e) { say(e?.message ?? "The examples could not be checked. Try again.", true); return; }
  rows.mark(found.rows);
  if (found.why || found.rows.length) {
    say(found.why || `${found.rows.length} of your ${RULES.pairs} rows ${found.rows.length === 1 ? "needs" : "need"} a change. Each one says what.`, true);
    if (found.rows.length) rows.first(found.rows);
    return;
  }
  say(`All ${RULES.pairs} examples have the right form. A person checks whether the answers are right.`);
  return found.pairs;
};
$("#check").addEventListener("click", checked);

/// Reads the chosen file in this browser.
$("#file").addEventListener("change", async () => {
  const chosen = $("#file").files[0], note = (text) => { $("#file-note").textContent = text; };
  $("#file-ask").hidden = true;
  waiting = null;
  if (!chosen) return;
  if (chosen.size > BYTES * 2) return note(`This file is too large for ${RULES.pairs} examples.`);
  const raw = parse(await chosen.text()), all = raw && tidy(raw).filter((p) => p.question || p.answer);
  if (!all?.length) return note("This file could not be read. It needs questions with answers, as .jsonl, .json or .csv with the columns question and answer.");
  const taken = all.slice(0, RULES.pairs).map((p) => [p.question.slice(0, RULES.question[1]), p.answer.slice(0, RULES.answer[1])]);
  const words = `${all.length > RULES.pairs ? `The file has ${all.length} examples; the first ${RULES.pairs} are taken.` : `${all.length} example${all.length === 1 ? "" : "s"} read from ${chosen.name}.`}`;
  const put = () => { fill(taken); save(); note(words); $("#file-ask").hidden = true; $("#file").value = ""; say(""); };
  if (!rows.written().some((p) => p.question.trim() || p.answer.trim())) return put();
  waiting = put;
  $("#file-ask span").textContent = `${words} Your rows already hold text.`;
  $("#file-ask").hidden = false;
});
$("#file-yes").addEventListener("click", () => waiting?.());

// ---- Sending

/// Loads the check that somebody is a person, shows it, and gives its token.
/// It is only loaded here, after the button was pressed.
const human = () => new Promise((ok, no) => {
  const end = setTimeout(() => no(new Error("human")), 120_000);
  const show = () => {
    try {
      $("#human").replaceChildren();
      window.turnstile.render("#human", { sitekey: site, theme: "dark", callback: (token) => { clearTimeout(end); ok(token); }, "error-callback": () => { clearTimeout(end); no(new Error("human")); return true; } });
    } catch (e) { clearTimeout(end); no(e); }
  };
  if (window.turnstile) return show();
  document.head.append(make("script", "", { src: "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit", async: true, onload: show, onerror: () => { clearTimeout(end); no(new Error("human")); } }));
});

const sent = (code, pairs) => {
  const at = link(code), now = Date.now();
  remember({ code, task: task.name, at: now });
  try { delete localStorage[`earn.work.${task.id}`]; localStorage[`earn.sent.${task.id}`] = JSON.stringify(pairs); } catch {}
  $("#ticket").textContent = at;
  $("#ticket").href = at;
  $("#sent-note").textContent = `We answer on your ticket within ${days} days. Open it to see the answer; nothing is sent to you.`;
  $("#copy").onclick = async () => {
    try { await navigator.clipboard.writeText(at); $("#copied").textContent = "Copied."; }
    catch { getSelection().selectAllChildren($("#ticket")); $("#copied").textContent = "Marked. Copy it now."; }
  };
  $("#download").onclick = () => {
    const text = `Your ticket for Langrad Earn\n\nTask: ${task.name}\nSent: ${when(now)}\n\n${at}\n\nKeep this link private. It is the only way to see the answer and to collect the money.\nNobody needs it but you: do not enter it on vAPI or anywhere else.\n`;
    const a = make("a", "", { href: URL.createObjectURL(new Blob([text], { type: "text/plain" })), download: "langrad-earn-ticket.txt" });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
  };
  fill([], "");
  $("#agreed").checked = false;
  $("#workshop").hidden = true;
  $("#sent").hidden = false;
  $("#h-sent").tabIndex = -1;
  $("#h-sent").focus();
  $("#sent").scrollIntoView({ behavior: "smooth" });
  listed($("#mine"), $("#tickets"));
  load();
};

$("#send").addEventListener("click", async () => {
  if (busy || !task) return;
  complain(); tell("");
  const pairs = await checked();
  if (!pairs) return tell("Change the marked rows first. Nothing was sent.", true);
  const said = noted($("#note").value);
  if (said.why) return complain("note", said.why);
  if (!$("#agreed").checked) return complain("agreed", "Tick the box to send your examples. Without it nothing is sent.");
  busy = $("#send").disabled = true;
  try {
    tell("Looking whether a place is free …");
    const id = task.id;
    if (!(await load()) || !(task = tasks.find((t) => t.id === id) ?? task) || task.state !== "open")
      return tell(task.state === "open" || !tasks.length ? "We cannot read the live state of this task right now, so nothing was sent. Your examples stay in this browser. Try again in a few minutes." : `${STAND[task.state] ?? STAND.unknown} Nothing was sent, and your examples stay in this browser.`, true);
    if (!site) return tell("Sending is not open yet. Nothing was sent, and your examples stay in this browser.", true);
    tell(`${task.free} of ${task.places} places are free. Checking that you are a person …`);
    let token;
    try { token = await human(); } catch { return tell("The check that you are a person could not be finished. Nothing was sent, and your examples stay in this browser. Try again.", true); }
    tell("Sending your examples …");
    const got = await ask("/send", { task: task.id, pairs, note: said.note, agreed: true, permission: PERMISSION.version, human: token });
    $("#human").replaceChildren();
    if (got.ok && got.said.ticket) return sent(got.said.ticket, pairs);
    if (Array.isArray(got.said.rows)) {
      rows.mark(got.said.rows);
      return tell(`${got.said.why ?? "Some rows need a change."} Nothing was sent.`, true);
    }
    if (got.said.wrong === "note" || got.said.wrong === "agreed") return complain(got.said.wrong, got.said.why);
    tell(got.said.why ?? `The server did not answer properly (${got.status}). Your examples stay in this browser. Try again in a minute.`, true);
    if (got.said.state) load();
  } catch {
    tell("The server could not be reached. Nothing was sent, and your examples stay in this browser. Try again in a minute.", true);
  } finally {
    busy = $("#send").disabled = false;
  }
});

listed($("#mine"), $("#tickets"));
load();

// Other questions for somebody who cannot answer the ones that were drawn.
$("#swap").addEventListener("click", () => {
  const bank = task?.questions ?? [];
  if (bank.length < RULES.pairs * 2) return;
  fill(drawn(bank, rows.written().map((p) => p.question)).map((q) => [q, ""]));
  save(); say(""); tell("");
});

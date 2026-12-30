// The server of langrad.com/earn. People send the examples of a paid task, get
// a private ticket, and see on it what we answered. Our own people read the
// works on the review page. No money, wallet or key passes here: vAPI holds
// and pays the money, and this server only reads what vAPI says about a pool.
//
// Everything a visitor sends is text to be kept and shown as text. It is never
// run, never put into a page as HTML, and never given to a model or a tool as
// an order.
import { BYTES, PAYMENT, PERMISSION, TICKET, check, mark, near, noted, plain } from "../../../site/earn/check.js";
import { KEEP } from "./kept.js";
import { page } from "./vapi.js";

const DAY = 86_400_000;
const json = (status, body) => Response.json(body, { status, headers: { "cache-control": "no-store", "x-content-type-options": "nosniff" } });
const own = (request) => request.headers.get("origin") === new URL(request.url).origin;

const read = async (request) => {
  if (Number(request.headers.get("content-length") ?? 0) > BYTES) return { status: 413 };
  const raw = await request.text();
  if (raw.length > BYTES) return { status: 413 };
  try { const body = JSON.parse(raw); return { body: typeof body === "object" && body !== null ? body : {} }; } catch { return { body: {} }; }
};

const hex = (bytes) => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
/// What is kept of a ticket code: only this, so that nobody who reads the
/// storage can open a ticket.
export const digest = async (code) => hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(code)));
/// A new ticket code: 32 random bytes in 43 characters.
const fresh = () => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32)))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");

/// Which visitor it is in this hour, without keeping the address itself.
const visitor = async (request, now, salt) => {
  const address = request.headers.get("cf-connecting-ip") ?? "";
  // One household has a whole /64 of the long addresses.
  const home = address.includes(":") ? address.split(":").slice(0, 4).join(":") : address;
  return (await digest(`${Math.floor(now / 3_600_000)} ${home} ${salt}`)).slice(0, 24);
};

/// Where a task stands for somebody who wants to do it:
/// "closed" (we did not open it), "unknown" (vAPI cannot be read), "paused"
/// (the pool is not funded or not open), "ended", "full" or "open".
export const stand = (task, live, count, now, margin) => {
  if (!task.open || !task.pool) return "closed";
  if (!live) return "unknown";
  if (now >= live.closes - margin * DAY) return "ended";
  if (!live.open) return "paused";
  return free(task, live, count) > 0 ? "open" : "full";
};
/// The places that are free: never more than the pool can still pay.
const free = (task, live, count) =>
  Math.max(0, Math.min(task.places - count.waiting - count.correct - count.approved - count.paid, live ? live.left - count.waiting - count.correct - count.approved : Infinity));

const WHY = {
  closed: "This task is not open yet. Please do not start.",
  paused: "This task is not open right now. Please do not send; your examples stay in this browser.",
  unknown: "We cannot read the live state of this task right now, so nothing was sent. Your examples stay in this browser. Try again in a few minutes.",
  ended: "This task has ended. Nothing was sent.",
  full: "All places of this task are taken. Nothing was sent, and your examples stay in this browser. A place becomes free when a work is not approved.",
};

/// Whether the questions are those of the task, where a task has its own.
const ours = (task, pairs) => !task?.questions?.length || pairs.every((p) => task.questions.includes(p.question));
const NOT_OURS = "These are not the questions of this task. Load the page again; your answers stay in this browser.";

/// One task as the page shows it. Numbers of vAPI are only given when they
/// were read just now.
const shown = async (task, d) => {
  const live = task.open && task.pool ? await d.live(task.pool, d.now) : undefined, count = await d.kept.count(task.id);
  const state = stand(task, live, count, d.now, d.margin);
  return {
    id: task.id, name: task.name, about: task.about, ideas: task.ideas, questions: task.questions ?? [], state,
    places: task.places,
    free: state === "open" || state === "full" ? free(task, live, count) : null,
    reward: live ? live.net : null,
    until: live ? live.closes - d.margin * DAY : null,
    collect: live ? live.closes : null,
    pool: task.pool ? page(task.pool) : null,
  };
};

const tasks = async (d) => json(200, { tasks: await Promise.all(d.tasks.map((t) => shown(t, d))), site: d.site, days: d.days, now: d.now });

/// Takes a work. Every check of the page is made again here.
const send = async (request, d) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { status, body } = await read(request);
  if (status) return json(status, { why: "This is too large. The examples and the note together must stay under 100 KB." });
  const task = d.tasks.find((t) => t.id === body.task);
  if (!task) return json(400, { why: "There is no such task." });
  if (body.agreed !== true || body.permission !== PERMISSION.version) return json(400, { wrong: "agreed", why: "Tick the box to send your examples. Without it nothing is sent." });
  const said = noted(body.note);
  if (said.why) return json(400, { wrong: "note", why: said.why });
  const found = await check(body.pairs, d.known);
  if (found.why || found.rows.length) return json(400, { wrong: "pairs", why: found.why || `${found.rows.length} of your rows need a change.`, rows: found.rows });
  if (!ours(task, found.pairs)) return json(400, { wrong: "pairs", why: NOT_OURS });
  const now = d.now, live = task.open && task.pool ? await d.live(task.pool, now) : undefined;
  const state = stand(task, live, await d.kept.count(task.id), now, d.margin);
  if (state !== "open") return json(409, { state, why: WHY[state] });
  if (!(await d.human(body.human, request))) return json(403, { wrong: "human", why: "The check that you are a person did not pass. Nothing was sent. Try again." });
  const code = fresh();
  const who = await visitor(request, now, await d.kept.salt(fresh()));
  const kept = await d.kept.send({ task: task.id, digest: await digest(code), pairs: found.pairs, note: said.note, permission: PERMISSION.version, who, now }, task.places, live.left, d.hourly);
  if (kept.often) return json(429, { why: "You sent several works in the last hour. Nothing was sent now. Try again in an hour." });
  if (kept.full) return json(409, { state: "full", why: WHY.full });
  return json(200, { ticket: code, answer: now + d.days * DAY });
};

/// What a ticket shows. The code comes in the body, never in an address.
const ticket = async (request, d) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { status, body } = await read(request);
  if (status || typeof body.code !== "string" || !TICKET.test(body.code)) return json(404, { why: "There is no such ticket. Check that the link is complete." });
  const work = await d.kept.ticket(await digest(body.code));
  if (!work) return json(404, { why: "There is no such ticket. Check that the link is complete." });
  const task = d.tasks.find((t) => t.id === work.task), out = { state: work.state, task: task?.name ?? work.task, sent: work.sent, fixed: Boolean(task?.questions?.length) };
  if (work.state === "waiting") Object.assign(out, { answer: (work.again ?? work.sent) + d.days * DAY, pairs: work.pairs, again: work.again != null });
  if (work.state === "correct") Object.assign(out, { asked: work.asked, due: work.due, pairs: work.pairs });
  if (work.state === "approved" || work.state === "paid") {
    const live = task?.pool ? await d.live(task.pool, d.now) : undefined;
    Object.assign(out, { number: work.number, pool: task?.pool ? page(task.pool) : null, reward: live ? live.net : null });
    if (work.state === "approved") Object.assign(out, { code: work.code, collect: live ? live.closes : null });
    else out.payment = PAYMENT.test(work.payment ?? "") ? work.payment : null;
  }
  if (work.state === "rejected") out.reason = work.reason;
  // Thirty days after its end the ticket is erased.
  const end = work.state === "rejected" || work.state === "expired" ? work.answered : work.state === "approved" || work.state === "paid" ? work.ended : null;
  if (end != null) out.erased = end + KEEP;
  return json(200, out);
};

/// Takes the one correction of a work. The ticket code is the right to do
/// it; every check of the form is made again.
const correct = async (request, d) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { status, body } = await read(request);
  if (status) return json(status, { why: "This is too large. The examples together must stay under 100 KB." });
  if (typeof body.code !== "string" || !TICKET.test(body.code)) return json(404, { why: "There is no such ticket. Check that the link is complete." });
  const found = await check(body.pairs, d.known);
  if (found.why || found.rows.length) return json(400, { wrong: "pairs", why: found.why || `${found.rows.length} of your rows need a change.`, rows: found.rows });
  // Where the task gives the questions, a correction changes only the answers.
  const was = await d.kept.ticket(await digest(body.code)), task = d.tasks.find((t) => t.id === was?.task);
  if (task?.questions?.length && was.pairs?.length && found.pairs.some((p, n) => p.question !== was.pairs[n]?.question)) return json(400, { wrong: "pairs", why: "The questions of this task stay as they are. Change only the answers." });
  const kept = await d.kept.corrected(await digest(body.code), found.pairs, d.now);
  if (kept.gone) return json(404, { why: "There is no such ticket. Check that the link is complete." });
  if (kept.why) return json(409, { why: kept.why });
  return json(200, { answer: d.now + d.days * DAY });
};

// ---- The review page, only for our own people

const PAGE = {
  "content-security-policy": "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  "cache-control": "no-store", "x-content-type-options": "nosniff", "x-frame-options": "DENY", "referrer-policy": "no-referrer", "x-robots-tag": "noindex",
};
const file = (text, type) => new Response(text, { headers: { ...PAGE, "content-type": type } });

/// Whether a question is one of those we set aside to measure what teaching
/// did (fixtures/earn/held-out.jsonl). Such a question is never taught, or
/// the measurement would only show that the model learned its own exam.
export const aside = (question, held = []) => held.some((h) => plain(h) === plain(question) || near(h, question));

/// Things in a work that a reader should look at. They decide nothing.
const warnings = async (work, d) => {
  const out = [], found = await check(work.pairs, d.known);
  for (const r of found.rows) out.push(`Row ${r.n}: ${r.why}`);
  const exam = work.pairs.map((p, i) => (aside(p.question, d.held) ? i + 1 : 0)).filter(Boolean);
  if (exam.length) out.push(`${exam.length === 1 ? "Row" : "Rows"} ${exam.join(", ")} ${exam.length === 1 ? "asks a question" : "ask questions"} of our test set. This is no fault of the person. ${exam.length === 1 ? "It is" : "They are"} left out of the file for teaching.`);
  // One line for each other work, with the rows that are in both.
  for (const o of await d.kept.others(work.id)) {
    const same = [], close = [];
    for (const [i, p] of work.pairs.entries()) {
      if (o.pairs.some((x) => mark(x) === mark(p))) same.push(i + 1);
      else if (o.pairs.some((x) => near(x.question, p.question) || near(x.answer, p.answer))) close.push(i + 1);
    }
    const rows = (all) => `${all.length === 1 ? "Row" : "Rows"} ${all.join(", ")} ${all.length === 1 ? "is" : "are"}`;
    if (same.length) out.push(`${rows(same)} the same as in work ${o.id}.`);
    if (close.length) out.push(`${rows(close)} nearly the same as in work ${o.id}.`);
  }
  return out;
};

const review = async (request, url, d) => {
  const who = await d.reviewer(request, d.now);
  if (!who) return new Response("This page is only for the people who read the works.", { status: 403, headers: { ...PAGE, "content-type": "text/plain; charset=utf-8" } });
  const path = url.pathname;
  if (path === "/earn-review") return Response.redirect(`${url.origin}/earn-review/`, 302);
  if (request.method === "GET") {
    if (path === "/earn-review/") return file(d.pages.html, "text/html; charset=utf-8");
    if (path === "/earn-review/page.js") return file(d.pages.js, "text/javascript; charset=utf-8");
    if (path === "/earn-review/page.css") return file(d.pages.css, "text/css; charset=utf-8");
    if (path === "/earn-review/api/list") {
      const out = [];
      for (const t of d.tasks) {
        const live = t.open && t.pool ? await d.live(t.pool, d.now) : undefined, count = await d.kept.count(t.id);
        out.push({ id: t.id, name: t.name, places: t.places, open: t.open, pool: t.pool ? page(t.pool) : null, state: stand(t, live, count, d.now, d.margin), count, codes: await d.kept.unused(t.id), spare: await d.kept.spare(t.id), left: live ? live.left : null, reward: live ? live.net : null });
      }
      return json(200, { who, tasks: out, works: await d.kept.list(), days: d.days, now: d.now });
    }
    if (path === "/earn-review/api/work") {
      const work = await d.kept.work(Number(url.searchParams.get("id")));
      if (!work) return json(404, { why: "There is no such work." });
      // The invite code is shown to the person on the ticket, not needed here.
      delete work.code;
      return json(200, { work, warnings: work.pairs.length ? await warnings(work, d) : [] });
    }
    if (path === "/earn-review/api/approved.jsonl") {
      const lines = (await d.kept.approved()).filter((x) => !aside(x.question, d.held)).map((x) => JSON.stringify(x)).join("\n");
      return new Response(lines ? `${lines}\n` : "", { headers: { ...PAGE, "content-type": "application/jsonl; charset=utf-8", "content-disposition": 'attachment; filename="langrad-earn-approved.jsonl"' } });
    }
    return json(404, { why: "Not found" });
  }
  if (request.method !== "POST") return json(405, { why: "Only GET and POST" });
  if (!own(request)) return json(403, { why: "Only from the review page" });
  const { status, body } = await read(request);
  if (status) return json(status, { why: "This is too large." });
  const id = Number(body.id), words = (v, most) => (typeof v === "string" ? v.trim().slice(0, most) : "");
  const done = (said) => json(said.why ? 409 : 200, said);
  if (path === "/earn-review/api/approve") {
    const work = await d.kept.work(id), task = d.tasks.find((t) => t.id === work?.task);
    if (!task?.pool) return json(409, { why: "This work has no task with a pool." });
    // Asked now, not from what is kept: nobody may be approved whom the pool cannot pay.
    const live = await d.live(task.pool, d.now, true);
    if (!live) return json(409, { why: "vAPI cannot be read right now, so it is not sure that the pool can pay. Nothing was approved. Try again in a minute." });
    if (!live.open) return json(409, { why: "The pool is not open and funded on vAPI. Nothing was approved." });
    if (d.now >= live.closes) return json(409, { why: "The pool takes no claims any more, so this person could not collect. Nothing was approved." });
    const numbers = [...crypto.getRandomValues(new Uint16Array(20))].map((n) => `LG-${1000 + (n % 9000)}`);
    return done(await d.kept.approve(id, live.left, d.now, numbers, live.deadline));
  }
  if (path === "/earn-review/api/correct") {
    const asked = words(body.asked, 600);
    if (asked.length < 10) return json(400, { why: "Write what to correct, in at least 10 characters. The person reads it and has two days." });
    return done(await d.kept.correct(id, asked, d.now));
  }
  if (path === "/earn-review/api/reject") {
    const reason = words(body.reason, 600);
    if (reason.length < 10) return json(400, { why: "Write the reason, politely, in at least 10 characters. The person reads it." });
    return done(await d.kept.reject(id, reason, d.now));
  }
  if (path === "/earn-review/api/paid") {
    const hash = /(?<![0-9a-z])0x[0-9a-f]{64}(?![0-9a-z])/i.exec(words(body.payment, 300))?.[0].toLowerCase();
    if (!hash) return json(400, { why: "Paste the link of the payment on basescan.org, or its transaction hash: 0x and 64 characters." });
    return done(await d.kept.paid(id, `https://basescan.org/tx/${hash}`, d.now));
  }
  if (path === "/earn-review/api/codes") {
    if (!d.tasks.some((t) => t.id === body.task)) return json(400, { why: "There is no such task." });
    const list = [...new Set(words(body.codes, 20_000).split(/[\s,;]+/).filter(Boolean))];
    if (!list.length || list.length > 500 || list.some((c) => c.length < 4 || c.length > 200 || /[<>"'`\\]/.test(c))) return json(400, { why: "Paste the invite codes, one in a line, as vAPI shows them." });
    return json(200, await d.kept.codes(body.task, list));
  }
  if (path === "/earn-review/api/code-remove") {
    if (!d.tasks.some((t) => t.id === body.task) || typeof body.code !== "string") return json(400, { why: "There is no such code." });
    const out = await d.kept.drop(body.task, body.code);
    return out.removed ? json(200, out) : json(409, { why: "This code is not among the unused ones. A code that was given to an approved work stays." });
  }
  return json(404, { why: "Not found" });
};

/// Answers one request. `d` holds what the server is made of: the `tasks`,
/// what is `kept`, `live` (what vAPI says), `human` (the bot check),
/// `reviewer` (who may read), the `pages` of the review page, and `now`.
export const earn = async (request, d) => {
  const url = new URL(request.url), path = url.pathname;
  try {
    await d.kept.sweep(d.now);
    if (path === "/earn-review" || path.startsWith("/earn-review/")) return await review(request, url, d);
    if (path === "/api/earn" || path === "/api/earn/") return request.method === "GET" ? await tasks(d) : json(405, { why: "Only GET" });
    if (path === "/api/earn/send") return await send(request, d);
    if (path === "/api/earn/ticket") return await ticket(request, d);
    if (path === "/api/earn/correct") return await correct(request, d);
    return json(404, { why: "Not found" });
  } catch (e) {
    // What went wrong is in the logs of the server, not in the answer.
    console.error("earn", path, String(e?.stack ?? e).slice(0, 2000));
    return json(500, { why: "The server had a fault. Nothing was changed. Try again in a minute." });
  }
};

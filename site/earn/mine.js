// What the pages of langrad.com/earn share: the tickets this browser
// remembers, and small helpers.
import { RULES, TICKET } from "./check.js";

export const $ = (s) => document.querySelector(s);
export const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text ?? "" }, more);
export const day = (ms) => new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });
/// A moment with its time, on the clock of this device.
export const when = (ms) => `${new Date(ms).toLocaleString("en-GB", { day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit" })} (your time)`;

/// The address of a ticket. Its code stands after the #, which a browser
/// never sends to a server, so it reaches no log.
export const link = (code) => `${new URL("ticket/", import.meta.url).href}#${code}`;

export const tickets = () => { try { return JSON.parse(localStorage["earn.tickets"] ?? "[]").filter((t) => TICKET.test(t?.code ?? "")); } catch { return []; } };
export const remember = (t) => { try { localStorage["earn.tickets"] = JSON.stringify([t, ...tickets().filter((x) => x.code !== t.code)].slice(0, 50)); } catch {} };

/// Shows the remembered tickets as links, and hides the box without any.
export const listed = (box, list) => {
  const all = tickets();
  box.hidden = !all.length;
  list.replaceChildren(...all.map((t) => {
    const li = make("li");
    li.append(make("a", t.task || "A ticket", { href: link(t.code) }), make("small", t.at ? `sent on ${day(t.at)}` : ""));
    return li;
  }));
};

/// Asks our server. Returns `{ ok, status, said }`; `said` is empty when the
/// answer was not ours, for example a page of the network in between.
export const ask = async (path, body) => {
  const r = await fetch(`/api/earn${path}`, body ? { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) } : { cache: "no-store" });
  let said = {};
  try { said = await r.json(); } catch {}
  return { ok: r.ok, status: r.status, said: typeof said === "object" && said !== null ? said : {} };
};

/// Says whether this device is offline, in the line made for it.
export const watch = () => {
  const show = () => { $("#offline").hidden = navigator.onLine; };
  addEventListener("online", show);
  addEventListener("offline", show);
  show();
};

/// The rows of a task in `box`, each a question and an answer with
/// their counts. `changed` is called when somebody writes. Returns
/// `{ written, fill, mark }`: the pairs as they stand, a way to put pairs in
/// (as [question, answer]), and a way to show what `check` found.
export const table = (box, changed = () => {}) => {
  const rows = [];
  let fixed = false;
  for (let n = 0; n < RULES.pairs; n++) {
    const pair = make("div", "", { className: "pair" }), wrong = make("p", "", { className: "wrong", hidden: true, id: `wrong-${n + 1}` });
    const field = (name, [, most], lines) => {
      const at = make("textarea", "", { rows: lines, maxLength: most, placeholder: name, spellcheck: true }), count = make("small", `0 of ${most}`), cell = make("div");
      at.setAttribute("aria-label", `${name} ${n + 1}`);
      cell.append(at, count);
      return [cell, at, count];
    };
    const [qCell, question, qCount] = field("Question", RULES.question, 2), [aCell, answer, aCount] = field("Answer", RULES.answer, 3);
    pair.append(make("i", String(n + 1), { ariaHidden: "true" }), qCell, aCell, wrong);
    rows.push({ pair, question, answer, qCount, aCount, wrong });
    box.append(pair);
  }
  const counted = () => {
    for (const r of rows) for (const [at, count, [least, most]] of [[r.question, r.qCount, RULES.question], [r.answer, r.aCount, RULES.answer]]) {
      const n = at.value.trim().length;
      count.textContent = `${n} of ${most}`;
      count.classList.toggle("over", n > 0 && n < least);
    }
  };
  /// Shows below each row what is wrong with it; `found` are `{ n, why }`.
  /// Without `found` every row is as if never checked.
  const mark = (found) => rows.forEach((r, n) => {
    const bad = found?.find((x) => x.n === n + 1);
    r.wrong.hidden = !bad;
    r.wrong.textContent = bad ? bad.why : "";
    r.pair.className = !found ? "pair" : bad ? "pair bad" : "pair good";
    for (const at of [r.question, r.answer]) {
      if (bad) { at.setAttribute("aria-invalid", "true"); at.setAttribute("aria-describedby", r.wrong.id); }
      else { at.removeAttribute("aria-invalid"); at.removeAttribute("aria-describedby"); }
    }
  });
  box.addEventListener("input", () => { counted(); changed(); });
  return {
    written: () => rows.map((r) => ({ question: r.question.value, answer: r.answer.value })),
    fill: (pairs) => { rows.forEach((r, n) => { r.question.value = pairs[n]?.[0] ?? ""; r.answer.value = pairs[n]?.[1] ?? ""; }); mark(); counted(); },
    mark,
    /// Where the task gives the questions, they can be read but not changed.
    lock: (on) => { fixed = Boolean(on); box.classList.toggle("given", fixed); for (const r of rows) { r.question.readOnly = fixed; r.question.rows = fixed ? 4 : 2; r.qCount.hidden = fixed; } },
    /// Goes to the first row that is wrong, for eyes and for a keyboard.
    first: (found) => { const r = rows[(found[0]?.n ?? 1) - 1]; r.pair.scrollIntoView({ block: "center", behavior: "smooth" }); (fixed ? r.answer : r.question).focus({ preventScroll: true }); },
  };
};

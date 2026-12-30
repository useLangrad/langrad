// What the pages of langrad.com/earn share: the tickets this browser
// remembers, and small helpers.
import { TICKET } from "./check.js";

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

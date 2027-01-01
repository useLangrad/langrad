// What both pages of the offer need: the list of models, the makers' marks,
// the kept key, and calls to the server of the offer.
import { SAME } from "./offer.js";

export const $ = (s) => document.querySelector(s);
export const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text ?? "" }, more);
export const many = (n) => Math.round(n).toLocaleString("en-US");

/// The models and makers of the offer, as tools/newyear-models.py wrote them.
export const list = async (from = "models.json") => (await fetch(from)).json();

/// The mark of a maker: its picture, or its first letter when the set has none.
export const mark = (makers, who, base = "logos/", big = false) => {
  const box = make("span", "", { className: big ? "mark big" : "mark" });
  if (makers[who]?.logo) box.append(Object.assign(new Image(), { src: `${base}${who}.svg`, alt: "", loading: "lazy" }));
  else box.textContent = (makers[who]?.name ?? who).slice(0, 1);
  return box;
};

/// The key this browser made, kept here so that the page to try the models can use it.
export const kept = () => { try { return localStorage.getItem("langrad-key") || ""; } catch { return ""; } };
export const keep = (key) => { try { key ? localStorage.setItem("langrad-key", key) : localStorage.removeItem("langrad-key"); } catch {} };

/// Asks the server of the offer. Gives { ok, status, data }.
export const ask = async (path, { body, key, signal } = {}) => {
  const r = await fetch(SAME + path, {
    method: body ? "POST" : "GET", signal,
    headers: { ...(body ? { "content-type": "application/json" } : {}), ...(key ? { authorization: `Bearer ${key}` } : {}) },
    body: body ? JSON.stringify(body) : undefined,
  });
  return { ok: r.ok, status: r.status, data: await r.json().catch(() => ({})), raw: r };
};
export const why = (r) => String(r.data?.error?.message ?? `The server answers ${r.status}.`).slice(0, 300);

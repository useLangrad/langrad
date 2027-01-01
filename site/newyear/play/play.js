// The page to try the models of the offer: chat with a text model, make a
// picture, make a video. Every call goes to the server of the offer with the
// person's own key.
import { SAME } from "../offer.js";
import { $, ask, keep, kept, list, make, many, mark, why } from "../shared.js";

const HINT = { language: "Ask something", image: "Describe the picture", video: "Describe the video" };
let all = { models: [], makers: {} }, kind = "language", talk = [], busy = null;

const key = () => $("#key").value.trim();
const line = (text, who) => { $("#empty")?.remove(); const p = make("p", text, { className: `msg ${who}` }); $("#out").append(p); p.scrollIntoView({ block: "nearest" }); return p; };
const waiting = () => { const p = line("", "it"); const w = make("span", "", { className: "wait" }); w.append(make("i"), make("i"), make("i")); p.append(w); return p; };
const chosen = () => all.models.find((m) => m.id === $("#model").value);

/// What was made is kept in this browser (IndexedDB), so that it is there on
/// the next visit. It is never sent anywhere: another browser does not have it.
const db = new Promise((ok) => {
  try { const r = indexedDB.open("langrad-play", 1); r.onupgradeneeded = () => r.result.createObjectStore("made", { keyPath: "id", autoIncrement: true }); r.onsuccess = () => ok(r.result); r.onerror = () => ok(null); }
  catch { ok(null); }
});
const save = async (item) => {
  const d = await db; if (!d) return;
  await new Promise((ok) => { const t = d.transaction("made", "readwrite"); t.objectStore("made").add({ at: Date.now(), ...item }); t.oncomplete = t.onerror = t.onabort = ok; });
};
const saved = async (k) => {
  const d = await db; if (!d) return [];
  return new Promise((ok) => { const q = d.transaction("made").objectStore("made").getAll(); q.onsuccess = () => ok(q.result.filter((x) => x.kind === k)); q.onerror = () => ok([]); });
};
const forget = async (k) => {
  const d = await db; if (!d) return;
  await new Promise((ok) => {
    const t = d.transaction("made", "readwrite"), q = t.objectStore("made").openCursor();
    q.onsuccess = () => { const c = q.result; if (!c) return; if (c.value.kind === k) c.delete(); c.continue(); };
    t.oncomplete = t.onerror = t.onabort = ok;
  });
};
const day = (at) => new Date(at).toLocaleString(undefined, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
const EXT = { "image/jpeg": "jpg", "image/webp": "webp", "image/png": "png", "video/mp4": "mp4" };
/// A picture or a video with its name and a link to save it as a file.
const figure = (blob, name, prompt, at) => {
  const src = URL.createObjectURL(blob), isVideo = blob.type.startsWith("video/"), fig = make("figure");
  fig.append(isVideo ? make("video", "", { src, controls: true, playsInline: true }) : Object.assign(new Image(), { src, alt: prompt }), make("figcaption", `${name} · ${day(at)} · `));
  fig.lastChild.append(make("a", isVideo ? "Save the video" : "Save the picture", { href: src, download: `langrad-${at}.${EXT[blob.type] ?? "bin"}` }));
  return fig;
};
const bytes = (b64, type) => new Blob([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], { type });
const EMPTY = () => make("p", "Nothing yet. Write below and send.", { className: "small", id: "empty" });
/// Shows again what was made earlier with this kind of model.
const again = async () => {
  const k = kind, items = await saved(k);
  if (k !== kind || busy) return;
  $("#out").replaceChildren(...(items.length ? items.flatMap((x) => [make("p", x.prompt, { className: "msg me" }), x.blob ? figure(x.blob, x.name, x.prompt, x.at) : make("p", x.text, { className: "msg it", title: `${x.name} · ${day(x.at)}` })]) : [EMPTY()]));
  $("#out").lastElementChild?.scrollIntoView({ block: "nearest" });
};

const usage = async () => {
  const dl = $("#usage");
  if (!key()) { dl.hidden = true; return; }
  const r = await ask("/keys/me", { key: key() }).catch(() => null);
  if (!r?.ok) { dl.hidden = true; $("#key-say").textContent = r ? why(r) : "The server did not answer."; $("#key-say").classList.add("bad"); return; }
  keep(key()); $("#key-say").textContent = ""; $("#key-say").classList.remove("bad");
  dl.replaceChildren(make("dt", "Used"), make("dd", `$${r.data.spent.toFixed(2)} of $${many(r.data.dollars)}`), make("dt", "Calls"), make("dd", many(r.data.calls)), make("dt", "Until"), make("dd", new Date(r.data.until).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" })));
  dl.hidden = false;
};

const showChosen = () => {
  const m = chosen(), box = $("#chosen");
  if (!m) { box.replaceChildren(); $("#about").textContent = "No model fits. Try another word."; return; }
  const names = make("div"); names.append(make("b", m.name), make("span", `${all.makers[m.maker]?.name ?? m.maker} · ${m.id}`));
  box.replaceChildren(mark(all.makers, m.maker, "../logos/", true), names);
  $("#about").textContent = [m.about, m.price].filter(Boolean).join(" ");
  const secs = kind === "video" && Array.isArray(m.seconds) ? m.seconds : null;
  $("#seconds-row").hidden = !secs;
  if (secs) $("#seconds").replaceChildren(...secs.map((s) => make("option", `${s} seconds`, { value: String(s) })));
};
// First the maker, then only the models of that maker. A search narrows both.
const fits = () => { const q = $("#q").value.trim().toLowerCase(); return all.models.filter((m) => m.kind === kind && m.callable !== false && (!q || `${m.id} ${m.name} ${all.makers[m.maker]?.name ?? ""}`.toLowerCase().includes(q))); };
const models = () => {
  const who = $("#maker").value, was = $("#model").value, mine = fits().filter((m) => m.maker === who);
  $("#model").replaceChildren(...mine.map((m) => make("option", m.name, { value: m.id })));
  if (mine.some((m) => m.id === was)) $("#model").value = was;
  showChosen();
};
const fill = () => {
  const count = new Map(); for (const m of fits()) count.set(m.maker, (count.get(m.maker) ?? 0) + 1);
  const makers = [...count.keys()].sort((a, b) => count.get(b) - count.get(a)), was = $("#maker").value;
  $("#maker").replaceChildren(...makers.map((w) => make("option", `${all.makers[w]?.name ?? w} (${count.get(w)})`, { value: w })));
  if (makers.length) $("#maker").value = makers.includes(was) ? was : makers.includes("openai") ? "openai" : makers[0];
  models();
};
const setKind = (next) => {
  kind = next; talk = [];
  for (const b of document.querySelectorAll(".tabs button")) b.setAttribute("aria-pressed", String(b.dataset.kind === kind));
  $("#text").placeholder = HINT[kind]; $("#q").value = ""; fill(); $("#out").replaceChildren(EMPTY()); again();
};

/// Chat: the answer is written as it arrives.
const chat = async (text, m, signal) => {
  talk.push({ role: "user", content: text });
  const p = waiting();
  const r = await fetch(`${SAME}/v1/chat/completions`, { method: "POST", signal, headers: { "content-type": "application/json", authorization: `Bearer ${key()}` }, body: JSON.stringify({ model: m.id, messages: talk, stream: true, max_tokens: 2000 }) });
  if (!r.ok) { talk.pop(); const e = await r.json().catch(() => ({})); p.textContent = String(e?.error?.message ?? `The server answers ${r.status}.`).slice(0, 300); p.classList.add("bad"); return; }
  const reader = r.body.getReader(), read = new TextDecoder(); let rest = "", said = "";
  for (;;) {
    const { done, value } = await reader.read(); if (done) break;
    rest += read.decode(value, { stream: true });
    const lines = rest.split("\n"); rest = lines.pop();
    for (const l of lines) {
      if (!l.startsWith("data:") || l.includes("[DONE]")) continue;
      try { const piece = JSON.parse(l.slice(5)).choices?.[0]?.delta?.content; if (typeof piece === "string") { said += piece; p.textContent = said; } } catch {}
    }
  }
  if (!said) { p.textContent = "The model sent no text."; p.classList.add("bad"); talk.pop(); return; }
  talk.push({ role: "assistant", content: said });
  save({ kind: "language", model: m.id, name: m.name, prompt: text, text: said });
};

const picture = async (text, m, signal) => {
  const p = waiting();
  const r = await ask("/v1/images/generations", { key: key(), body: { model: m.id, prompt: text }, signal });
  const b64 = r.data?.data?.[0]?.b64_json;
  if (!r.ok || !b64) { p.textContent = r.ok ? "The model sent no picture." : why(r); p.classList.add("bad"); return; }
  const blob = bytes(b64, b64.startsWith("/9j/") ? "image/jpeg" : b64.startsWith("UklG") ? "image/webp" : "image/png"), at = Date.now();
  const fig = figure(blob, m.name, text, at);
  p.replaceWith(fig); fig.scrollIntoView({ block: "nearest" });
  save({ kind: "image", model: m.id, name: m.name, prompt: text, blob, at });
};

const video = async (text, m, signal) => {
  const p = line("Starting the video …", "it");
  const secs = $("#seconds-row").hidden ? undefined : Number($("#seconds").value);
  const r = await ask("/v1/videos", { key: key(), body: { model: m.id, prompt: text, ...(secs ? { duration: secs } : {}) }, signal });
  if (!r.ok) { p.textContent = why(r); p.classList.add("bad"); return; }
  const from = Date.now();
  for (;;) {
    await new Promise((go) => setTimeout(go, 5000));
    if (signal.aborted) return;
    p.textContent = `Making ${r.data.seconds} seconds of video … ${Math.round((Date.now() - from) / 1000)} s so far. This can take some minutes.`;
    const s = await ask(`/v1/videos/${r.data.id}`, { key: key(), signal }).catch(() => null);
    if (!s?.ok) continue;
    if (s.data.status === "pending") continue;
    if (s.data.status !== "completed") { p.textContent = s.data.error ?? "The video was not made."; p.classList.add("bad"); return; }
    // The video is fetched into this browser, so that it can be kept: its address stops working after some minutes.
    const blob = s.data.b64 ? bytes(s.data.b64, s.data.media_type ?? "video/mp4") : s.data.url ? await fetch(s.data.url, { signal }).then((f) => (f.ok ? f.blob() : null)).catch(() => null) : null;
    if (!blob && !s.data.url) { p.textContent = "The video is made, but it came without an address."; p.classList.add("bad"); return; }
    const at = Date.now();
    let fig;
    if (blob) { fig = figure(blob.type ? blob : new Blob([blob], { type: "video/mp4" }), m.name, text, at); save({ kind: "video", model: m.id, name: m.name, prompt: text, blob: blob.type ? blob : new Blob([blob], { type: "video/mp4" }), at }); }
    else { fig = make("figure"); fig.append(make("video", "", { src: s.data.url, controls: true, playsInline: true }), make("figcaption", `${m.name}. This one could not be kept here. Save it now: its address stops working after some minutes. `)); fig.lastChild.append(make("a", "Open the video", { href: s.data.url, target: "_blank", rel: "noopener" })); }
    p.replaceWith(fig); fig.scrollIntoView({ block: "nearest" });
    return;
  }
};

$("#ask").onsubmit = async (e) => {
  e.preventDefault();
  if (busy) { busy.abort(); return; }
  const text = $("#text").value.trim(), m = chosen();
  if (!text || !m) return;
  if (!key()) { line("Put your API key in the box on the left first.", "it").classList.add("bad"); return; }
  $("#text").value = ""; line(text, "me");
  busy = new AbortController(); $("#send").textContent = "Stop";
  try { await (kind === "language" ? chat : kind === "image" ? picture : video)(text, m, busy.signal); }
  catch (err) { if (err?.name !== "AbortError") line("The call did not go through. Check your connection and try again.", "it").classList.add("bad"); }
  finally { busy = null; $("#send").textContent = "Send"; usage(); }
};
$("#text").onkeydown = (e) => { if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); $("#ask").requestSubmit(); } };
// Deleting what is kept asks once more: the second press within some seconds does it.
let sure = 0;
$("#clear").onclick = async () => {
  if (Date.now() - sure > 5000) { sure = Date.now(); $("#clear").textContent = "Press again to delete"; setTimeout(() => { $("#clear").textContent = "Delete history"; }, 5000); return; }
  sure = 0; talk = []; await forget(kind); $("#clear").textContent = "Delete history"; $("#out").replaceChildren(EMPTY());
};
$("#q").oninput = fill; $("#model").onchange = showChosen; $("#maker").onchange = models; $("#key").onchange = usage;
for (const b of document.querySelectorAll(".tabs button")) b.onclick = () => setKind(b.dataset.kind);

$("#key").value = kept();
usage();
list("../models.json").then((d) => { all = d; setKind("language"); });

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
  $("#text").placeholder = HINT[kind]; $("#q").value = ""; fill();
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
};

const picture = async (text, m, signal) => {
  const p = waiting();
  const r = await ask("/v1/images/generations", { key: key(), body: { model: m.id, prompt: text }, signal });
  const b64 = r.data?.data?.[0]?.b64_json;
  if (!r.ok || !b64) { p.textContent = r.ok ? "The model sent no picture." : why(r); p.classList.add("bad"); return; }
  const kindOf = b64.startsWith("/9j/") ? "jpeg" : b64.startsWith("UklG") ? "webp" : "png";
  const fig = make("figure"), src = `data:image/${kindOf};base64,${b64}`;
  fig.append(Object.assign(new Image(), { src, alt: text }), make("figcaption", `${m.name}. `));
  fig.lastChild.append(make("a", "Save the picture", { href: src, download: `langrad-${Date.now()}.${kindOf}` }));
  p.replaceWith(fig); fig.scrollIntoView({ block: "nearest" });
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
    // A video that comes inside the answer is kept in this browser; one that comes as an address is played from there.
    const src = s.data.url ?? (s.data.b64 ? URL.createObjectURL(new Blob([Uint8Array.from(atob(s.data.b64), (c) => c.charCodeAt(0))], { type: s.data.media_type })) : "");
    if (!src) { p.textContent = "The video is made, but it came without an address."; p.classList.add("bad"); return; }
    const fig = make("figure"), v = make("video", "", { src, controls: true, playsInline: true });
    fig.append(v, make("figcaption", `${m.name}. Save it now: it is not kept for you. `));
    fig.lastChild.append(make("a", "Save the video", { href: src, download: `langrad-${Date.now()}.mp4`, target: "_blank", rel: "noopener" }));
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
$("#clear").onclick = () => { talk = []; $("#out").replaceChildren(make("p", "Nothing yet. Write below and send.", { className: "small", id: "empty" })); };
$("#q").oninput = fill; $("#model").onchange = showChosen; $("#maker").onchange = models; $("#key").onchange = usage;
for (const b of document.querySelectorAll(".tabs button")) b.onclick = () => setKind(b.dataset.kind);

$("#key").value = kept();
usage();
list("../models.json").then((d) => { all = d; setKind("language"); });

// The part of the home page about the API: the clock of the offer, a call
// that is written for the model the visitor picks, and the makers' marks.
const $ = (id) => document.getElementById(id);
const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text ?? "" }, more);
const two = (n) => String(n).padStart(2, "0");
const many = (n) => Math.round(n).toLocaleString("en-US");

if ($("api")) {
  // The clock, on the time of the server.
  let offer = null, ahead = 0;
  const tick = () => {
    if (!offer?.start) return;
    const now = Date.now() + ahead, before = now < offer.start, left = Math.max(0, (before ? offer.start : offer.end) - now), s = Math.floor(left / 1000);
    $("api-clock-say").textContent = before ? "The offer opens in" : left ? "The offer ends in" : "The offer is over";
    $("api-h").textContent = two(Math.floor(s / 3600)); $("api-m").textContent = two(Math.floor(s / 60) % 60); $("api-s").textContent = two(s % 60);
  };
  fetch("/api/open/offer").then((r) => r.json()).then((o) => { offer = o; ahead = o.now - Date.now(); tick(); setInterval(tick, 1000); }).catch(() => { $("api-clock-say").textContent = "The offer"; });

  // The call, written for the chosen model.
  const CALL = {
    language: (id) => `curl https://api.langrad.com/v1/chat/completions \\\n  -H "Authorization: Bearer $LANGRAD_KEY" \\\n  -d '{"model": "${id}", "messages": [{"role": "user", "content": "Hello"}]}'`,
    image: (id) => `curl https://api.langrad.com/v1/images/generations \\\n  -H "Authorization: Bearer $LANGRAD_KEY" \\\n  -d '{"model": "${id}", "prompt": "A red fox in the snow"}'`,
    video: (id) => `curl https://api.langrad.com/v1/videos \\\n  -H "Authorization: Bearer $LANGRAD_KEY" \\\n  -d '{"model": "${id}", "prompt": "Waves at sunrise"}'`,
  };
  let all = { models: [], makers: {} }, kind = "language";
  const mark = (who) => {
    const box = $("api-mark"); box.replaceChildren();
    if (all.makers[who]?.logo) box.append(Object.assign(new Image(), { src: `newyear/logos/${who}.svg`, alt: "" })); else box.textContent = (all.makers[who]?.name ?? who).slice(0, 1);
  };
  const show = () => {
    const m = all.models.find((x) => x.id === $("api-pick").value); if (!m) return;
    mark(m.maker); $("api-code").textContent = CALL[kind](m.id); $("api-price").textContent = [all.makers[m.maker]?.name, m.price].filter(Boolean).join(" · ");
  };
  const fits = () => all.models.filter((m) => m.kind === kind && m.callable !== false);
  // First the maker, then only the models of that maker.
  const models = () => {
    const who = $("api-maker").value;
    $("api-pick").replaceChildren(...fits().filter((m) => m.maker === who).map((m) => make("option", m.name, { value: m.id })));
    show();
  };
  const fill = () => {
    const count = new Map(); for (const m of fits()) count.set(m.maker, (count.get(m.maker) ?? 0) + 1);
    const makers = [...count.keys()].sort((a, b) => count.get(b) - count.get(a)), was = $("api-maker").value;
    $("api-maker").replaceChildren(...makers.map((w) => make("option", `${all.makers[w]?.name ?? w} (${count.get(w)})`, { value: w })));
    $("api-maker").value = makers.includes(was) ? was : makers.includes("openai") ? "openai" : makers[0];
    models();
  };
  for (const b of document.querySelectorAll(".api-tabs button")) b.onclick = () => {
    kind = b.dataset.kind;
    for (const x of document.querySelectorAll(".api-tabs button")) x.setAttribute("aria-pressed", String(x === b));
    fill();
  };
  $("api-pick").onchange = show; $("api-maker").onchange = models;
  $("api-copy").onclick = async () => { try { await navigator.clipboard.writeText($("api-code").textContent); $("api-copy").textContent = "Copied"; setTimeout(() => { $("api-copy").textContent = "Copy the call"; }, 1400); } catch {} };

  fetch("newyear/models.json").then((r) => r.json()).then((d) => {
    all = d;
    $("api-models").textContent = many(d.models.length); $("api-makers").textContent = many(Object.keys(d.makers).length);
    fill();
    // The marks move in a row: the list is written twice so that it never ends.
    const count = {}; for (const m of d.models) count[m.maker] = (count[m.maker] ?? 0) + 1;
    const known = Object.keys(d.makers).filter((w) => d.makers[w].logo).sort((a, b) => count[b] - count[a]);
    const item = (who, hidden) => { const li = make("li"); if (hidden) li.setAttribute("aria-hidden", "true"); li.append(Object.assign(new Image(), { src: `newyear/logos/${who}.svg`, alt: "", loading: "lazy" }), make("b", d.makers[who].name), make("span", `${count[who]} ${count[who] === 1 ? "model" : "models"}`)); return li; };
    $("api-logos").replaceChildren(...known.map((w) => item(w, false)), ...known.map((w) => item(w, true)));
  }).catch(() => {});
}

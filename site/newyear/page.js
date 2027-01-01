// The page of the New Year offer: the clock, the key for a wallet that holds
// GRAD, and the list of models. No key of a wallet is ever seen here: the
// wallet shows the text to sign and asks the person.
import { KINDS, dayOf, keyText } from "./offer.js";
import { $, ask, keep, kept, list, make, many, mark, why } from "./shared.js";
import { connect, look, short, wallets } from "../own-model/wallet.js";

const say = (text, bad = false) => { $("#say").textContent = text; $("#say").classList.toggle("bad", bad); };
const two = (n) => String(n).padStart(2, "0");
const date = (ms) => new Date(ms).toLocaleString(undefined, { day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit" });

// The clock. It runs on the time of the server, so a wrong clock on this computer does not move it.
let offer = null, ahead = 0;
const tick = () => {
  if (!offer?.start) { $("#clock-say").textContent = "The offer opens soon"; return; }
  const now = Date.now() + ahead, before = now < offer.start, left = Math.max(0, (before ? offer.start : offer.end) - now), s = Math.floor(left / 1000);
  $("#clock-say").textContent = before ? "The offer opens in" : left ? "The offer ends in" : "The offer is over";
  $("#clock").classList.toggle("over", !before && !left);
  $("#c-h").textContent = two(Math.floor(s / 3600)); $("#c-m").textContent = two(Math.floor(s / 60) % 60); $("#c-s").textContent = two(s % 60);
};
const readOffer = async () => {
  const r = await ask("/offer").catch(() => null);
  if (!r?.ok) return;
  offer = r.data; ahead = offer.now - Date.now();
  if (offer.dollars > 0) {
    $("#rule-dollars").replaceChildren(make("b", "How much: "), `each key may use up to $${many(offer.dollars)} of model calls in its 30 days, counted at the list prices of the gateway. Calls that fail cost nothing.`);
    // The value is named only as far as a key can really use it.
    if (offer.dollars >= 300) { $("#f-value").textContent = `$${many(offer.dollars)}+`; $("#f-value-say").textContent = "of model calls, free for holders of GRAD"; $("#value-note").textContent = `Worth more than $${many(offer.dollars)} of model calls at list prices, free.`; }
    else $("#value-note").textContent = `Each key includes up to $${many(offer.dollars)} of model calls at list prices, free.`;
  }
  tick();
};
setInterval(tick, 1000);

// The key
const hex = (text) => "0x" + [...new TextEncoder().encode(text)].map((b) => b.toString(16).padStart(2, "0")).join("");
const reason = (e) => {
  if (e?.code === 4001 || /reject|denied|cancel/i.test(e?.message ?? "")) return "You said no in the wallet. Nothing was signed.";
  if (e?.code === -32002) return "The wallet is already asking you something. Open it and answer there.";
  return (e?.message ?? "The wallet refused.").slice(0, 200);
};
const row = (dl, name, value) => dl.append(make("dt", name), make("dd", value));
const usage = async () => {
  const key = kept(), dl = $("#mine");
  if (!key) { dl.hidden = true; return false; }
  const r = await ask("/keys/me", { key }).catch(() => null);
  if (!r?.ok) { if (r?.status === 401) keep(""); dl.hidden = true; return false; }
  dl.replaceChildren();
  row(dl, "Wallet", short(r.data.wallet)); row(dl, "Key ends in", `…${r.data.tail}`); row(dl, "Works until", date(r.data.until));
  row(dl, "Used", `$${r.data.spent.toFixed(2)} of $${many(r.data.dollars)}, in ${many(r.data.calls)} calls`);
  dl.hidden = false;
  return true;
};
/// The window of Privy for choosing a wallet, the same as on the marketplace
/// (wallet.js, built in the marketplace's folder `wallet`). It is loaded when
/// it is needed the first time. It only connects: the key is still given for
/// a signature.
let loading, direct = false;
const choose = async () => {
  if (!window.chooseWallet) await (loading ??= new Promise((ok, no) => {
    const s = document.createElement("script");
    s.src = "wallet.js"; s.onload = ok;
    s.onerror = () => { loading = undefined; s.remove(); no(new Error("The wallet window could not be loaded.")); };
    document.head.append(s);
  }));
  return window.chooseWallet();
};
const viaWindow = async () => {
  say("Opening the wallet window …");
  let now;
  try { now = await choose(); }
  catch (e) {
    // Without the window, the wallets of this browser can still be asked directly.
    if (e?.privy || /No wallet was connected/.test(e?.message ?? "")) return say("No wallet was connected.", true);
    direct = true; show(); return say(`${e?.message ?? "The wallet window could not be loaded."} You can connect a wallet of this browser directly.`, true);
  }
  await create({ name: "your wallet", provider: now.provider });
};
const create = async (w) => {
  try {
    say(`Open ${w.name} and allow this page.`);
    const account = await connect(w.provider), day = dayOf(Date.now() + ahead);
    say("Sign the short text in your wallet. It moves nothing.");
    const signature = await w.provider.request({ method: "personal_sign", params: [hex(keyText(account, day)), account] });
    say("Checking the GRAD of this wallet and making your key …");
    const r = await ask("/keys", { body: { wallet: account, day, signature } });
    if (!r.ok) return say(why(r), true);
    keep(r.data.key);
    $("#secret").textContent = r.data.key; $("#made").hidden = false;
    say(r.data.again ? "This is a new key in place of your old one. The old one no longer works." : "Your key is ready. It works now.");
    await usage(); show();
  } catch (e) { say(reason(e), true); }
};
const show = async () => {
  const has = !$("#mine").hidden;
  $("#state").textContent = has ? "This browser holds a key of the offer. You can try it on the page of the models, or make a new one in its place."
    : "Connect the wallet that holds your GRAD to make your key.";
  $("#do").replaceChildren(
    make("button", has ? "Make a new key" : "Connect wallet", { type: "button", className: has ? "quiet" : "", onclick: viaWindow }),
    ...(direct ? [...wallets.values()].map((w) => make("button", `Connect ${w.name}`, { type: "button", className: "quiet", onclick: () => create(w) })) : []),
    ...(has ? [make("a", "Try the models", { className: "pill", href: "play/" }), make("button", "Forget the key here", { type: "button", className: "quiet", onclick: () => { keep(""); $("#made").hidden = true; $("#mine").hidden = true; say(""); show(); } })] : []),
  );
};
$("#copy").onclick = async () => { try { await navigator.clipboard.writeText($("#secret").textContent); $("#copy").textContent = "Copied"; setTimeout(() => { $("#copy").textContent = "Copy"; }, 1500); } catch { say("Select the key and copy it by hand.", true); } };

// The models
const STEP = 48;
let all = { models: [], makers: {} }, kind = "", maker = "", shown = STEP;
const card = (m) => {
  const li = make("li"), top = make("div", "", { className: "top" }), names = make("div");
  names.append(make("h3", m.name), make("span", all.makers[m.maker]?.name ?? m.maker, { className: "by" }));
  top.append(mark(all.makers, m.maker, "logos/", true), names, make("span", KINDS[m.kind], { className: "kind" }));
  const id = make("p", "", { className: "id" }), copy = make("button", "Copy", { type: "button" });
  copy.onclick = async () => { try { await navigator.clipboard.writeText(m.id); copy.textContent = "Copied"; setTimeout(() => { copy.textContent = "Copy"; }, 1200); } catch {} };
  copy.setAttribute("aria-label", `Copy the name ${m.id}`);
  id.append(make("code", m.id), copy);
  li.append(top, make("p", m.about), id, make("p", [m.context ? `${many(m.context)} tokens of context` : "", m.price].filter(Boolean).join(" · "), { className: "price" }));
  return li;
};
const draw = () => {
  const q = $("#q").value.trim().toLowerCase();
  const fit = all.models.filter((m) => (!kind || m.kind === kind) && (!maker || m.maker === maker) && (!q || `${m.id} ${m.name} ${all.makers[m.maker]?.name ?? ""}`.toLowerCase().includes(q)));
  $("#grid").replaceChildren(...fit.slice(0, shown).map(card));
  $("#count").textContent = fit.length ? `${many(fit.length)} ${fit.length === 1 ? "model" : "models"}` : "No model fits. Try another word.";
  $("#more").hidden = fit.length <= shown; $("#more").textContent = `Show more (${many(fit.length - shown)} left)`;
};
const drawMakers = () => {
  const count = {}; for (const m of all.models) if (!kind || m.kind === kind) count[m.maker] = (count[m.maker] ?? 0) + 1;
  $("#makers").replaceChildren(...Object.entries(count).sort((a, b) => b[1] - a[1]).map(([who, n]) => {
    const b = make("button", "", { type: "button", onclick: () => { maker = maker === who ? "" : who; shown = STEP; drawMakers(); draw(); } });
    b.setAttribute("aria-pressed", String(maker === who));
    b.append(mark(all.makers, who), `${all.makers[who]?.name ?? who} ${n}`);
    return b;
  }));
};
$("#q").oninput = () => { shown = STEP; draw(); };
$("#more").onclick = () => { shown += STEP * 2; draw(); };
for (const b of document.querySelectorAll(".tabs button")) b.onclick = () => {
  kind = b.dataset.kind; maker = ""; shown = STEP;
  for (const x of document.querySelectorAll(".tabs button")) x.setAttribute("aria-pressed", String(x === b));
  drawMakers(); draw();
};

look(show);
readOffer();
usage().then(show);
list().then((d) => {
  all = d;
  const n = (k) => d.models.filter((m) => m.kind === k).length;
  $("#n-models").textContent = $("#f-models").textContent = many(d.models.length); $("#n-makers").textContent = many(Object.keys(d.makers).length);
  for (const k of Object.keys(KINDS)) $(`#k-${k}`).textContent = many(n(k));
  for (const el of document.querySelectorAll("[data-first]")) { const has = d.models.some((m) => m.id === el.textContent); if (!has) el.textContent = d.models.find((m) => m.kind === el.dataset.first && m.callable !== false)?.id ?? el.textContent; }
  drawMakers(); draw();
});

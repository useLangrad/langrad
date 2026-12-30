// The form on langrad.com/own-model. It shows what order.js offers, asks the
// server to check the order and to name the price, and lets a wallet pay it.
import { GROUPS, LANGUAGES, OPEN, PRICES_FINAL, SIZES, STYLES, WAIT, check, eth, type } from "./order.js";
import { connect, done, link, look, payEth, payGrad, short, toChain, wallets } from "./wallet.js";

const $ = (s) => document.querySelector(s);
const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text ?? "" }, more);
const form = $("#order"), list = $("#types"), find = $("#find"), group = $("#group");
const total = GROUPS.reduce((n, g) => n + g.types.length, 0);
const grad = SIZES.every((s) => Number.isSafeInteger(s.grad) && s.grad > 0);
let chosen = "";
/// The connected wallet: its name, the way to ask it, and the account.
let wallet = null;
let busy = false;

$("#closed").hidden = OPEN;
for (const g of GROUPS) group.append(make("option", `${g.name} (${g.types.length})`, { value: g.id }));
for (const [id, name, about] of STYLES) $("#style").append(make("option", `${name}: ${about}`, { value: id }));
for (const [id, name] of LANGUAGES) $("#language").append(make("option", name, { value: id }));

/// One choice with a round of text, as a radio button that fills its card.
const pick = (field, value, lines) => {
  const card = make("label", "", { className: "pick" });
  card.append(make("input", "", { type: "radio", name: field, value }), ...lines);
  return card;
};
const tokens = (n) => n.toLocaleString("en-US");
for (const s of SIZES)
  $("#sizes").append(pick("size", s.id, [make("b", s.name), make("small", s.about), make("span", grad ? `${eth(s.price)} ETH or ${tokens(s.grad)} GRAD` : `${eth(s.price)} ETH`, { className: "cost" })]));
form.elements.size.value = "medium";
$("#pays").append(
  pick("pay", "eth", [make("b", "ETH"), make("small", "On Robinhood Chain.")]),
  pick("pay", "grad", [make("b", "GRAD"), make("small", grad ? "The token of Langrad, on Robinhood Chain." : "The price in GRAD is not set yet.")]),
);
form.elements.pay.value = "eth";
form.elements.pay[1].disabled = !grad;

/// The kinds that fit the search and the field. The chosen one stays chosen.
const show = () => {
  const words = find.value.toLowerCase().split(/\s+/).filter(Boolean);
  const cards = [];
  for (const g of GROUPS) {
    if (group.value && group.value !== g.id) continue;
    for (const [id, name, about] of g.types) {
      const all = `${name} ${about} ${g.name}`.toLowerCase();
      if (!words.every((w) => all.includes(w))) continue;
      const card = pick("type", id, [make("em", g.name), make("b", name), make("small", about)]);
      card.firstChild.checked = id === chosen;
      cards.push(card);
    }
  }
  list.replaceChildren(...cards);
  $("#count").textContent = cards.length === total ? `${total} kinds of models. Choose one.` : cards.length ? `${cards.length} of ${total} kinds.` : "Nothing fits. Try another word, or all fields.";
};

/// What the chosen size costs, in the words of the chosen way to pay.
const cost = () => {
  const size = SIZES.find((s) => s.id === form.elements.size.value);
  return form.elements.pay.value === "grad" ? `${tokens(size.grad)} GRAD` : `${eth(size.price)} ETH`;
};

/// The line above the price, the price itself, and what the button does next.
const sum = () => {
  const kind = type(chosen), size = SIZES.find((s) => s.id === form.elements.size.value);
  $("#warning").hidden = !kind?.warning;
  $("#warning").textContent = kind?.warning ?? "";
  $("#summary").textContent = kind ? `${kind.name}, ${size.name.toLowerCase()}${form.elements.name.value.trim() ? `, called ${form.elements.name.value.trim().toLowerCase()}` : ""}.` : "Choose a kind of model to see its price.";
  $("#price").textContent = kind ? cost() : "–";
  $("#final").textContent = kind && !PRICES_FINAL ? "This price is not final." : "";
  $("#left").textContent = `${form.elements.purpose.value.length} of 400.`;
  $("#go").textContent = !OPEN ? "Check my order" : wallet ? `Pay ${cost()}` : "Check my order and connect a wallet";
};

const filled = () => ({
  type: chosen,
  name: form.elements.name.value,
  style: form.elements.style.value,
  size: form.elements.size.value,
  language: form.elements.language.value,
  purpose: form.elements.purpose.value,
});

/// Shows what is wrong below its field, or clears all such lines.
const complain = (field, why) => {
  for (const p of document.querySelectorAll(".wrong")) {
    p.hidden = p.dataset.for !== field;
    p.textContent = p.hidden ? "" : why;
  }
  if (!field) return;
  const at = field === "type" ? find : form.elements[field];
  (at instanceof RadioNodeList ? at[0] : at)?.focus();
  document.querySelector(`.wrong[data-for="${field}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" });
};

const tell = (text, bad = false) => { $("#result").textContent = text; $("#result").classList.toggle("bad", bad); };

/// What a wallet said when it refused, in words for a person.
const reason = (e) => {
  if (e?.code === 4001 || /reject|denied|cancel/i.test(e?.message ?? "")) return "You said no in the wallet. Nothing was paid.";
  if (e?.code === -32002) return "The wallet is already asking you something. Open it and answer there.";
  return (e?.message ?? "The wallet refused.").slice(0, 200);
};

/// The wallets of this browser as buttons, or the connected one.
const offer = () => {
  if (wallet) {
    $("#wallet-note").textContent = `Connected: ${wallet.name}, ${short(wallet.account)}.`;
    return $("#wallets").replaceChildren(make("button", "Use another wallet", { type: "button", onclick: () => { wallet = null; offer(); sum(); } }));
  }
  $("#wallet-note").textContent = wallets.size
    ? "Choose the wallet you pay with. It will ask you before it shows this page your address."
    : "No wallet was found in this browser. Install one, or open this page in the browser of your wallet app, and load the page again.";
  $("#wallets").replaceChildren(...[...wallets.values()].map((w) => make("button", w.name, {
    type: "button",
    onclick: async () => {
      tell(`Open ${w.name} and allow this page.`);
      try {
        wallet = { name: w.name, provider: w.provider, account: await connect(w.provider) };
        w.provider.on?.("accountsChanged", ([next]) => { if (wallet?.provider === w.provider) { wallet = next ? { ...wallet, account: next } : null; offer(); sum(); } });
        tell(`Connected. Press “Pay ${cost()}” when the order is as you want it.`);
      } catch (e) { tell(reason(e), true); }
      offer(); sum();
    },
  })));
};

// ---- The orders started in this browser

const mine = () => { try { return JSON.parse(localStorage.orders ?? "[]").filter((o) => o?.id && o?.wallet); } catch { return []; } };
const remember = (o) => { try { localStorage.orders = JSON.stringify([o, ...mine().filter((x) => x.id !== o.id)].slice(0, 30)); } catch {} };
const day = (seconds) => new Date(seconds * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });

/// What the server and the chain say about one order, as a line for a person.
const line = (said) => {
  if (said.state === "delivered") return "Delivered. Questions go to support@langrad.com.";
  if (said.state === "refunded") return "Paid back. The money can be taken out of the contract to your wallet.";
  if (said.state === "paid" && !said.enough) return "A payment arrived, but not the full price. Write to support@langrad.com.";
  if (said.state === "paid") return `Paid. We are building it. If it is not delivered by ${day(said.paidAt + WAIT)}, anybody can send the money back to you.`;
  return said.order.expiry * 1000 < Date.now() ? "Not paid. The time for this price is over; start a new order." : "Not paid yet.";
};

const showMine = async () => {
  const all = mine();
  $("#mine").hidden = !all.length;
  const cards = all.map((o) => {
    const card = make("div", "", { className: "card" });
    card.append(make("p", "", {}), make("p", "Asking …", { className: "note" }), make("small", `Order ${o.id}`));
    card.firstChild.append(make("b", o.name), ` · ${o.size}, ${o.price}`);
    return card;
  });
  $("#orders").replaceChildren(...cards);
  await Promise.all(all.map(async (o, n) => {
    const at = cards[n].children[1];
    try {
      const r = await fetch("/api/own-model/state", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id: o.id, wallet: o.wallet }) });
      const said = await r.json();
      at.textContent = r.ok ? line(said) : (said.why ?? "This order could not be read.");
    } catch { at.textContent = "The server could not be reached."; }
  }));
};

// ---- Checking and paying

/// Asks the server to check the order. Returns what it said, or nothing
/// after it told the person what is wrong.
const checked = async (path, body) => {
  const r = await fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const said = await r.json();
  if (said.wrong) { complain(said.wrong, said.why); tell(""); return; }
  if (!r.ok) { tell(said.why ?? "The server refused this. Try again later.", true); return; }
  return said;
};

const pay = async (order) => {
  const how = form.elements.pay.value;
  tell("Saving your order …");
  const made = await checked("/api/own-model/order", { ...order, wallet: wallet.account, pay: how });
  if (!made) return;
  remember({ id: made.id, wallet: wallet.account, name: order.name, size: order.size, price: cost() });
  showMine();
  tell("Changing your wallet to Robinhood Chain …");
  await toChain(wallet.provider, made.chain);
  const hash = await (how === "grad" ? payGrad : payEth)(wallet.provider, wallet.account, made, (text) => tell(text));
  tell("Sent. Waiting for the chain …");
  const went = await done(wallet.provider, hash);
  const seen = make("a", "See the payment on the chain", { href: link(hash), rel: "noopener", target: "_blank" });
  tell(went ? "Paid. Your order is below, under “Your orders”. " : "The chain refused the payment. Nothing was paid. ", !went);
  $("#result").append(seen);
  showMine();
};

find.addEventListener("input", show);
group.addEventListener("change", show);
list.addEventListener("change", (e) => { chosen = e.target.value; complain(); sum(); });
form.addEventListener("input", () => { if (!busy) tell(""); sum(); });

form.addEventListener("submit", async (e) => {
  e.preventDefault();
  if (busy) return;
  const own = check(filled());
  complain(own.wrong, own.why);
  if (own.wrong) return tell("");
  busy = $("#go").disabled = true;
  tell("Checking …");
  try {
    if (OPEN && wallet) await pay(own.order);
    else {
      const said = await checked("/api/own-model/check", own.order);
      if (said) {
        const price = `${said.price.eth} ETH${said.price.final ? "" : " (not final)"}`;
        if (!said.open) tell(`Your order is valid and would cost ${price}. Orders are not open yet, so nothing was ordered, saved or paid.`);
        else {
          $("#wallet").hidden = false;
          offer();
          tell(`Your order is valid and costs ${cost()}. Connect a wallet above to pay it.`);
        }
      }
    }
  } catch (e) {
    tell(e instanceof TypeError ? "The server could not be reached. Nothing was paid. Try again in a minute." : reason(e), true);
  }
  busy = $("#go").disabled = false;
});

look(() => { if (!$("#wallet").hidden) offer(); });
show();
sum();
showMine();

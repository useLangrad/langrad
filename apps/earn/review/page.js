// The review page of langrad.com/earn, for our own people. Everything a
// stranger wrote is put into the page as text, never as HTML.
const $ = (s) => document.querySelector(s);
const make = (tag, text, more = {}) => Object.assign(document.createElement(tag), { textContent: text ?? "" }, more);
const when = (ms) => new Date(ms).toLocaleString("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
const usdc = (units) => (typeof units === "string" && /^\d+$/.test(units) ? `${Number(BigInt(units)) / 1e6} USDC` : "–");
const tell = (at, text, bad = false) => { $(at).textContent = text; $(at).classList.toggle("bad", bad); };

const ask = async (path, body) => {
  const r = await fetch(`api/${path}`, body ? { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) } : { cache: "no-store" });
  let said = {};
  try { said = await r.json(); } catch {}
  return { ok: r.ok, said: said ?? {}, status: r.status };
};

let all = { tasks: [], works: [] }, open = null, days = 3;

const STAND = { open: "open", closed: "closed in our settings", paused: "the pool is not open or not funded on vAPI", unknown: "vAPI cannot be read right now", full: "all places are taken", ended: "ended" };

const drawTasks = () => {
  $("#tasks").replaceChildren(...all.tasks.map((t) => {
    const card = make("div", "", { className: "card" }), head = make("p"), c = t.count;
    head.append(make("b", t.name), ` · ${STAND[t.state] ?? t.state}`);
    const pool = make("p", `Places ${t.places} · waiting ${c.waiting} · to correct ${c.correct} · approved, not paid ${c.approved} · paid ${c.paid} · rejected ${c.rejected} · expired ${c.expired}. `, { className: "note" });
    pool.append(`The pool can pay ${t.left === null ? "an unknown number of" : t.left} more ${t.left === 1 ? "reward" : "rewards"} of ${usdc(t.reward)}. `);
    if (t.pool) pool.append(make("a", "The pool on vAPI", { href: t.pool, rel: "noopener noreferrer", target: "_blank" }));
    const codes = make("p", `${t.codes} unused invite ${t.codes === 1 ? "code" : "codes"}.${t.codes < c.waiting ? " Fewer than the waiting works: make more on the pool's page on vAPI." : ""}`, { className: t.codes < c.waiting ? "wrong" : "note" });
    const field = make("textarea", "", { rows: 3, placeholder: "Paste the invite codes of this pool, one in a line", spellcheck: false, autocomplete: "off" });
    field.setAttribute("aria-label", `Invite codes for ${t.name}`);
    const add = make("button", "Keep these codes", { type: "button" });
    add.onclick = async () => {
      const got = await ask("codes", { task: t.id, codes: field.value });
      tell("#say", got.ok ? `${got.said.added} new ${got.said.added === 1 ? "code" : "codes"} kept. ${got.said.unused} unused now.` : got.said.why ?? "The codes were not kept.", !got.ok);
      if (got.ok) load();
    };
    // The unused codes, in the order in which they are given out, so that one
    // pasted by mistake can be seen and taken away.
    const spare = make("ul", "", { className: "codes" });
    for (const code of t.spare ?? []) {
      const row = make("li"), off = make("button", "Remove", { type: "button" });
      off.setAttribute("aria-label", `Remove the invite code ${code}`);
      off.onclick = async () => {
        const got = await ask("code-remove", { task: t.id, code });
        tell("#say", got.ok ? `Code removed. ${got.said.unused} unused now.` : got.said.why ?? "The code was not removed.", !got.ok);
        if (got.ok) load();
      };
      row.append(make("code", code), off);
      spare.append(row);
    }
    card.append(head, pool, codes, spare, field, add);
    return card;
  }));
};

const ORDER = { waiting: 0, approved: 1, correct: 2, paid: 3, rejected: 4, expired: 5 };
const NAME = { correct: "to correct" };
const drawWorks = () => {
  const out = [];
  for (const t of all.tasks) {
    const works = all.works.filter((w) => w.task === t.id).sort((a, b) => ORDER[a.state] - ORDER[b.state] || a.sent - b.sent);
    if (!works.length) continue;
    out.push(make("h3", t.name), ...works.map((w) => {
      const b = make("button", "", { type: "button", className: w.state });
      b.dataset.work = w.id;
      if (w.id === open) b.setAttribute("aria-current", "true");
      const late = w.state === "waiting" && all.now - (w.again ?? w.sent) > (days - 1) * 86_400_000;
      b.append(make("em", NAME[w.state] ?? w.state), `Work ${w.id} · sent ${when(w.sent)}${w.again ? ` · corrected ${when(w.again)}` : ""}${w.state === "correct" ? ` · until ${when(w.due)}` : ""}${w.number ? ` · ${w.number}` : ""}${late ? " · answer soon" : ""}`);
      b.onclick = () => show(w.id);
      return b;
    }));
  }
  $("#works").replaceChildren(...(out.length ? out : [make("p", "No work was sent yet.", { className: "note" })]));
};

const load = async () => {
  const got = await ask("list").catch(() => null);
  if (!got?.ok) return tell("#say", got?.said.why ?? "The list could not be read. Load the page again.", true);
  all = got.said;
  days = all.days ?? days;
  $("#days").textContent = days;
  $("#who").textContent = `Signed in through Cloudflare Access as ${all.who}.`;
  drawTasks(); drawWorks();
};

const show = async (id) => {
  open = id;
  drawWorks();
  tell("#done", "");
  const got = await ask(`work?id=${id}`).catch(() => null);
  if (!got?.ok) return tell("#say", got?.said.why ?? "This work could not be read.", true);
  const { work, warnings } = got.said;
  $("#h-one").textContent = `Work ${work.id}`;
  $("#one-facts").textContent = `${all.tasks.find((t) => t.id === work.task)?.name ?? work.task} · ${work.state} · sent ${when(work.sent)}${work.answered ? ` · answered ${when(work.answered)}` : ""}${work.number ? ` · approval number ${work.number}` : ""}${work.payment ? ` · ${work.payment}` : ""}${work.reason ? ` · reason: ${work.reason}` : ""}${work.asked ? ` · asked to correct: ${work.asked}` : ""}${work.again ? ` · corrected ${when(work.again)}` : ""}${work.state === "correct" ? ` · until ${when(work.due)}` : ""}`;
  $("#warnings").replaceChildren(...warnings.map((x) => make("p", x)));
  $("#note").textContent = work.note || (work.pairs.length ? "" : "Erased.");
  // A work can be sent back once only.
  $("#fix").hidden = work.due !== null;
  $("#pairs").replaceChildren(...work.pairs.map((p) => { const li = make("li"); li.append(make("b", p.question), p.answer, make("small", `\n${p.question.length} and ${p.answer.length} characters`)); return li; }));
  $("#acts").hidden = work.state !== "waiting";
  $("#pay").hidden = work.state !== "approved";
  $("#number").textContent = work.number ?? "";
  $("#reason").value = $("#payment").value = $("#asked").value = "";
  $("#one").hidden = false;
  $("#one").scrollIntoView({ behavior: "smooth" });
};

const act = (button, path, body, good) => {
  $(button).addEventListener("click", async () => {
    if (open === null) return;
    $(button).disabled = true;
    const got = await ask(path, { id: open, ...body() }).catch(() => null);
    $(button).disabled = false;
    if (!got?.ok) return tell("#done", got?.said.why ?? "The server could not be reached. Nothing was changed.", true);
    await load();
    await show(open);
    tell("#done", good(got.said));
  });
};
act("#approve", "approve", () => ({}), (said) => `Approved, with the number ${said.number}. The person sees the invite code and this number on the ticket.`);
act("#correct", "correct", () => ({ asked: $("#asked").value }), () => "Sent back. The person has two days to correct it, once.");
act("#reject", "reject", () => ({ reason: $("#reason").value }), () => "Rejected. The examples and the note are erased.");
act("#paid", "paid", () => ({ payment: $("#payment").value }), () => "Marked as paid. The ticket shows the payment.");

load();

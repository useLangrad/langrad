// The page of one ticket of langrad.com/earn: what we answered to a sent work,
// and, when it is approved, how to collect the money on vAPI. The code of the
// ticket stands after the # of the address and is sent in the body of the
// question to our server, never in an address.
import { PAYMENT, TICKET, usdc } from "./check.js";
import { $, ask, day, listed, make, remember, tickets, watch, when } from "./mine.js";

watch();
let timer;

const copy = (text) => {
  const b = make("button", "Copy", { type: "button", className: "copy" });
  b.onclick = async () => { try { await navigator.clipboard.writeText(text); b.textContent = "Copied"; } catch { b.textContent = "Mark it and copy"; } setTimeout(() => { b.textContent = "Copy"; }, 3000); };
  return b;
};
const code = (text) => { const p = make("p", "", { className: "code" }); p.append(make("code", text), copy(text)); return p; };
const outside = (text, href) => make("a", text, { href, rel: "noopener noreferrer", target: "_blank" });
const big = (text) => make("p", text, { className: "stand-big" });

/// The examples of a waiting work, as text.
const yours = (pairs) => {
  const box = make("details", "", { className: "yours" }), list = make("ol");
  for (const p of pairs) { const li = make("li"); li.append(make("b", p.question), p.answer); list.append(li); }
  box.append(make("summary", `Your ${pairs.length} examples`), list);
  return box;
};

const drawn = {
  waiting: (t) => [big("We are reading your work."), make("p", `You get the answer on this page by ${day(t.answer)} at the latest. Nothing is sent to you: come back to this link.`), yours(Array.isArray(t.pairs) ? t.pairs : [])],
  approved: (t) => {
    const steps = make("ol", "", { className: "steps" }), step = (title, ...more) => { const li = make("li"); li.append(make("b", title), ...more); steps.append(li); };
    const first = make("p", "Signing in is free, with Google, email or a wallet. vAPI first confirms that you are a person, and that can take a while. ");
    if (t.pool) first.append(outside("Open the task on vAPI", t.pool));
    step("Open the task on vAPI and sign in.", first);
    step("Submit there with this invite code and this approval number.", make("p", "The invite code. Enter it where vAPI asks for it:", { className: "note" }), code(t.code ?? ""),
      make("p", "The approval number. Write it into the note of your claim:", { className: "note" }), code(t.number ?? ""));
    step("We check the number and pay.", make("p", `${t.reward ? `You get ${usdc(t.reward)} USDC` : "You get the reward"} from the contract to the wallet of your vAPI account. Then this page says “Paid”.`));
    return [big("Approved. Collect your reward."), steps,
      make("p", t.collect ? `Submit on vAPI before ${when(t.collect)}. After that the pool takes no claims.` : "We cannot read the last day from vAPI right now. It is shown on the page of the task on vAPI; submit soon.", { className: "warning" }),
      make("p", "The invite code works for one person. Do not share it. vAPI never needs the link of this page.", { className: "note" })];
  },
  paid: (t) => {
    const out = [big("Paid."), make("p", `The reward of approval ${t.number ?? ""} was sent to the wallet of your vAPI account.`)];
    if (PAYMENT.test(t.payment ?? "")) { const p = make("p"); p.append(outside("See the payment on Base", t.payment)); out.push(p); }
    out.push(make("p", "Thank you for teaching Langrad.", { className: "note" }));
    return out;
  },
  rejected: (t) => [big("Not approved."), make("p", "We read your work and could not approve it. The reason:"), make("p", t.reason ?? "", { className: "warning" }),
    make("p", "Your examples and your note were erased and are not used. Nothing is paid for this work.", { className: "note" })],
};

const show = (...all) => $("#state").replaceChildren(...all);

const read = async () => {
  clearTimeout(timer);
  const hash = location.hash.slice(1);
  listed($("#mine"), $("#tickets"));
  if (!hash) return show(make("p", tickets().length ? "Choose one of your tickets below." : "Open the link you got when you sent your work. This browser remembers no ticket.", { className: "note" }));
  if (!TICKET.test(hash)) return show(make("p", "This link is not complete. A ticket link ends with 43 letters and digits after the #.", { className: "wrong" }));
  let got;
  try { got = await ask("/ticket", { code: hash }); }
  catch { return show(make("p", navigator.onLine ? "The server could not be reached. Your ticket is not lost: try again in a minute." : "You are offline. Your ticket is not lost: open this link again when you have a connection.", { className: "wrong" }), make("button", "Look again", { type: "button", onclick: read })); }
  if (got.status === 404) return show(make("p", got.said.why ?? "There is no such ticket.", { className: "wrong" }));
  const draw = drawn[got.said.state];
  if (!got.ok || !draw) return show(make("p", got.said.why ?? `The server did not answer properly (${got.status}). Your ticket is not lost: try again in a minute.`, { className: "wrong" }), make("button", "Look again", { type: "button", onclick: read }));
  const t = got.said;
  if (!tickets().some((x) => x.code === hash)) { remember({ code: hash, task: t.task, at: t.sent }); listed($("#mine"), $("#tickets")); }
  show(make("p", `${t.task ?? "Your work"} · sent on ${day(t.sent)}`, { className: "note" }), ...draw(t));
  // While an answer or the payment is still to come, the page looks again.
  if (t.state === "waiting" || t.state === "approved") timer = setTimeout(() => (document.hidden ? addEventListener("visibilitychange", read, { once: true }) : read()), 60_000);
};

addEventListener("hashchange", read);
read();

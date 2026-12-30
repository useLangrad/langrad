// Minutes on a rented graphics card, paid with GRAD on langrad.com/gpu. The
// customer's wallet pays the contract Orders, like for a model made to order.
// Then a machine is rented that teaches an open model the customer's examples
// and answers their questions with it until the minutes are over
// (apps/builder/session.py). The customer never gets onto the machine: only
// examples and questions go there, and only this server talks to it.
import small from "../../../fixtures/qwen3-0.6b.json" with { type: "json" };
import large from "../../builder/models/qwen3-1.7b.json" with { type: "json" };
import { CHAIN, KEEP, ORDERS, QUOTE, TOKEN, WAIT } from "../../../site/own-model/order.js";
import { EXAMPLES, LONGEST, MODELS, OPEN, QUESTIONS, amount, check } from "../../../site/gpu/rent.js";
import { BARRED, barred } from "../../../site/try/limit.js";
import { A_DAY, node, onChain, paidInFull } from "./order.js";

const MANIFESTS = { [small.name]: small, [large.name]: large };
const WALLET = /^0x[0-9a-fA-F]{40}$/, ID = /^0x[0-9a-f]{64}$/;
const minute = 60_000, TURNS = 6, PART = 7_500_000;
/// Machines for rentals at the same time. More rentals wait for a free one.
export const AT_ONCE = 2;
/// Minutes after the paid ones in which the machine may still hand in the file.
export const GRACE = 10;

const json = (status, body) => Response.json(body, { status, headers: { "cache-control": "no-store" } });
const own = (request) => request.headers.get("origin") === new URL(request.url).origin;
const read = async (request, most) => {
  const raw = await request.text();
  if (raw.length > most) return { status: 413 };
  try { return { body: JSON.parse(raw) }; } catch { return { body: undefined }; }
};
const random = () => [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha256 = async (text) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)))].map((b) => b.toString(16).padStart(2, "0")).join("");

export const rented = (order) => order?.kind === "gpu";

/// Checks a rental and names its price. Nothing is kept by this.
export const price = async (request, open = OPEN) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { status, body } = await read(request, EXAMPLES.bytes * 2);
  if (status) return json(status, { why: "This is too long." });
  const result = check(body);
  return result.wrong ? json(400, result) : json(200, { price: result.price, examples: result.order.examples.length, open });
};

/// Keeps a checked rental with its price, and says how to pay it. Nothing is
/// paid by this; the customer's own wallet pays the contract.
export const rent = async (request, kept, who, now = Date.now(), open = OPEN) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  if (!open || !kept) return json(503, { why: "Renting a graphics card is not open yet." });
  const { status, body } = await read(request, EXAMPLES.bytes * 2);
  if (status) return json(status, { why: "This is too long." });
  const result = check(body);
  if (result.wrong) return json(400, result);
  const wallet = typeof body.wallet === "string" ? body.wallet : "";
  if (!WALLET.test(wallet)) return json(400, { why: "Connect a wallet first." });
  const id = "0x" + random(), key = random(), seconds = Math.floor(now / 1000), owed = amount(result.order.minutes);
  const made = { id, key, wallet: wallet.toLowerCase(), pay: "grad", amount: owed, expiry: seconds + QUOTE, created: seconds, ...result.order };
  const day = new Date(now).toISOString().slice(0, 10);
  if ((await kept.save(made, who, day, A_DAY)) !== "ok") return json(429, { why: "That is enough for today. Pay or leave what you started, and come back tomorrow." });
  return json(200, { id, key, pay: "grad", amount: owed, expiry: made.expiry, chain: CHAIN, orders: ORDERS, token: TOKEN, wait: WAIT });
};

/// What of a rental its customer sees: neither the machine nor its secret.
export const shown = (work, answers = 0) => work && {
  step: work.step === "broken" ? "starting" : work.step, at: work.at, opened: work.opened ?? null, ends: work.ends ?? null,
  card: typeof (work.card ?? work.machine?.gpu) === "string" ? (work.card ?? work.machine.gpu).slice(0, 60) : null, report: work.report ?? null, file: work.file ?? null, short: work.short ?? false, answers,
};

/// The customer's rental by its number and key, or nothing.
const theirs = async (kept, body) => {
  const id = typeof body?.id === "string" ? body.id : "";
  const made = ID.test(id) && kept ? await kept.find(id) : null;
  return made && rented(made) && made.key && body.key === made.key ? made : null;
};

/// One rental and what the contract says about it, for whoever has its key.
export const look = async (request, kept, ask = node, now = Date.now()) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { body } = await read(request, 4000);
  const made = await theirs(kept, body);
  if (!made) return json(404, { why: "This browser has no key for this rental. Use “Find my rentals” with your wallet." });
  let chain;
  try { chain = await onChain(ask, made.wallet, made.id); } catch { return json(502, { why: "The chain could not be asked. Try again in a minute." }); }
  const enough = chain.state !== "none" && BigInt(chain.paid) >= BigInt(made.amount) && chain.inToken;
  // Whoever paid late is not forgotten: the machine is rented when they look.
  if (chain.state === "paid" && enough) await kept.start(made.id, now);
  const { name, model, minutes, amount: owed, expiry } = made;
  return json(200, {
    order: { id: made.id, name, model, minutes, amount: owed, expiry, examples: made.examples?.length ?? made.taught ?? 0 },
    state: chain.state, enough, paidAt: chain.at, now, work: shown(await kept.work(made.id), await kept.talked(made.id)),
  });
};

/// A question for the model on the rented card. The answer is fetched with
/// `heard`, because the machine comes for the question itself.
export const ask = async (request, kept, now = Date.now()) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { status, body } = await read(request, 60_000);
  if (status) return json(status, { why: "This is too long." });
  const made = await theirs(kept, body);
  if (!made) return json(404, { why: "There is no such rental." });
  const text = (v) => (typeof v === "string" ? v.trim() : ""), question = text(body.question);
  if (!question || question.length > LONGEST) return json(400, { why: `Write a question of up to ${LONGEST} characters.` });
  if (barred(question)) return json(400, { why: BARRED });
  const work = await kept.work(made.id);
  if (work?.step !== "open" || now >= work.ends) return json(409, { why: work?.step === "over" || work?.step === "open" ? "The minutes of this rental are over." : "The model is not ready yet." });
  const before = (Array.isArray(body.turns) ? body.turns : []).slice(-TURNS)
    .map((t) => (Array.isArray(t) ? t.map(text) : [])).filter(([q, a]) => q && a)
    .flatMap(([q, a]) => [{ role: "user", content: q.slice(0, LONGEST) }, { role: "assistant", content: a.slice(0, 4000) }]);
  const n = await kept.asked(made.id, JSON.stringify([...before, { role: "user", content: question }]), QUESTIONS, now);
  if (n === -1) return json(429, { why: "The model is still answering your last question." });
  if (!n) return json(429, { why: `The ${QUESTIONS} questions of this rental are used up.` });
  return json(200, { n, left: Math.max(0, Math.floor((work.ends - now) / 1000)) });
};

/// The answer to a question, or nothing while the machine is still writing.
export const heard = async (request, kept) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (!own(request)) return json(403, { why: "Only for this website" });
  const { body } = await read(request, 4000);
  const made = await theirs(kept, body);
  if (!made || !Number.isInteger(body.n)) return json(404, { why: "There is no such question." });
  const said = await kept.heard(made.id, body.n);
  if (said === undefined) return json(404, { why: "There is no such question." });
  return json(200, { answer: said });
};

/// The file of the taught model as a download, for whoever has the key. A
/// form on the page asks for it, so that the key is in no address.
export const file = async (request, kept, files, ask_ = node) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  const form = await request.formData().catch(() => undefined);
  const made = await theirs(kept, { id: String(form?.get("id") ?? ""), key: String(form?.get("key") ?? "") });
  if (!made) return json(404, { why: "There is no such rental." });
  const work = await kept.work(made.id);
  if (!work?.file) return json(404, { why: "There is no file for this rental." });
  const chain = await onChain(ask_, made.wallet, made.id).catch(() => undefined);
  if (!chain) return json(502, { why: "The chain could not be asked. Try again in a minute." });
  if (chain.state === "refunded") return json(410, { why: "This rental was paid back." });
  const body = await files.getByName(made.id).stream();
  if (!body) return json(410, { why: "The file is no longer kept." });
  return new Response(body, { headers: {
    "content-type": "application/zip", "content-length": String(work.file.size), "cache-control": "no-store",
    "content-disposition": `attachment; filename="${made.name}.zip"`, "x-content-type-options": "nosniff",
  } });
};

/// What the machine needs to know. Nothing about who pays.
export const job = (order) => {
  const m = MODELS.find((x) => x.id === order.model);
  return {
    kind: "gpu", name: order.name, model: m.id, minutes: order.minutes, lessons: order.examples ?? [],
    // A model of Ollama is fetched there by this name; the others come with Langrad, by their list of files.
    ollama: m.ollama ?? null, bits: m.bits ?? null, manifest: MANIFESTS[m.id] ?? null,
    about: (order.instructions || `You are ${order.name}, a helpful assistant. Say so when you do not know something.`).replaceAll('"""', "'''"),
  };
};

/// Ends a rental whose minutes were used: what was sent there is erased, and
/// a mark is kept that the contract takes when the rental is handed over.
export const close = async (kept, order, work, now, more = {}) => {
  const answers = await kept.talked(order.id);
  // Ended much before its time: the owner sees it and can pay back.
  const short = !!work.ends && now < work.ends - 2 * minute;
  await kept.change(order.id, { step: "over", at: now, machine: null, short, proof: await sha256(`${order.id} ${order.minutes} ${answers}`), ...more });
  await kept.forget(order.id);
};

/// What the machine of a rental may ask for. `machine` in build.js has
/// checked its secret already.
export const session = async (request, path, { id, order, work, kept, files, program, chain = node, now }) => {
  if (path === "program" && request.method === "GET") return new Response(program, { headers: { "content-type": "text/x-python", "cache-control": "no-store" } });
  if (path === "job" && request.method === "GET") return json(200, job(order));
  if (path === "part" && request.method === "PUT") {
    const n = Number(request.headers.get("x-part") ?? NaN), bytes = new Uint8Array(await request.arrayBuffer());
    if (!Number.isInteger(n) || n < 0 || n > 300 || !bytes.length || bytes.length > PART) return json(400, { why: "This is not a part of a file." });
    await files.getByName(id).put(n, bytes);
    return json(200, { n });
  }
  const raw = await request.text();
  let body;
  try { body = raw.length < 200_000 ? JSON.parse(raw) : null; } catch {}
  if (request.method !== "POST" || !body) return json(400, { why: "This cannot be read." });
  const left = () => (work.ends ? Math.max(0, Math.floor((work.ends - now) / 1000)) : order.minutes * 60);
  if (path === "next") {
    if (work.step !== "open") return json(409, { why: "The rental is not open." });
    const q = left() ? await kept.next(id) : null;
    return json(200, { left: left(), question: q && { n: q.n, messages: JSON.parse(q.question) } });
  }
  if (path === "said") {
    if (!Number.isInteger(body.n) || typeof body.answer !== "string") return json(400, { why: "This is not an answer." });
    await kept.said(id, body.n, body.answer.slice(0, 8000) || "(The model gave no answer.)");
    return json(200, { ok: true });
  }
  if (path !== "step") return json(404, { why: "Not found" });
  // The paid minutes begin when the model is there, not while the machine installs.
  const begun = work.opened ? {} : { opened: now, ends: now + order.minutes * minute, machine: { ...work.machine, until: now + (order.minutes + GRACE + 2) * minute } };
  if (["training", "loading"].includes(body.step)) {
    // Paid back while the machine started: its minutes do not begin.
    if (!work.opened && !paidInFull(order, await onChain(chain, order.wallet, id).catch(() => ({ state: "paid", paid: order.amount, inToken: true })))) return json(403, { why: "This rental is not paid." });
    await kept.change(id, { step: body.step, at: now, ...begun });
    return json(200, { ok: true, left: begun.ends ? order.minutes * 60 : left() });
  }
  if (body.step === "open") {
    const r = body.report ?? {};
    const report = { trained: r.trained === true, examples: Number(r.examples) || 0, why: typeof r.why === "string" ? r.why.slice(0, 200) : "", device: typeof r.device === "string" ? r.device.slice(0, 60) : "",
      general: r.general && [r.general.before, r.general.after, r.general.total].every(Number.isInteger) ? { before: r.general.before, after: r.general.after, total: r.general.total } : null };
    await kept.change(id, { step: "open", at: now, report, ...begun });
    return json(200, { ok: true, left: begun.ends ? order.minutes * 60 : left() });
  }
  if (body.step === "file") {
    if (!/^[0-9a-f]{64}$/.test(body.sha256 ?? "")) return json(400, { why: "This report is not complete." });
    const size = await files.getByName(id).finish(body.parts, now + KEEP * 86_400_000);
    if (size !== body.size) return json(409, { why: `The file has ${size} bytes and not ${body.size}.` });
    await kept.change(id, { file: { size, sha256: body.sha256, until: Math.floor(now / 1000) + KEEP * 86400 } });
    return json(200, { ok: true });
  }
  if (body.step === "over") {
    if (!work.opened) return json(409, { why: "The rental was never open." });
    await close(kept, order, work, now, { machine: work.machine });
    return json(200, { ok: true });
  }
  if (body.step === "broken") {
    await kept.change(id, { step: "broken", why: String(body.why ?? "").slice(0, 400), at: now });
    return json(200, { ok: true });
  }
  return json(400, { why: "This is not a step." });
};

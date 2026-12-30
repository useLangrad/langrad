// Takes each paid order from its payment to the finished file, one step at a
// time. A timer calls `tick` every minute. It writes the examples, rents a
// machine that does the rest by itself (apps/builder/job.py), and ends it.
import base from "../../builder/models/qwen3-1.7b.json" with { type: "json" };
import { BATCHES, VERDICT, ask, job, judge, passes, read, testsOf } from "../../builder/recipe.mjs";
import { KEEP } from "../../../site/own-model/order.js";
import { SETUP } from "../../../site/gpu/rent.js";
import { AT_ONCE, GRACE, close, rented, session } from "./gpu.js";
import { cost } from "./limits.js";
import { onChain } from "./order.js";
import { MINUTES } from "./runpod.js";

export const MODEL = "@cf/qwen/qwen3.8-27b";
export const MACHINES_A_DAY = 12;
const FEWEST = 60, TRIES = 2, JUDGED = 6, PART = 7_500_000;
/// Neurons set aside for one batch of examples, and for one judged answer
/// Batches in one minute. All at once would set aside more than a day has.
const ROUND = 7;
const BATCH = 850, JUDGE = 100;
const MANIFESTS = { [base.name]: base };
const minute = 60_000;

const json = (status, body) => Response.json(body, { status, headers: { "cache-control": "no-store" } });
const random = () => [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, "0")).join("");
const today = (now) => new Date(now).toISOString().slice(0, 10);

/// Asks the larger model: through the gateway when there is a key for it, or
/// at Cloudflare within what is free on the account in a day.
const larger = async ({ ai, budget, writer }, day, aside, messages, most, more = {}) => {
  if (writer) try { return await writer({ messages, max_tokens: most, ...more }); } catch (e) { console.error("gateway", String(e).slice(0, 200)); }
  if ((await budget.take(day, "orders", aside, { limit: 1e9, top: 9500 })) !== "ok") throw new Error("today's answers of the larger model are used up");
  let used = 0;
  try {
    const said = await ai.run(MODEL, { messages, max_tokens: most, ...more, chat_template_kwargs: { enable_thinking: false } });
    used = said?.usage ? cost(said.usage) : aside;
    const text = said?.choices?.[0]?.message?.content;
    if (typeof text !== "string") throw new Error("the larger model gave no text");
    return text;
  } finally { await budget.giveBack(day, "orders", aside - used); }
};

export const enough = (made, chain) =>
  chain.state === "paid" && BigInt(chain.paid) >= BigInt(made.amount) && chain.inToken === (made.pay === "grad");

const write = async (order, work, all) => {
  const { kept, now } = all;
  const batches = work.batches ?? {};
  const missing = [...Array(BATCHES).keys()].filter((n) => batches[n] === undefined).slice(0, ROUND);
  const wrote = await Promise.allSettled(missing.map((n) => larger(all, today(now), BATCH, ask(order, n), 2600)));
  wrote.forEach((w, i) => { if (w.status === "fulfilled") batches[missing[i]] = read(w.value); });
  const failed = wrote.find((w) => w.status === "rejected");
  console.log("order", order.id.slice(0, 10), "wrote", wrote.length, "batches, usable examples:", wrote.map((w) => (w.status === "fulfilled" ? read(w.value).length : "failed")).join(" "), failed ? String(failed.reason?.message).slice(0, 200) : "");
  if (failed) return kept.change(order.id, { batches, why: String(failed.reason?.message).slice(0, 200), lease: now + 10 * minute });
  if (Object.keys(batches).length < BATCHES) return kept.change(order.id, { batches, why: null, lease: 0 });
  const seen = new Set(), examples = Object.values(batches).flat().filter((x) => !seen.has(x.question) && seen.add(x.question));
  if (examples.length < FEWEST) {
    const written = (work.written ?? 0) + 1;
    return kept.change(order.id, written < 3 ? { batches: {}, written, lease: 0 } : { step: "failed", why: "too few usable examples", at: now, lease: 0 });
  }
  return kept.change(order.id, { step: "waiting", examples, batches: null, why: null, at: now, lease: 0 });
};

const rent = async (order, { kept, runpod, server, now }) => {
  if ((await kept.rentedToday(today(now))) >= MACHINES_A_DAY) return kept.change(order.id, { why: "enough machines for today", lease: now + 30 * minute });
  const [offer] = await runpod.offers();
  if (!offer) return kept.change(order.id, { why: "no graphics card is free", lease: now + 5 * minute });
  // A rental runs for its paid minutes and the time to set the machine up.
  const most = rented(order) ? order.minutes + SETUP + GRACE : MINUTES;
  const secret = random(), machine = { name: `langrad-order-${secret.slice(0, 12)}`, secret: secret.slice(12), since: now, until: now + (most + 5) * minute, gpu: offer.name, price: offer.price };
  // Kept before renting, so that the machine is found even if the answer is lost.
  await kept.rented(order.id, today(now), { step: "starting", machine, card: offer.name, judged: 0, why: null, at: now, lease: 0 });
  try {
    await kept.machineId(order.id, machine.name, await runpod.rent(machine.name, offer, server, `${order.id}.${machine.secret}`, now, most));
  } catch (e) {
    // Refused with a clear no: nothing was rented. Otherwise nobody knows, and `watch` looks for the name.
    const no = e.status >= 400 && e.status < 500;
    await kept.change(order.id, no ? { step: "waiting", machine: null, why: String(e.message).slice(0, 200), lease: now + 10 * minute } : { why: String(e.message).slice(0, 200) });
  }
};

const watch = async (order, work, { kept, runpod, now }) => {
  const m = work.machine, over = ["ready", "failed", "broken", "over"].includes(work.step);
  // A machine whose number was never heard is found by its name.
  const gone = m.id ? !(await runpod.there(m.id)) : now - m.since > 3 * minute;
  // A rental whose machine is not set up in time gets another one.
  const slow = rented(order) && !work.opened && now - m.since > (SETUP + 5) * minute;
  if (!over && !gone && !slow && now < m.until) return;
  await runpod.end(m);
  if (["ready", "failed", "over"].includes(work.step)) return kept.change(order.id, { machine: null });
  // A rental whose minutes had begun is over, also when its machine broke.
  if (rented(order) && work.opened) return close(kept, order, work, now);
  const tries = (work.tries ?? 0) + 1;
  await kept.change(order.id, { machine: null, tries, step: tries < TRIES ? "waiting" : "failed", why: work.why ?? "the machine ended before the work was done", at: now });
  if (rented(order) && tries >= TRIES) await kept.forget(order.id);
};

/// One round. Whatever goes wrong with one order leaves the others alone.
export const tick = async (all) => {
  const { kept, chain, now, runpod } = all;
  for (const order of await kept.unseen(Math.floor(now / 1000), Math.floor(now / minute))) {
    const paid = await onChain(chain, order.wallet, order.id).catch(() => null);
    if (paid && enough(order, paid)) await kept.start(order.id, now);
  }
  const open = await kept.open();
  for (const { order, work } of open) console.log("order", order.id.slice(0, 10), work.step, "tries", work.tries ?? 0, "batches", Object.keys(work.batches ?? {}).length, "waits", Math.max(0, Math.round(((work.lease ?? 0) - now) / 1000)), "s", work.why ?? "");
  // Rentals have their own machines, so that they never hold up an ordered model.
  let busy = open.some(({ order, work }) => work.machine && !rented(order)), lent = open.filter(({ order, work }) => work.machine && rented(order)).length;
  for (const { order, work } of open) {
    try {
      if (work.machine) { if (runpod) await watch(order, work, all); continue; }
      if (work.step !== "queued" && work.step !== "waiting") continue;
      if (!(await kept.claim(order.id, now, now + 6 * minute))) continue;
      // A rental brings its own examples: nothing is written for it.
      if (work.step === "queued" && rented(order)) { await kept.change(order.id, { step: "waiting", at: now, lease: 0 }); continue; }
      if (work.step === "queued") { await write(order, work, all); continue; }
      if (!runpod || (rented(order) ? lent >= AT_ONCE : busy)) { await kept.change(order.id, { lease: 0 }); continue; }
      // Paid back meanwhile: no machine for it.
      const paid = await onChain(chain, order.wallet, order.id);
      if (!enough(order, paid)) { await kept.change(order.id, paid.state === "refunded" ? { step: "failed", why: "paid back", lease: 0 } : { lease: 0 }); continue; }
      if (rented(order)) lent++; else busy = true;
      await rent(order, all);
    } catch (e) {
      // The reason is kept for the owner's page, and the next try comes soon.
      console.error("order", order.id.slice(0, 10), String(e).slice(0, 300));
      await Promise.resolve(kept.change(order.id, { why: String(e.message ?? e).slice(0, 200), lease: now + 2 * minute })).catch(() => {});
    }
  }
};

/// What the machine of an order may ask for, with the secret made for it.
export const machine = async (request, { kept, files, ai, budget, writer, program, session: lent, chain, now = Date.now() }) => {
  const path = new URL(request.url).pathname.slice("/api/builder/".length);
  const [id, secret] = (request.headers.get("x-langrad-job") ?? "").split(".");
  const work = /^0x[0-9a-f]{64}$/.test(id ?? "") ? await kept.work(id) : null;
  const m = work?.machine;
  if (!m || !secret || secret !== m.secret || now > m.until || ["ready", "failed", "over"].includes(work.step)) return json(403, { why: "This is not the machine of an open order." });
  const order = await kept.find(id);
  if (rented(order)) return session(request, path, { id, order, work, kept, files, program: lent, chain, now });
  if (path === "program" && request.method === "GET") return new Response(program, { headers: { "content-type": "text/x-python", "cache-control": "no-store" } });
  if (path === "job" && request.method === "GET") {
    const j = job(order, work.examples);
    return json(200, { ...j, manifest: MANIFESTS[j.model] });
  }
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
  if (path === "judge") {
    const tests = testsOf(work.examples), given = body.answers;
    if (!Array.isArray(given) || given.length !== tests.length || (work.judged ?? 0) >= JUDGED) return json(400, { why: "These are not the answers." });
    let verdicts;
    try { verdicts = await Promise.all(tests.map((t, n) => larger({ ai, budget, writer }, today(now), JUDGE, judge(order, t, String(given[n])), VERDICT.most, { temperature: VERDICT.temperature }))); }
    catch (e) { return json(503, { why: String(e.message).slice(0, 200) }); }
    await kept.change(id, { judged: (work.judged ?? 0) + 1 });
    return json(200, { good: verdicts.filter(passes).length });
  }
  if (path === "step") {
    const seconds = Math.floor(now / 1000);
    if (["training", "testing", "sending"].includes(body.step)) await kept.change(id, { step: body.step, at: now });
    else if (body.step === "broken") await kept.change(id, { step: "broken", why: String(body.why ?? "").slice(0, 400), at: now });
    else if (body.step === "failed") await kept.change(id, { step: "failed", report: body.report ?? null, why: "it did not pass its test", at: now });
    else if (body.step === "ready") {
      if (body.report?.passed !== true || !/^[0-9a-f]{64}$/.test(body.sha256 ?? "")) return json(400, { why: "This report is not complete." });
      const size = await files.getByName(id).finish(body.parts, now + KEEP * 86_400_000);
      if (size !== body.size) return json(409, { why: `The file has ${size} bytes and not ${body.size}.` });
      await kept.change(id, { step: "ready", report: body.report, file: { size, sha256: body.sha256, until: seconds + KEEP * 86400 }, examples: null, at: now });
    } else return json(400, { why: "This is not a step." });
    return json(200, { ok: true });
  }
  return json(404, { why: "Not found" });
};

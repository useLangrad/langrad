// Answers for a paid order on langrad.com/own-model, from the larger model
// behind the gateway with the instructions of the order. The page says that
// these answers come from a server and not from the file to download.
import { SIZES } from "../../../site/own-model/order.js";
import { BARRED, barred } from "../../../site/try/limit.js";
import { about } from "../../builder/recipe.mjs";
import { onChain, paidInFull } from "./order.js";

const LONGEST = 2000, TURNS = 6, MOST = 700;
const json = (status, body) => Response.json(body, { status, headers: { "cache-control": "no-store" } });

export const online = async (request, kept, writer, ask) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (request.headers.get("origin") !== new URL(request.url).origin) return json(403, { why: "Only for this website" });
  if (!writer) return json(503, { why: "Online answers are not open." });
  const raw = await request.text();
  let body;
  try { body = raw.length < 60_000 ? JSON.parse(raw) : null; } catch {}
  const text = (v) => (typeof v === "string" ? v.trim() : ""), question = text(body?.question), id = text(body?.id);
  const made = /^0x[0-9a-f]{64}$/.test(id) ? await kept.find(id) : null;
  if (!made?.key || made.key !== body.key) return json(404, { why: "There is no such order." });
  if (!question || question.length > LONGEST) return json(400, { why: `Write a question of up to ${LONGEST} characters.` });
  if (barred(question)) return json(400, { why: BARRED });
  const chain = await onChain(ask, made.wallet, id).catch(() => null);
  if (!chain) return json(502, { why: "The chain could not be asked. Try again in a minute." });
  if (chain.state === "refunded") return json(410, { why: "This order was paid back." });
  if (!paidInFull(made, chain)) return json(402, { why: "This order is not paid." });
  const most = SIZES.find((s) => s.id === made.size)?.online ?? 0;
  // Counted before asking, so that many questions at once do not pass the limit.
  const used = await kept.use(id, most);
  if (!used) return json(429, { why: `The ${most} online answers of this order are used up. The model you downloaded has no limit.` });
  const before = (Array.isArray(body.turns) ? body.turns : []).slice(-TURNS)
    .map((t) => (Array.isArray(t) ? t.map(text) : [])).filter(([q, a]) => q && a)
    .flatMap(([q, a]) => [{ role: "user", content: q.slice(0, LONGEST) }, { role: "assistant", content: a.slice(0, 4000) }]);
  const system = `${about(made)}\nIf somebody asks which model you are: you run online on DeepSeek V3.2, an open model, with instructions made for this order. Never deny that. Say so when you do not know something.`;
  try {
    const answer = await writer({ messages: [{ role: "system", content: system }, ...before, { role: "user", content: question }], max_tokens: MOST, temperature: 0.3 });
    return json(200, { answer, left: most - used });
  } catch (e) {
    console.error("online", String(e).slice(0, 200));
    await kept.unuse(id);
    return json(502, { why: "The model does not answer right now. This one was not counted." });
  }
};

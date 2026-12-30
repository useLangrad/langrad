import { OPEN, check } from "../../../site/own-model/order.js";

const json = (status, body) =>
  Response.json(body, { status, headers: { "cache-control": "no-store" } });

/// Checks an order from langrad.com/own-model and names its price. The price
/// is decided here and never taken from the page. Nothing is kept: orders are
/// stored only once payment is open.
export const order = async (request) => {
  if (request.method !== "POST") return json(405, { why: "Only POST" });
  if (request.headers.get("origin") !== new URL(request.url).origin) return json(403, { why: "Only for this website" });
  const raw = await request.text();
  if (raw.length > 4000) return json(413, { why: "This is too long." });
  let body;
  try { body = JSON.parse(raw); } catch {}
  const result = check(body);
  return result.wrong ? json(400, result) : json(200, { ...result, open: OPEN });
};

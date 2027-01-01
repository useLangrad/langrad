// The API of the New Year offer. A wallet that holds GRAD signs a text and
// gets one key. The key calls text, image and video models through the AI
// Gateway of Vercel, until its time or its dollars are used up.
import { KINDS, dayOf, keyText } from "../../../site/newyear/offer.js";
import { signer, standing } from "../../answers/src/grad.js";
import { imageCost, shortest, textPrice, textReal, textWorst, videoCost } from "./cost.js";

const GATEWAY = "https://ai-gateway.vercel.sh";
const WALLET = /^0x[0-9a-fA-F]{40}$/;
const HOLD_AGAIN = 6 * 3_600_000; // how often a key's wallet is looked at again
const MOST_OUT = 16_000, USUAL_OUT = 4_096, MOST_BODY = 6_000_000;

const CORS = { "access-control-allow-origin": "*", "access-control-allow-headers": "authorization, content-type", "access-control-allow-methods": "GET, POST, OPTIONS", "access-control-max-age": "86400" };
const json = (status, body) => Response.json(body, { status, headers: { "cache-control": "no-store", ...CORS } });
const no = (status, message, type = "invalid_request_error") => json(status, { error: { message, type } });
const hex = (bytes) => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha = async (text) => hex(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));

/// The settings of the offer, from the Worker's variables.
export const settings = (env) => {
  const start = Date.parse(env.OFFER_START ?? ""), hours = Number(env.OFFER_HOURS ?? 48);
  return {
    start, end: start + hours * 3_600_000, days: Number(env.KEY_DAYS ?? 30),
    key: Number(env.KEY_DOLLARS ?? 0), day: Number(env.DAY_DOLLARS ?? 0), all: Number(env.ALL_DOLLARS ?? 0),
    call: Number(env.CALL_DOLLARS ?? 2), minute: Number(env.MINUTE_CALLS ?? 20), most: Number(env.MOST_KEYS ?? 0),
    hold: Number(env.HOLD_GRAD ?? 0), // GRAD a wallet must hold; 0 means any wallet
  };
};

let list = { at: 0, models: new Map() };
/// The models of the gateway that a key can call, read again every hour.
export const catalogue = async (get, now) => {
  if (now - list.at < 3_600_000 && list.models.size) return list.models;
  const r = await get(`${GATEWAY}/v1/models`, { signal: AbortSignal.timeout(20_000) });
  const all = (await r.json()).data;
  if (!Array.isArray(all) || !all.length) throw new Error("the gateway named no models");
  list = { at: now, models: new Map(all.filter((m) => KINDS[m.type]).map((m) => [m.id, m])) };
  return list.models;
};

const WHY = {
  "no key": [401, "This key is not known. Create one at https://langrad.com/newyear/."],
  ended: [403, "The month of this key is over."],
  minute: [429, "Too many calls in one minute. Wait a moment."],
  key: [402, "This key has used its dollars, or this call would go over them."],
  day: [429, "The offer has used its dollars for today. Come back tomorrow."],
  all: [402, "The offer has used all its dollars."],
};

/// Answers one request. `d` holds: book (the keys), key (of the gateway),
/// chain (asks Robinhood Chain), get (fetch), now, s (settings) and later(promise).
export const api = async (request, d) => {
  const url = new URL(request.url), path = url.pathname.replace(/^\/api\/open/, "") || "/", m = request.method;
  if (m === "OPTIONS") return new Response(null, { status: 204, headers: CORS });
  const { book, s, now } = d, open = now >= s.start && now < s.end;

  if (m === "GET" && path === "/offer") {
    return json(200, { start: s.start || null, end: s.end || null, now, open, level: s.hold, days: s.days, dollars: s.key, keys: await book.count(), most: s.most });
  }
  if (m === "GET" && path === "/v1/models") {
    const models = await catalogue(d.get, now);
    return json(200, { object: "list", data: [...models.values()].map(({ id, name, type, owned_by, description, context_window, max_tokens, pricing, modalities, video_capabilities }) => ({ id, object: "model", name, type, owned_by, description, context_window, max_tokens, pricing, modalities, video_capabilities })) });
  }

  if (m === "POST" && path === "/keys") {
    const body = await request.json().catch(() => null);
    const wallet = typeof body?.wallet === "string" && WALLET.test(body.wallet) ? body.wallet.toLowerCase() : "";
    const today = dayOf(now), day = body?.day === today || body?.day === dayOf(now - 86_400_000) ? body.day : "";
    if (!wallet || !day || signer(keyText(wallet, day), body.signature) !== wallet) return no(401, "The wallet did not sign the text of today.");
    const has = await book.ofWallet(wallet);
    if (!has && !open) return no(403, now < s.start ? "The offer has not started yet." : "The offer is over. New keys are no longer made.");
    if (s.hold > 0) {
      const stand = await standing(d.chain, wallet).catch(() => null);
      if (!stand) return no(503, "The chain did not answer. Try again in a moment.", "chain_error");
      if (stand.held < s.hold) return no(403, `This wallet holds ${stand.held.toLocaleString("en-US")} GRAD. The offer is for wallets that hold ${s.hold.toLocaleString("en-US")} or more.`);
    }
    const secret = "lg_" + btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(30)))).replace(/\+/g, "-").replace(/\//g, "_");
    const made = await book.make(wallet, await sha(secret), secret.slice(-4), now, now + s.days * 86_400_000, s.most);
    if (made.full) return no(403, "All keys of the offer are taken.");
    return json(200, { key: secret, until: made.until, again: made.again, dollars: s.key });
  }

  const bearer = /^Bearer (lg_[A-Za-z0-9_-]{20,60})$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!bearer) return no(401, "Send your key as: Authorization: Bearer lg_…", "authentication_error");
  const hash = await sha(bearer), mine = await book.find(hash);
  if (!mine) return no(...WHY["no key"], "authentication_error");

  if (m === "GET" && path === "/keys/me") {
    return json(200, { wallet: mine.wallet, tail: mine.tail, made: mine.made, until: mine.until, spent: Math.round(mine.spent * 10_000) / 10_000, dollars: s.key, calls: mine.calls });
  }
  if (mine.until <= now) return no(...WHY.ended);
  // The offer is for holders: a wallet that moved its GRAD away loses the key until it holds them again.
  if (s.hold > 0 && now - mine.held > HOLD_AGAIN) {
    const stand = await standing(d.chain, mine.wallet).catch(() => null);
    if (stand && stand.held < s.hold) return no(403, `The wallet of this key no longer holds ${s.hold.toLocaleString("en-US")} GRAD.`);
    if (stand) await book.seen(hash, now);
  }

  const take = async (dollars) => {
    if (!(dollars > 0) || dollars > s.call) return no(400, `One call may cost at most $${s.call}. Ask for less: a shorter answer, a shorter video or a cheaper model.`);
    const said = await book.take(hash, dollars, now, { key: s.key, day: s.day, all: s.all, minute: s.minute });
    return said === "ok" ? null : no(...WHY[said]);
  };
  const gate = { authorization: `Bearer ${d.key}`, "content-type": "application/json" };
  const model = async (kind, id) => {
    const found = (await catalogue(d.get, now)).get(String(id ?? ""));
    return found?.type === kind ? found : null;
  };

  const videoId = /^\/v1\/videos\/([a-f0-9]{32})$/.exec(path)?.[1];
  if (m === "GET" && videoId) {
    const v = await book.videoGet(videoId, hash);
    if (!v) return no(404, "No such video.");
    const r = await d.get(`${GATEWAY}/v4/ai/video-model/status`, { method: "POST", headers: { ...gate, "ai-gateway-protocol-version": "0.0.1", "ai-video-model-specification-version": "4", "ai-model-id": JSON.parse(v.operation).model }, body: JSON.stringify({ operation: JSON.parse(v.operation).operation }), signal: AbortSignal.timeout(60_000) });
    const said = await r.json().catch(() => null);
    if (!r.ok || !said?.status) return no(502, "The video service did not answer. Ask again in a moment.", "upstream_error");
    if (said.status === "pending") return json(200, { id: videoId, status: "pending" });
    const first = await book.videoEnd(videoId);
    if (said.status !== "completed") { if (first) await book.settle(hash, v.dollars, 0, now); return json(200, { id: videoId, status: "failed", error: String(said.error ?? "The video was not made.").slice(0, 300) }); }
    const video = (said.videos ?? []).find((x) => x.type === "url" || x.type === "base64");
    return json(200, { id: videoId, status: "completed", ...(video?.type === "url" ? { url: video.url } : video ? { b64: video.data } : {}), media_type: video?.mediaType ?? "video/mp4", note: video?.type === "url" ? "Fetch the video soon: its address stops working after some minutes." : "The video is in b64, as base64. It is not kept: ask again and it may be gone." });
  }

  if (m !== "POST") return no(404, "Not found.");
  if (Number(request.headers.get("content-length") ?? 0) > MOST_BODY) return no(413, "The request is too large.");
  const text = await request.text();
  if (text.length > MOST_BODY) return no(413, "The request is too large.");
  let body; try { body = JSON.parse(text); } catch { return no(400, "The body is not JSON."); }
  if (!body || typeof body !== "object" || Array.isArray(body)) return no(400, "The body is not a JSON object.");

  if (path === "/v1/chat/completions") {
    const found = await model("language", body.model), price = textPrice(found);
    if (!found || !price) return no(404, "No text model with this name is in the offer. See GET /v1/models.");
    const most = Math.min(MOST_OUT, Math.max(1, Number(body.max_tokens ?? body.max_completion_tokens) || USUAL_OUT));
    const aside = textWorst(price, new TextEncoder().encode(text).length, most);
    const refused = await take(aside); if (refused) return refused;
    delete body.max_completion_tokens;
    const send = { ...body, max_tokens: most, ...(body.stream ? { stream_options: { include_usage: true } } : {}) };
    let r;
    try { r = await d.get(`${GATEWAY}/v1/chat/completions`, { method: "POST", headers: gate, body: JSON.stringify(send), signal: AbortSignal.timeout(300_000) }); }
    catch { await book.settle(hash, aside, 0, now); return no(502, "The model did not answer.", "upstream_error"); }
    if (!r.ok) { await book.settle(hash, aside, 0, now); return new Response(await r.text(), { status: r.status, headers: { "content-type": "application/json", ...CORS } }); }
    if (!body.stream) {
      const out = await r.json().catch(() => null);
      await book.settle(hash, aside, out?.usage ? textReal(price, out.usage) : aside, now);
      return json(200, out);
    }
    // A stream: the last lines name the usage. They are read as they pass, and the call is settled at the end.
    let tail = "";
    const read = new TextDecoder();
    const through = new TransformStream({
      transform(chunk, c) { tail = (tail + read.decode(chunk, { stream: true })).slice(-6000); c.enqueue(chunk); },
      flush() {
        const usage = [...tail.matchAll(/"usage":(\{[^{}]*(?:\{[^{}]*\}[^{}]*)*\})/g)].at(-1)?.[1];
        let u; try { u = usage ? JSON.parse(usage) : null; } catch { u = null; }
        d.later(book.settle(hash, aside, u ? textReal(price, u) : aside, now));
      },
    });
    return new Response(r.body.pipeThrough(through), { status: 200, headers: { "content-type": "text/event-stream", "cache-control": "no-store", ...CORS } });
  }

  if (path === "/v1/images/generations") {
    const found = await model("image", body.model);
    if (!found) return no(404, "No image model with this name is in the offer. See GET /v1/models.");
    if (typeof body.prompt !== "string" || !body.prompt.trim()) return no(400, "Write what the picture should show in \"prompt\".");
    const aside = imageCost(found), refused = await take(aside); if (refused) return refused;
    let r;
    try { r = await d.get(`${GATEWAY}/v1/images/generations`, { method: "POST", headers: gate, body: JSON.stringify({ ...body, n: 1, response_format: "b64_json" }), signal: AbortSignal.timeout(300_000) }); }
    catch { await book.settle(hash, aside, 0, now); return no(502, "The model did not answer.", "upstream_error"); }
    if (!r.ok) await book.settle(hash, aside, 0, now);
    return new Response(r.body, { status: r.status, headers: { "content-type": "application/json", "cache-control": "no-store", ...CORS } });
  }

  if (path === "/v1/videos") {
    const found = await model("video", body.model);
    if (!found) return no(404, "No video model with this name is in the offer. See GET /v1/models.");
    if (typeof body.prompt !== "string" || !body.prompt.trim()) return no(400, "Write what the video should show in \"prompt\".");
    const seconds = Number(body.duration) > 0 ? Math.min(60, Number(body.duration)) : shortest(found);
    const aside = videoCost(found, seconds), refused = await take(aside); if (refused) return refused;
    const send = { prompt: body.prompt, n: 1, duration: seconds, ...(typeof body.aspect_ratio === "string" ? { aspectRatio: body.aspect_ratio } : {}), ...(typeof body.resolution === "string" ? { resolution: body.resolution } : {}) };
    let r, said;
    try {
      r = await d.get(`${GATEWAY}/v4/ai/video-model/start`, { method: "POST", headers: { ...gate, "ai-gateway-protocol-version": "0.0.1", "ai-video-model-specification-version": "4", "ai-model-id": found.id }, body: JSON.stringify(send), signal: AbortSignal.timeout(120_000) });
      said = await r.json().catch(() => null);
    } catch { r = null; }
    if (!r?.ok || said?.operation === undefined) { await book.settle(hash, aside, 0, now); return no(r?.status && r.status < 500 ? r.status : 502, String(said?.error?.message ?? said?.message ?? "The video model did not start.").slice(0, 300), "upstream_error"); }
    const id = hex(crypto.getRandomValues(new Uint8Array(16)));
    await book.videoPut(id, hash, JSON.stringify({ model: found.id, operation: said.operation }), aside, now);
    return json(200, { id, status: "pending", seconds, model: found.id });
  }

  return no(404, "Not found. The API has: GET /v1/models, POST /v1/chat/completions, POST /v1/images/generations, POST /v1/videos, GET /v1/videos/{id}, GET /keys/me.");
};

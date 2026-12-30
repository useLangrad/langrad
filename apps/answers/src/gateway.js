// The larger model that writes the examples for ordered models and judges
// their tests, through the AI Gateway of Vercel. Its licence (MIT) allows to
// train other models with its answers; keep to such a model when changing it.
const AT = "https://ai-gateway.vercel.sh/v1/chat/completions";
export const WRITER = "deepseek/deepseek-v3.2";

/// The same way to ask as the models at Cloudflare. When the gateway does not
/// answer, the model at Cloudflare does.
export const gateway = (key, get = (...all) => fetch(...all)) => async ({ messages, max_tokens, temperature }) => {
  const r = await get(AT, {
    method: "POST", redirect: "manual", signal: AbortSignal.timeout(120_000),
    headers: { authorization: `Bearer ${key}`, "content-type": "application/json" },
    body: JSON.stringify({ model: WRITER, messages, max_tokens, temperature }),
  });
  const said = await r.json().catch(() => null), text = said?.choices?.[0]?.message?.content;
  if (!r.ok || typeof text !== "string" || !text.trim()) throw new Error(`the gateway answers ${r.status}: ${String(said?.error?.message ?? "no text").slice(0, 160)}`);
  return text;
};

// What vAPI says about a pool, read from its public address. Nobody promises
// that this address or its fields stay as they are, so everything is checked,
// and an answer that is not understood counts as no answer. Only this file
// talks to vAPI, and it only reads.

export const POOL = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
/// The public page of a pool, where the locked money can be seen.
export const page = (id) => `https://api.vapinetwork.ai/tasks/${id}`;
const address = (id) => `https://api.vapinetwork.ai/api/tasks/${id}`;

const amount = (v) => typeof v === "string" && /^\d{1,30}$/.test(v);
const moment = (v) => {
  const at = typeof v === "string" && /^\d{4}-\d\d-\d\dT[\d:.]+Z$/.test(v) ? Date.parse(v) : NaN;
  return Number.isFinite(at) ? at : undefined;
};

/// What an answer of vAPI means, or nothing when it is not a pool we
/// understand. `net` is what one person gets after the fee, in the smallest
/// unit of USDC; `left` the rewards not yet paid; `closes` when claims end and
/// `deadline` when payouts end, both in milliseconds.
export const read = (raw) => {
  const pool = raw?.pool;
  if (raw?.shape !== "pool" || typeof pool !== "object" || pool === null) return;
  const deadline = moment(raw.deadlineAt ?? pool.deadlineAt), closes = raw.claimsCloseAt == null ? deadline : moment(raw.claimsCloseAt);
  if (!amount(pool.claimantNet) || !amount(pool.claimsLeft) || !amount(pool.available) || deadline === undefined || closes === undefined || closes > deadline) return;
  if (typeof raw.state !== "string" || typeof pool.state !== "string" || typeof pool.funded !== "boolean") return;
  if (BigInt(pool.claimantNet) === 0n) return;
  const left = BigInt(pool.claimsLeft);
  return {
    open: raw.state === "open" && pool.state === "Open" && pool.funded === true,
    net: pool.claimantNet,
    left: left > 1_000_000n ? 1_000_000 : Number(left),
    closes,
    deadline,
  };
};

/// Asks vAPI about pools, and keeps an answer for a minute. `get` is `fetch`.
/// Returns `(id, now, fresh)`, which gives what `read` gives, or nothing when
/// vAPI cannot be reached or says something strange. An old answer is never
/// given as if it were new. `fresh` asks vAPI now, whatever is kept.
export const source = (get, keep = 60_000) => {
  const kept = new Map();
  return async (id, now = Date.now(), fresh = false) => {
    if (!POOL.test(id)) return;
    const had = kept.get(id);
    if (had && !fresh && now - had.at < keep) return had.is;
    let is;
    try {
      // Cloudflare knows no `redirect: "error"`. With "manual" a redirect comes
      // back as itself, is not followed, and is refused below as not ok.
      const r = await get(address(id), { headers: { accept: "application/json" }, redirect: "manual", signal: AbortSignal.timeout(6000) });
      if (r.ok) {
        const text = await r.text();
        if (text.length <= 200_000) is = read(JSON.parse(text));
        if (!is) console.error("vAPI: an answer we cannot read", text.length);
      } else console.error("vAPI: status", r.status, r.headers.get("server"), (await r.text()).slice(0, 200));
    } catch (e) { console.error("vAPI:", String(e)); }
    // A failure is kept for a short time only, so that vAPI is not asked by
    // every visitor while it is away.
    kept.set(id, { at: is ? now : now - keep + 10_000, is });
    return is;
  };
};

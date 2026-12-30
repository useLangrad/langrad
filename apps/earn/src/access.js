// Who may open the review page. Cloudflare Access stands in front of it and
// lets only our own people through; it adds a signed token to each request.
// This checks that token itself, so that the page stays closed when Access is
// missing, set up wrongly, or gone around.

const TEAM = /^[a-z0-9-]+\.cloudflareaccess\.com$/;
const bytes = (part) => Uint8Array.from(atob(part.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
const object = (part) => JSON.parse(new TextDecoder().decode(bytes(part)));

/// Returns `(request, now)`, which gives the email address of the reviewer, or
/// nothing for everybody else. Without both settings it refuses everybody.
/// `get` is `fetch`.
export const access = ({ team, audience }, get) => {
  if (typeof team !== "string" || !TEAM.test(team) || typeof audience !== "string" || audience.length < 16) return async () => undefined;
  let keys = new Map(), asked = 0;
  const key = async (id, now) => {
    // The keys change now and then: an unknown one is looked for, at most once a minute.
    if (!keys.has(id) && now - asked > 60_000) {
      asked = now;
      try {
        const r = await get(`https://${team}/cdn-cgi/access/certs`, { signal: AbortSignal.timeout(6000) });
        const found = new Map();
        for (const k of (await r.json()).keys ?? [])
          if (k.kty === "RSA" && typeof k.kid === "string") found.set(k.kid, await crypto.subtle.importKey("jwk", { kty: k.kty, n: k.n, e: k.e, alg: "RS256", ext: true }, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["verify"]));
        if (found.size) keys = found;
      } catch {}
    }
    return keys.get(id);
  };
  return async (request, now = Date.now()) => {
    try {
      const token = request.headers.get("cf-access-jwt-assertion") ?? "", parts = token.split(".");
      if (parts.length !== 3 || token.length > 8000) return;
      const head = object(parts[0]), claims = object(parts[1]);
      if (head.alg !== "RS256" || typeof head.kid !== "string") return;
      const signer = await key(head.kid, now);
      if (!signer || !(await crypto.subtle.verify("RSASSA-PKCS1-v1_5", signer, bytes(parts[2]), new TextEncoder().encode(`${parts[0]}.${parts[1]}`)))) return;
      const seconds = now / 1000, to = Array.isArray(claims.aud) ? claims.aud : [claims.aud];
      if (claims.iss !== `https://${team}` || !to.includes(audience)) return;
      if (typeof claims.exp !== "number" || claims.exp <= seconds || (typeof claims.nbf === "number" && claims.nbf > seconds + 60)) return;
      return typeof claims.email === "string" && claims.email ? claims.email : undefined;
    } catch {}
  };
};

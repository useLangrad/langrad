// The away desk: what a shared worker leaves here for the time its computer is
// off, and what visitors leave for it. Everything is signed by who wrote it,
// and the questions and answers are sealed between the two ends
// (crates/share), so this server keeps them without being able to read them.
//
//   card     who the worker is, signed by its own key: one for each worker, 30 days
//   left     a sealed question or answer, for the key in its "p" tag: 24 hours
//   done     the receiver read these numbers; they are erased at once
import { schnorr } from "@noble/curves/secp256k1.js";
import { sha256 } from "@noble/hashes/sha2.js";

export const CARD = 31_474, LEFT = 21_474, DONE = 21_475;
const DAY = 86_400;
export const KEPT = { [CARD]: 30 * DAY, [LEFT]: DAY };
export const WAITING = 40;      // sealed messages one key can have waiting
export const FROM_ONE = 5;      // of them from one writer
export const A_DAY = 100;       // messages one visitor of the site may leave in a day
const LONGEST = { [CARD]: 4_000, [LEFT]: 100_000, [DONE]: 8_000 };
const CLOCK = 600;              // seconds a writer's clock may be wrong

const hex = (n) => new RegExp(`^[0-9a-f]{${n}}$`);
const bytes = (text) => Uint8Array.from(text.match(/../g), (b) => parseInt(b, 16));
const tag = (event, name) => event.tags.find((t) => t[0] === name)?.[1];

/// Why an event is not taken, or nothing if it is as its writer signed it.
export const wrong = (e, now) => {
  const text = (v) => typeof v === "string";
  if (!e || !text(e.id) || !text(e.pubkey) || !text(e.sig) || !text(e.content) || !Array.isArray(e.tags)) return "This is not a message.";
  if (!hex(64).test(e.id) || !hex(64).test(e.pubkey) || !hex(128).test(e.sig)) return "This is not a message.";
  if (!(e.kind in LONGEST) || e.content.length > LONGEST[e.kind]) return "This is too long.";
  if (!Number.isSafeInteger(e.created_at) || Math.abs(e.created_at - now) > CLOCK) return "The clock of your device is wrong by more than ten minutes.";
  if (e.tags.length > 4 || !e.tags.every((t) => Array.isArray(t) && t.length <= 3 && t.every((x) => text(x) && x.length <= 100))) return "This is not a message.";
  if (!hex(64).test(tag(e, "p") ?? "")) return "It does not say whom it is for.";
  if (e.kind !== LEFT && tag(e, "p") !== e.pubkey) return "Only its owner can do this.";
  const digest = sha256(new TextEncoder().encode(JSON.stringify([0, e.pubkey, e.created_at, e.kind, e.tags, e.content])));
  if ([...digest].map((b) => b.toString(16).padStart(2, "0")).join("") !== e.id) return "This message was changed.";
  let signed = false;
  try { signed = schnorr.verify(bytes(e.sig), digest, bytes(e.pubkey)); } catch {}
  return signed ? undefined : "The signature is wrong.";
};

/// What is kept. `sql(text, ...values)` returns the rows.
export class Desk {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS cards (key TEXT PRIMARY KEY, at INTEGER, until INTEGER, event TEXT)");
    sql("CREATE TABLE IF NOT EXISTS left (id TEXT PRIMARY KEY, receiver TEXT, writer TEXT, until INTEGER, event TEXT)");
    sql("CREATE INDEX IF NOT EXISTS left_for ON left (receiver)");
    sql("CREATE TABLE IF NOT EXISTS puts (day TEXT, who TEXT, n INTEGER, PRIMARY KEY (day, who))");
  }

  /// Takes an event that `wrong` found right. Says "ok", or why not.
  put(e, now, who) {
    this.sql("DELETE FROM cards WHERE until < ?", now);
    this.sql("DELETE FROM left WHERE until < ?", now);
    if (e.kind === DONE) {
      let ids;
      try { ids = JSON.parse(e.content); } catch {}
      if (!Array.isArray(ids) || ids.length > 100 || !ids.every((i) => hex(64).test(i))) return "wrong";
      for (const id of ids) this.sql("DELETE FROM left WHERE id = ? AND receiver = ?", id, e.pubkey);
      return "ok";
    }
    if (e.kind === CARD) {
      // An empty card takes the worker off the desk, with all that waits for it.
      if (!e.content) {
        this.sql("DELETE FROM cards WHERE key = ? AND at <= ?", e.pubkey, e.created_at);
        this.sql("DELETE FROM left WHERE receiver = ?", e.pubkey);
        return "ok";
      }
      this.sql(
        "INSERT INTO cards VALUES (?, ?, ?, ?) ON CONFLICT DO UPDATE SET at = excluded.at, until = excluded.until, event = excluded.event WHERE excluded.at > cards.at",
        e.pubkey, e.created_at, now + KEPT[CARD], JSON.stringify(e),
      );
      return "ok";
    }
    const to = tag(e, "p");
    if (this.sql("SELECT 1 FROM left WHERE id = ?", e.id).length) return "ok";
    // A question needs a worker that said it takes them. An answer goes to a
    // visitor, who has no card, from a worker that has one.
    const known = (key) => this.sql("SELECT 1 FROM cards WHERE key = ?", key).length > 0;
    if (!known(to) && !known(e.pubkey)) return "closed";
    const day = new Date(now * 1000).toISOString().slice(0, 10);
    this.sql("DELETE FROM puts WHERE day <> ?", day);
    if ((this.sql("SELECT n FROM puts WHERE day = ? AND who = ?", day, who)[0]?.n ?? 0) >= A_DAY) return "day";
    if (this.sql("SELECT count(*) AS n FROM left WHERE receiver = ?", to)[0].n >= WAITING) return "full";
    if (this.sql("SELECT count(*) AS n FROM left WHERE receiver = ? AND writer = ?", to, e.pubkey)[0].n >= FROM_ONE) return "many";
    this.sql("INSERT INTO left VALUES (?, ?, ?, ?, ?)", e.id, to, e.pubkey, now + KEPT[LEFT], JSON.stringify(e));
    this.sql("INSERT INTO puts VALUES (?, ?, 1) ON CONFLICT DO UPDATE SET n = n + 1", day, who);
    return "ok";
  }

  /// The card of a key, and what waits for it.
  box(key, now) {
    const card = this.sql("SELECT event FROM cards WHERE key = ? AND until >= ?", key, now)[0];
    const left = this.sql("SELECT event FROM left WHERE receiver = ? AND until >= ? ORDER BY until", key, now);
    return { card: card ? JSON.parse(card.event) : null, left: left.map((r) => JSON.parse(r.event)) };
  }
}

const WHY = {
  wrong: [400, "This is not a message."],
  closed: [404, "This worker takes no questions while it is away."],
  day: [429, "You have left enough messages for today."],
  full: [429, "Many questions are waiting for this worker already. Try again later."],
  many: [429, "Your earlier questions are still waiting for this worker."],
};

/// GET /api/away/box?key=…   POST /api/away/put with one signed event
export const away = async (request, desk, who, now = Math.floor(Date.now() / 1000)) => {
  const say = (status, body) => Response.json(body, { status, headers: { "cache-control": "no-store" } });
  if (!desk) return say(503, { why: "Not here right now." });
  const { pathname, searchParams } = new URL(request.url);
  if (pathname === "/api/away/box" && request.method === "GET") {
    const key = searchParams.get("key") ?? "";
    return hex(64).test(key) ? say(200, await desk.box(key, now)) : say(400, { why: "This is not a key." });
  }
  if (pathname !== "/api/away/put" || request.method !== "POST") return say(404, { why: "Not found" });
  const raw = await request.text();
  if (raw.length > 220_000) return say(413, { why: "This is too long." });
  let event;
  try { event = JSON.parse(raw); } catch {}
  const why = wrong(event, now);
  if (why) return say(400, { why });
  const done = await desk.put(event, now, who);
  return done === "ok" ? say(200, {}) : say(WHY[done][0], { why: WHY[done][1] });
};

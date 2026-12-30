// What the server of langrad.com/earn keeps: the sent works, the invite codes
// of each pool, and for an hour how often a visitor sent. It lives in one
// Durable Object, which does one thing at a time: two people who send for the
// last place at the same moment are served one after the other, and exactly
// one gets it. `sql` runs one statement and gives its rows.
//
// The states of a work: "waiting" (we read it), "correct" (the person may
// change it once, within two days), "approved", "paid", "rejected", and
// "expired" (it was not corrected in time). The first four hold a place.

const DAY = 86_400_000;
/// How long a person has to correct a work.
export const CORRECT = 2 * DAY;
/// How long after its end a ticket can still be opened.
export const KEEP = 30 * DAY;

export class Works {
  constructor(sql) {
    this.sql = sql;
    // `again`: when it was corrected. `due`: until when it can be corrected.
    // `asked`: what to correct. `ended`: when it was paid, or when its pool stops paying.
    sql(`CREATE TABLE IF NOT EXISTS works (id INTEGER PRIMARY KEY AUTOINCREMENT, task TEXT NOT NULL, digest TEXT UNIQUE,
      state TEXT NOT NULL, pairs TEXT NOT NULL, note TEXT NOT NULL, permission TEXT NOT NULL, sent INTEGER NOT NULL,
      answered INTEGER, number TEXT UNIQUE, code TEXT, reason TEXT, payment TEXT, asked TEXT, due INTEGER, again INTEGER, ended INTEGER)`);
    // A storage made by an earlier version gets the columns that came later.
    for (const column of ["asked TEXT", "due INTEGER", "again INTEGER", "ended INTEGER"]) { try { sql(`ALTER TABLE works ADD COLUMN ${column}`); } catch {} }
    sql("CREATE TABLE IF NOT EXISTS codes (task TEXT NOT NULL, code TEXT NOT NULL, work INTEGER, PRIMARY KEY (task, code))");
    sql("CREATE TABLE IF NOT EXISTS sends (hour INTEGER NOT NULL, who TEXT NOT NULL, n INTEGER NOT NULL, PRIMARY KEY (hour, who))");
    sql("CREATE TABLE IF NOT EXISTS own (name TEXT PRIMARY KEY, value TEXT NOT NULL)");
  }

  /// A random text of this server alone, made once. It is mixed into the mark
  /// of a visitor, so that nobody can work an address out of that mark.
  salt(fresh) {
    this.sql("INSERT OR IGNORE INTO own (name, value) VALUES ('salt', ?)", fresh);
    return this.sql("SELECT value FROM own WHERE name = 'salt'")[0].value;
  }

  /// What time does by itself. A work that was not corrected in time expires:
  /// its examples and its note are erased and its place is free. Thirty days
  /// after its end a ticket is erased: a work that was not approved goes
  /// completely, and of an approved one only the examples stay, which no
  /// ticket and no code leads to any more.
  sweep(now) {
    this.sql("UPDATE works SET state = 'expired', answered = due, pairs = '[]', note = '' WHERE state = 'correct' AND due <= ?", now);
    this.sql("DELETE FROM works WHERE state IN ('rejected', 'expired') AND answered <= ?", now - KEEP);
    this.sql("UPDATE works SET digest = NULL, code = NULL, note = '' WHERE state IN ('approved', 'paid') AND digest IS NOT NULL AND ended <= ?", now - KEEP);
    this.sql("DELETE FROM sends WHERE hour < ?", Math.floor(now / 3_600_000));
  }

  /// How many works of a task are in each state.
  count(task) {
    const out = { waiting: 0, correct: 0, approved: 0, paid: 0, rejected: 0, expired: 0 };
    for (const r of this.sql("SELECT state, COUNT(*) AS n FROM works WHERE task = ? GROUP BY state", task)) out[r.state] = Number(r.n);
    return out;
  }

  /// Keeps a sent work if a place is free. `places` is how many works of the
  /// task can hold one, `left` how many rewards its pool can still pay, and
  /// `most` how many works a visitor may send in an hour.
  /// Returns `{ sent }`, `{ full }` or `{ often }`.
  send(work, places, left, most) {
    this.sweep(work.now);
    const hour = Math.floor(work.now / 3_600_000);
    if (Number(this.sql("SELECT n FROM sends WHERE hour = ? AND who = ?", hour, work.who)[0]?.n ?? 0) >= most) return { often: true };
    const c = this.count(work.task), owed = c.waiting + c.correct + c.approved;
    if (owed + c.paid >= places || owed >= left) return { full: true };
    this.sql("INSERT INTO works (task, digest, state, pairs, note, permission, sent) VALUES (?, ?, 'waiting', ?, ?, ?, ?)",
      work.task, work.digest, JSON.stringify(work.pairs), work.note, work.permission, work.now);
    this.sql("INSERT INTO sends (hour, who, n) VALUES (?, ?, 1) ON CONFLICT (hour, who) DO UPDATE SET n = n + 1", hour, work.who);
    return { sent: true };
  }

  #whole(row) {
    const number = (v) => (v == null ? null : Number(v));
    return row && { ...row, id: Number(row.id), sent: Number(row.sent), answered: number(row.answered), due: number(row.due), again: number(row.again), ended: number(row.ended), pairs: JSON.parse(row.pairs) };
  }

  /// The work of a ticket, found by the digest of its code.
  ticket(digest) {
    return this.#whole(this.sql("SELECT * FROM works WHERE digest = ?", digest)[0]);
  }

  /// One work for the review page. The digest of its ticket is left out.
  work(id) {
    const all = this.#whole(this.sql("SELECT * FROM works WHERE id = ?", id)[0]);
    if (all) delete all.digest;
    return all;
  }

  /// All works, the newest first, without their examples.
  list() {
    const number = (v) => (v == null ? null : Number(v));
    return this.sql("SELECT id, task, state, sent, answered, number, payment, due, again FROM works ORDER BY id DESC")
      .map((r) => ({ ...r, id: Number(r.id), sent: Number(r.sent), answered: number(r.answered), due: number(r.due), again: number(r.again) }));
  }

  /// The examples of all other works that still have some, to find copies.
  others(id) {
    return this.sql("SELECT id, task, pairs FROM works WHERE id != ? AND pairs != '[]'", id).map((r) => ({ id: Number(r.id), task: r.task, pairs: JSON.parse(r.pairs) }));
  }

  /// Asks the person to correct a waiting work, once. `asked` says what.
  correct(id, asked, now) {
    const work = this.sql("SELECT state, again, due FROM works WHERE id = ?", id)[0];
    if (work?.state !== "waiting") return { why: "This work is not waiting for an answer." };
    if (work.again != null || work.due != null) return { why: "This work was corrected once already. Approve it or reject it." };
    this.sql("UPDATE works SET state = 'correct', asked = ?, due = ?, answered = ? WHERE id = ?", asked, now + CORRECT, now, id);
    return { due: now + CORRECT };
  }

  /// Takes the corrected examples of a ticket. It waits for an answer again.
  corrected(digest, pairs, now) {
    this.sweep(now);
    const work = this.sql("SELECT id, state FROM works WHERE digest = ?", digest)[0];
    if (!work) return { gone: true };
    if (work.state !== "correct") return { why: work.state === "expired" ? "The two days for the correction are over. Nothing was changed." : "This work cannot be corrected now." };
    this.sql("UPDATE works SET state = 'waiting', pairs = ?, again = ?, answered = NULL WHERE id = ?", JSON.stringify(pairs), now, work.id);
    return { again: now };
  }

  /// Approves a waiting work and gives it an unused invite code and an
  /// approval number. `left` is how many rewards the pool can still pay: with
  /// the works that are approved and not paid yet, there must never be more.
  /// `numbers` are approval numbers to choose from, and `until` is when the
  /// pool stops paying. Returns `{ number }` or `{ why }`.
  approve(id, left, now, numbers, until) {
    const work = this.sql("SELECT task, state FROM works WHERE id = ?", id)[0];
    if (work?.state !== "waiting") return { why: "This work is not waiting for an answer." };
    const owed = Number(this.sql("SELECT COUNT(*) AS n FROM works WHERE task = ? AND state = 'approved'", work.task)[0].n);
    if (owed + 1 > left) return { why: `The pool can pay ${left} more ${left === 1 ? "reward" : "rewards"}, and ${owed} approved ${owed === 1 ? "work waits" : "works wait"} for money already. Nothing more can be approved for this pool.` };
    const code = this.sql("SELECT code FROM codes WHERE task = ? AND work IS NULL ORDER BY rowid LIMIT 1", work.task)[0]?.code;
    if (!code) return { why: "No invite code is left for this task. Make new codes on the pool's page on vAPI and paste them here first." };
    const number = numbers.find((n) => !this.sql("SELECT 1 AS used FROM works WHERE number = ?", n).length);
    if (!number) return { why: "No approval number could be made. Try again." };
    this.sql("UPDATE codes SET work = ? WHERE task = ? AND code = ?", id, work.task, code);
    this.sql("UPDATE works SET state = 'approved', answered = ?, number = ?, code = ?, ended = ? WHERE id = ?", now, number, code, until, id);
    return { number };
  }

  /// Rejects a waiting work. Its examples and its note are erased at once and
  /// its place is free again.
  reject(id, reason, now) {
    if (this.sql("SELECT state FROM works WHERE id = ?", id)[0]?.state !== "waiting") return { why: "This work is not waiting for an answer." };
    this.sql("UPDATE works SET state = 'rejected', answered = ?, reason = ?, pairs = '[]', note = '' WHERE id = ?", now, reason, id);
    return { rejected: true };
  }

  /// Marks an approved work as paid, with the address of the payment.
  paid(id, payment, now) {
    if (this.sql("SELECT state FROM works WHERE id = ?", id)[0]?.state !== "approved") return { why: "Only an approved work can be marked as paid." };
    this.sql("UPDATE works SET state = 'paid', payment = ?, ended = ? WHERE id = ?", payment, now, id);
    return { paid: true };
  }

  /// Adds invite codes of a pool. Returns how many were new and how many are unused.
  codes(task, list) {
    const before = Number(this.sql("SELECT COUNT(*) AS n FROM codes WHERE task = ?", task)[0].n);
    for (const code of list) this.sql("INSERT OR IGNORE INTO codes (task, code) VALUES (?, ?)", task, code);
    return { added: Number(this.sql("SELECT COUNT(*) AS n FROM codes WHERE task = ?", task)[0].n) - before, unused: this.unused(task) };
  }

  /// The unused invite codes of a task, in the order in which they are given out.
  spare(task) {
    return this.sql("SELECT code FROM codes WHERE task = ? AND work IS NULL ORDER BY rowid", task).map((r) => r.code);
  }

  /// Takes an unused invite code away, for one that was pasted by mistake. A
  /// code that was given to a work stays.
  drop(task, code) {
    const before = this.unused(task);
    this.sql("DELETE FROM codes WHERE task = ? AND code = ? AND work IS NULL", task, code);
    return { removed: before - this.unused(task), unused: this.unused(task) };
  }

  unused(task) {
    return Number(this.sql("SELECT COUNT(*) AS n FROM codes WHERE task = ? AND work IS NULL", task)[0].n);
  }

  /// The examples that may be used for teaching: those of approved and paid
  /// works, each with its task and the version of the permission.
  approved() {
    return this.sql("SELECT task, permission, pairs FROM works WHERE state IN ('approved', 'paid') ORDER BY id")
      .flatMap((r) => JSON.parse(r.pairs).map((p) => ({ question: p.question, answer: p.answer, task: r.task, permission: r.permission })));
  }
}

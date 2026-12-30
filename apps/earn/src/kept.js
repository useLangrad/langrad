// What the server of langrad.com/earn keeps: the sent works, the invite codes
// of each pool, and for an hour how often a visitor sent. It lives in one
// Durable Object, which does one thing at a time: two people who send for the
// last place at the same moment are served one after the other, and exactly
// one gets it. A waiting, an approved and a paid work each hold a place.
// `sql` runs one statement and gives its rows.

export class Works {
  constructor(sql) {
    this.sql = sql;
    sql(`CREATE TABLE IF NOT EXISTS works (id INTEGER PRIMARY KEY AUTOINCREMENT, task TEXT NOT NULL, digest TEXT NOT NULL UNIQUE,
      state TEXT NOT NULL, pairs TEXT NOT NULL, note TEXT NOT NULL, permission TEXT NOT NULL, sent INTEGER NOT NULL,
      answered INTEGER, number TEXT UNIQUE, code TEXT, reason TEXT, payment TEXT)`);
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

  /// How many works of a task are in each state.
  count(task) {
    const out = { waiting: 0, approved: 0, paid: 0, rejected: 0 };
    for (const r of this.sql("SELECT state, COUNT(*) AS n FROM works WHERE task = ? GROUP BY state", task)) out[r.state] = Number(r.n);
    return out;
  }

  /// Keeps a sent work if a place is free. `places` is how many works of the
  /// task can hold one, `left` how many rewards its pool can still pay, and
  /// `most` how many works a visitor may send in an hour.
  /// Returns `{ sent }`, `{ full }` or `{ often }`.
  send(work, places, left, most) {
    const hour = Math.floor(work.now / 3_600_000);
    this.sql("DELETE FROM sends WHERE hour < ?", hour);
    if (Number(this.sql("SELECT n FROM sends WHERE hour = ? AND who = ?", hour, work.who)[0]?.n ?? 0) >= most) return { often: true };
    const count = this.count(work.task);
    if (count.waiting + count.approved + count.paid >= places || count.waiting + count.approved >= left) return { full: true };
    this.sql("INSERT INTO works (task, digest, state, pairs, note, permission, sent) VALUES (?, ?, 'waiting', ?, ?, ?, ?)",
      work.task, work.digest, JSON.stringify(work.pairs), work.note, work.permission, work.now);
    this.sql("INSERT INTO sends (hour, who, n) VALUES (?, ?, 1) ON CONFLICT (hour, who) DO UPDATE SET n = n + 1", hour, work.who);
    return { sent: true };
  }

  #whole(row) {
    return row && { ...row, id: Number(row.id), sent: Number(row.sent), answered: row.answered == null ? null : Number(row.answered), pairs: JSON.parse(row.pairs) };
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
    return this.sql("SELECT id, task, state, sent, answered, number, payment FROM works ORDER BY id DESC").map((r) => ({ ...r, id: Number(r.id), sent: Number(r.sent), answered: r.answered == null ? null : Number(r.answered) }));
  }

  /// The examples of all other works that were not rejected, to find copies.
  others(id) {
    return this.sql("SELECT id, pairs FROM works WHERE id != ? AND state != 'rejected'", id).map((r) => ({ id: Number(r.id), pairs: JSON.parse(r.pairs) }));
  }

  /// Approves a waiting work and gives it an unused invite code and an
  /// approval number. `left` is how many rewards the pool can still pay: with
  /// the works that are approved and not paid yet, there must never be more.
  /// `numbers` are approval numbers to choose from. Returns `{ number }` or `{ why }`.
  approve(id, left, now, numbers) {
    const work = this.sql("SELECT task, state FROM works WHERE id = ?", id)[0];
    if (work?.state !== "waiting") return { why: "This work is not waiting for an answer." };
    const owed = Number(this.sql("SELECT COUNT(*) AS n FROM works WHERE task = ? AND state = 'approved'", work.task)[0].n);
    if (owed + 1 > left) return { why: `The pool can pay ${left} more ${left === 1 ? "reward" : "rewards"}, and ${owed} approved ${owed === 1 ? "work waits" : "works wait"} for money already. Nothing more can be approved for this pool.` };
    const code = this.sql("SELECT code FROM codes WHERE task = ? AND work IS NULL ORDER BY rowid LIMIT 1", work.task)[0]?.code;
    if (!code) return { why: "No invite code is left for this task. Make new codes on the pool's page on vAPI and paste them here first." };
    const number = numbers.find((n) => !this.sql("SELECT 1 AS used FROM works WHERE number = ?", n).length);
    if (!number) return { why: "No approval number could be made. Try again." };
    this.sql("UPDATE codes SET work = ? WHERE task = ? AND code = ?", id, work.task, code);
    this.sql("UPDATE works SET state = 'approved', answered = ?, number = ?, code = ? WHERE id = ?", now, number, code, id);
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
  paid(id, payment) {
    if (this.sql("SELECT state FROM works WHERE id = ?", id)[0]?.state !== "approved") return { why: "Only an approved work can be marked as paid." };
    this.sql("UPDATE works SET state = 'paid', payment = ? WHERE id = ?", payment, id);
    return { paid: true };
  }

  /// Adds invite codes of a pool. Returns how many were new and how many are unused.
  codes(task, list) {
    const before = Number(this.sql("SELECT COUNT(*) AS n FROM codes WHERE task = ?", task)[0].n);
    for (const code of list) this.sql("INSERT OR IGNORE INTO codes (task, code) VALUES (?, ?)", task, code);
    return { added: Number(this.sql("SELECT COUNT(*) AS n FROM codes WHERE task = ?", task)[0].n) - before, unused: this.unused(task) };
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

// The keys and what they spent. `sql(text, ...values)` returns the rows.
// A key is kept only as its SHA-256: who reads this table cannot call with it.
export class Book {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS keys (wallet TEXT PRIMARY KEY, hash TEXT UNIQUE, tail TEXT, made INTEGER, until INTEGER, spent REAL DEFAULT 0, calls INTEGER DEFAULT 0, held INTEGER DEFAULT 0)");
    sql("CREATE TABLE IF NOT EXISTS days (day TEXT PRIMARY KEY, dollars REAL)");
    sql("CREATE TABLE IF NOT EXISTS minutes (hash TEXT, minute INTEGER, calls INTEGER, PRIMARY KEY (hash, minute))");
    sql("CREATE TABLE IF NOT EXISTS videos (id TEXT PRIMARY KEY, hash TEXT, operation TEXT, dollars REAL, made INTEGER, done INTEGER DEFAULT 0)");
  }

  /// Gives a wallet its key. A wallet that has one gets a new one in its place:
  /// the time and what was spent stay. `most` is how many wallets may have a key.
  make(wallet, hash, tail, now, until, most) {
    const [old] = this.sql("SELECT until FROM keys WHERE wallet = ?", wallet);
    if (old) { this.sql("UPDATE keys SET hash = ?, tail = ?, held = ? WHERE wallet = ?", hash, tail, now, wallet); return { until: old.until, again: true }; }
    if (this.sql("SELECT count(*) AS n FROM keys")[0].n >= most) return { full: true };
    this.sql("INSERT INTO keys (wallet, hash, tail, made, until, held) VALUES (?, ?, ?, ?, ?, ?)", wallet, hash, tail, now, until, now);
    return { until, again: false };
  }

  find(hash) { return this.sql("SELECT wallet, tail, made, until, spent, calls, held FROM keys WHERE hash = ?", hash)[0]; }
  ofWallet(wallet) { return this.sql("SELECT tail, made, until, spent, calls FROM keys WHERE wallet = ?", wallet)[0]; }
  count() { return this.sql("SELECT count(*) AS n FROM keys")[0].n; }
  /// Writes down that the wallet of a key was seen to hold enough GRAD at `now`.
  seen(hash, now) { this.sql("UPDATE keys SET held = ? WHERE hash = ?", now, hash); }
  allSpent() { return this.sql("SELECT coalesce(sum(spent), 0) AS d FROM keys")[0].d; }

  /// Sets the cost of a call aside before it is made. `l` holds the limits:
  /// dollars for one key, for all keys in a day and in all, and calls a minute.
  take(hash, dollars, now, l) {
    const key = this.find(hash);
    if (!key) return "no key";
    if (key.until <= now) return "ended";
    const day = new Date(now).toISOString().slice(0, 10), minute = Math.floor(now / 60_000);
    this.sql("DELETE FROM minutes WHERE minute < ?", minute - 2);
    const [m] = this.sql("SELECT calls FROM minutes WHERE hash = ? AND minute = ?", hash, minute);
    if ((m?.calls ?? 0) >= l.minute) return "minute";
    if (key.spent + dollars > l.key) return "key";
    const today = this.sql("SELECT dollars FROM days WHERE day = ?", day)[0]?.dollars ?? 0;
    if (today + dollars > l.day) return "day";
    if (this.allSpent() + dollars > l.all) return "all";
    this.sql("INSERT INTO minutes VALUES (?, ?, 1) ON CONFLICT DO UPDATE SET calls = calls + 1", hash, minute);
    this.sql("UPDATE keys SET spent = spent + ?, calls = calls + 1 WHERE hash = ?", dollars, hash);
    this.sql("INSERT INTO days VALUES (?, ?) ON CONFLICT DO UPDATE SET dollars = dollars + excluded.dollars", day, dollars);
    return "ok";
  }

  /// After the call: what was set aside becomes what it really cost. Never below nothing.
  settle(hash, aside, real, now) {
    const back = Math.max(0, aside - Math.max(0, real)), day = new Date(now).toISOString().slice(0, 10);
    if (!back) return;
    this.sql("UPDATE keys SET spent = max(0, spent - ?) WHERE hash = ?", back, hash);
    this.sql("UPDATE days SET dollars = max(0, dollars - ?) WHERE day = ?", back, day);
  }

  videoPut(id, hash, operation, dollars, now) { this.sql("DELETE FROM videos WHERE made < ?", now - 86_400_000); this.sql("INSERT INTO videos (id, hash, operation, dollars, made) VALUES (?, ?, ?, ?, ?)", id, hash, operation, dollars, now); }
  videoGet(id, hash) { return this.sql("SELECT operation, dollars, made, done FROM videos WHERE id = ? AND hash = ?", id, hash)[0]; }
  /// True the first time a video is marked as ended, so that money is given back once only.
  videoEnd(id) { const [v] = this.sql("SELECT done FROM videos WHERE id = ?", id); if (!v || v.done) return false; this.sql("UPDATE videos SET done = 1 WHERE id = ?", id); return true; }
}

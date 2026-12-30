// What is stored, written so that it runs on the SQLite of a Durable Object
// and in plain Node. `sql(text, ...values)` returns the rows.

/// Everything of one chat: its saved answers, the times of what it used, and
/// for a short while who its admins are. Nothing else, and no messages.
export class Kept {
  constructor(sql) {
    this.sql = sql;
  }

  /// The tables are made when they are first needed, so that an erased chat
  /// holds nothing at all.
  ready() {
    this.sql("CREATE TABLE IF NOT EXISTS lessons (id INTEGER PRIMARY KEY, question TEXT, answer TEXT)");
    this.sql("CREATE TABLE IF NOT EXISTS used (what TEXT, at INTEGER)");
    this.sql("CREATE TABLE IF NOT EXISTS admins (id INTEGER PRIMARY KEY, at INTEGER)");
  }

  /// Saves an answer and gives its number, or 0 when `most` are saved.
  teach(question, answer, most) {
    this.ready();
    if (this.sql("SELECT count(*) AS n FROM lessons")[0].n >= most) return 0;
    this.sql("INSERT INTO lessons (question, answer) VALUES (?, ?)", question, answer);
    return this.sql("SELECT count(*) AS n FROM lessons")[0].n;
  }

  lessons() {
    this.ready();
    return this.sql("SELECT question, answer FROM lessons ORDER BY id");
  }

  /// Erases the answer with this number in the list, and gives its question.
  forget(n) {
    this.ready();
    const [row] = this.sql("SELECT id, question FROM lessons ORDER BY id LIMIT 1 OFFSET ?", n - 1);
    if (!row) return null;
    this.sql("DELETE FROM lessons WHERE id = ?", row.id);
    return row.question;
  }

  /// Counts one use, unless a limit `{ most, within }` is reached.
  use(what, now, limits) {
    this.ready();
    this.sql("DELETE FROM used WHERE at < ?", now - 86_400_000);
    for (const { most, within } of limits) if (this.sql("SELECT count(*) AS n FROM used WHERE what = ? AND at > ?", what, now - within)[0].n >= most) return false;
    this.sql("INSERT INTO used VALUES (?, ?)", what, now);
    return true;
  }

  /// The admins as Telegram named them not longer than `kept` ago
  admins(now, kept) {
    this.ready();
    const rows = this.sql("SELECT id FROM admins WHERE at > ?", now - kept);
    return rows.length ? rows.map((r) => r.id) : null;
  }

  setAdmins(ids, now) {
    this.ready();
    this.sql("DELETE FROM admins");
    for (const id of ids) this.sql("INSERT OR REPLACE INTO admins VALUES (?, ?)", id, now);
  }

  /// Erases everything of this chat, the tables too.
  erase() {
    for (const { name } of this.sql("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%'")) this.sql(`DROP TABLE "${name.replace(/"/g, "")}"`);
  }
}

/// For all chats together: which updates were handled, and the last result of
/// a token check for a short time. Neither says anything about a chat.
export class Seen {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS seen (id INTEGER PRIMARY KEY, at INTEGER)");
    sql("CREATE TABLE IF NOT EXISTS checks (token TEXT PRIMARY KEY, text TEXT, at INTEGER)");
  }

  /// Whether this update comes for the first time
  first(id, now, kept) {
    this.sql("DELETE FROM seen WHERE at < ?", now - kept);
    return this.sql("INSERT INTO seen VALUES (?, ?) ON CONFLICT DO NOTHING RETURNING id", id, now).length === 1;
  }

  cached(token, now, kept) {
    this.sql("DELETE FROM checks WHERE at < ?", now - kept);
    return this.sql("SELECT text FROM checks WHERE token = ?", token)[0]?.text ?? null;
  }

  keep(token, text, now) {
    this.sql("INSERT OR REPLACE INTO checks VALUES (?, ?, ?)", token, text, now);
  }
}

/// When the next message may go out, by Telegram's limits. Kept in memory
/// only: if it is lost, Telegram says how long to wait.
export class Pace {
  constructor({ pause, group, all }) {
    Object.assign(this, { pause, group, all, chats: new Map(), seconds: [], running: [] });
  }

  /// Sets a time aside for one message to `chat` and says how long to wait for it.
  slot(chat, inGroup, now) {
    for (const [id, times] of this.chats) if (times.at(-1) < now - 60_000) this.chats.delete(id);
    const times = (this.chats.get(chat) ?? []).filter((t) => t > now - 60_000);
    let at = Math.max(now, times.length ? times.at(-1) + this.pause : 0);
    if (inGroup && times.length >= this.group) at = Math.max(at, times.at(-this.group) + 60_000);
    // Not more than `all` in any second, over all chats
    this.seconds = this.seconds.filter((t) => t > now - 1000);
    for (;;) {
      const near = this.seconds.filter((t) => t > at - 1000 && t <= at);
      if (near.length < this.all) break;
      at = near[0] + 1000;
    }
    this.seconds.push(at);
    this.seconds.sort((a, b) => a - b);
    this.chats.set(chat, [...times, at]);
    return at - now;
  }

  /// Whether one more check may read the chain now
  begin(now, most, longest) {
    this.running = this.running.filter((t) => t > now - longest * 2);
    if (this.running.length >= most) return 0;
    this.running.push(now);
    return now;
  }

  end(began) {
    const i = this.running.indexOf(began);
    if (i >= 0) this.running.splice(i, 1);
  }
}

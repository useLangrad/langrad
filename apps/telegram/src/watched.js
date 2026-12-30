// The watched addresses of all chats, what was found for them in the chain,
// and which alert went to which chat. It follows crates/chain: everything
// after the last final block is read again at each look, an event is kept
// under a key that does not hold its block, and its state is new, final or
// reversed. `sql(text, ...values)` returns the rows; `atomic(work)` runs
// `work` so that all of it is stored or nothing.
//
// One alert is one row: the key of the event, the chat, and whether it tells
// the event or takes it back. The row is written together with the event,
// before anything is sent, and it is marked as "sending" before Telegram is
// asked. So a look that is repeated, a restart or a retried send can find the
// row but never make a second one.

export class Watches {
  constructor(sql, atomic = (work) => work()) {
    Object.assign(this, { sql, atomic });
    sql("CREATE TABLE IF NOT EXISTS watches (chat INTEGER, address TEXT, name TEXT, grp INTEGER, contract INTEGER, since INTEGER, PRIMARY KEY (chat, address))");
    sql("CREATE TABLE IF NOT EXISTS scan (id INTEGER PRIMARY KEY CHECK (id = 1), scanned INTEGER)");
    sql("CREATE TABLE IF NOT EXISTS events (key TEXT PRIMARY KEY, address TEXT, kind TEXT, token TEXT, amount TEXT, other TEXT, block INTEGER, tx TEXT, seen INTEGER, state TEXT, alert INTEGER)");
    sql("CREATE TABLE IF NOT EXISTS alerts (key TEXT, chat INTEGER, taken INTEGER, state TEXT, at INTEGER, tries INTEGER, PRIMARY KEY (key, chat, taken))");
    sql("CREATE TABLE IF NOT EXISTS tokens (address TEXT PRIMARY KEY, symbol TEXT, places INTEGER)");
  }

  /// Starts watching. What happened before is not looked up.
  add(chat, group, address, name, contract, most, everywhere) {
    return this.atomic(() => {
      if (this.sql("SELECT 1 FROM watches WHERE chat = ? AND address = ?", chat, address).length) return "known";
      if (this.sql("SELECT count(*) AS n FROM watches WHERE chat = ?", chat)[0].n >= most) return "full";
      if (this.sql("SELECT count(DISTINCT address) AS n FROM watches")[0].n >= everywhere) return "crowded";
      this.sql("INSERT INTO watches VALUES (?, ?, ?, ?, ?, NULL)", chat, address, name, group ? 1 : 0, contract ? 1 : 0);
      return "ok";
    });
  }

  /// Whether anything is watched at all
  any() {
    return this.sql("SELECT 1 FROM watches LIMIT 1").length > 0;
  }

  list(chat) {
    return this.sql("SELECT address, name FROM watches WHERE chat = ? ORDER BY rowid", chat);
  }

  /// Stops watching the address, or the one with this number in the list.
  remove(chat, which) {
    return this.atomic(() => {
      const all = this.list(chat), row = /^\d+$/.test(which) ? all[Number(which) - 1] : all.find((w) => w.address === which);
      if (!row) return null;
      this.sql("DELETE FROM watches WHERE chat = ? AND address = ?", chat, row.address);
      this.sql("DELETE FROM alerts WHERE chat = ? AND key IN (SELECT key FROM events WHERE address = ?)", chat, row.address);
      this.tidy();
      return row;
    });
  }

  /// Everything of one chat goes: what it watches and what it was told.
  forget(chat) {
    this.atomic(() => {
      this.sql("DELETE FROM watches WHERE chat = ?", chat);
      this.sql("DELETE FROM alerts WHERE chat = ?", chat);
      this.tidy();
    });
  }

  /// What nobody watches any more is not kept.
  tidy() {
    this.sql("DELETE FROM events WHERE address NOT IN (SELECT address FROM watches)");
    this.sql("DELETE FROM alerts WHERE key NOT IN (SELECT key FROM events)");
    if (!this.sql("SELECT 1 FROM watches LIMIT 1").length) this.sql("DELETE FROM scan");
  }

  /// Begins a look at the chain: who is watched, and from which block to read.
  /// Not further back than the first address needs, nor than anything that
  /// is not final yet.
  start(latest, final, now, kept) {
    return this.atomic(() => {
      this.sql("DELETE FROM alerts WHERE key IN (SELECT key FROM events WHERE state <> 'new' AND seen < ?)", now - kept);
      this.sql("DELETE FROM events WHERE state <> 'new' AND seen < ?", now - kept);
      const addresses = this.sql("SELECT address, max(contract) AS contract FROM watches GROUP BY address ORDER BY address");
      if (!addresses.length) return null;
      this.sql("UPDATE watches SET since = ? WHERE since IS NULL", latest + 1);
      this.sql("INSERT INTO scan VALUES (1, ?) ON CONFLICT DO NOTHING", final);
      const [{ scanned }] = this.sql("SELECT scanned FROM scan"), [{ unsure }] = this.sql("SELECT min(block) AS unsure FROM events WHERE state = 'new'"), [{ since }] = this.sql("SELECT min(since) AS since FROM watches");
      return { addresses, from: Math.max(Math.min(scanned + 1, unsure ?? Infinity), since) };
    });
  }

  /// The tickers and places of these tokens, as far as they are known
  tokens(addresses) {
    return addresses.flatMap((a) => this.sql("SELECT address, symbol, places FROM tokens WHERE address = ?", a));
  }

  learn(address, symbol, places) {
    this.sql("INSERT OR IGNORE INTO tokens VALUES (?, ?, ?)", address, symbol, places);
  }

  /// Saves what a look found between two blocks, with an alert for every chat
  /// that watches the address, and remembers how far the final chain was read.
  save(found, scanned, now) {
    this.atomic(() => {
      for (const f of found) {
        // Taken back before, and now it did happen: that is news again.
        for (const { rowid } of this.sql("SELECT rowid FROM events WHERE key = ? AND state = 'reversed'", f.key)) {
          this.sql("UPDATE alerts SET key = ? WHERE key = ?", `${f.key}:reversed:${rowid}`, f.key);
          this.sql("UPDATE events SET key = ? WHERE key = ?", `${f.key}:reversed:${rowid}`, f.key);
        }
        const zero = f.amount === "0", all = f.kind === "may spend all" ? !zero : f.kind === "may spend" && /^\d{77,}$/.test(f.amount);
        let alert = true;
        if (f.kind === "may spend" || f.kind === "may spend all") alert = !zero && (all || !this.sql("SELECT 1 FROM events WHERE address = ? AND kind = ? AND token = ? AND other = ? AND alert = 1 AND key <> ?", f.address, f.kind, f.token, f.other, f.key).length);
        // A transfer of nothing is a common trick to put a strange address into a history.
        if ((f.kind === "sent" || f.kind === "received") && zero) alert = false;
        // Found again: it may be in another block now.
        this.sql("INSERT INTO events VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'new', ?) ON CONFLICT (key) DO UPDATE SET block = excluded.block", f.key, f.address, f.kind, f.token, f.amount, f.other, f.block, f.tx, now, alert ? 1 : 0);
        if (alert) this.sql("INSERT OR IGNORE INTO alerts SELECT ?, chat, 0, 'waiting', ?, 0 FROM watches WHERE address = ? AND since <= ?", f.key, now, f.address, f.block);
      }
      this.sql("UPDATE scan SET scanned = max(scanned, ?)", scanned);
    });
  }

  /// After everything new was read again: what is missing although its block
  /// is final by now did not happen. Who was told gets one message that it was
  /// taken back; who was not told yet is never told.
  settle(final, keys) {
    const seen = new Set(keys);
    this.atomic(() => {
      for (const { key } of this.sql("SELECT key FROM events WHERE state = 'new' AND block <= ?", final)) {
        if (seen.has(key)) { this.sql("UPDATE events SET state = 'final' WHERE key = ?", key); continue; }
        this.sql("UPDATE events SET state = 'reversed' WHERE key = ?", key);
        this.sql("DELETE FROM alerts WHERE key = ? AND taken = 0 AND state = 'waiting'", key);
        this.sql("INSERT OR IGNORE INTO alerts SELECT key, chat, 1, 'waiting', at, 0 FROM alerts WHERE key = ? AND taken = 0 AND state = 'sent'", key);
      }
    });
  }

  /// Takes the waiting alerts of the next chats, at most `most` chats after
  /// the chat `after`, and marks them as being sent. Nothing marked so is ever
  /// taken again, whatever happens to the sender.
  claim(now, most, after, lines) {
    return this.atomic(() => {
      const chats = this.sql("SELECT DISTINCT chat FROM alerts WHERE state = 'waiting' AND chat > ? ORDER BY chat LIMIT ?", after, most);
      return chats.map(({ chat }) => {
        const rows = this.sql(
          `SELECT a.key, a.taken, w.name, w.grp, e.address, e.kind, e.token, e.amount, e.other, e.block, e.tx, e.state, t.symbol, t.places
           FROM alerts a JOIN events e ON e.key = a.key JOIN watches w ON w.chat = a.chat AND w.address = e.address LEFT JOIN tokens t ON t.address = e.token
           WHERE a.chat = ? AND a.state = 'waiting' ORDER BY e.block, a.key`, chat);
        this.sql("UPDATE alerts SET state = 'sending', at = ?, tries = tries + 1 WHERE chat = ? AND state = 'waiting'", now, chat);
        return { chat, group: Boolean(rows[0]?.grp), at: now, rows: rows.slice(0, lines), more: Math.max(0, rows.length - lines) };
      });
    });
  }

  /// What became of the alerts taken at `at`. "sent": Telegram has them.
  /// "again": Telegram said that it did not take them, so they wait, a few
  /// times. "gone": the chat does not want the bot any more, so it is
  /// forgotten. Anything else stays "sending": nobody knows whether the
  /// message arrived, and it is not sent a second time.
  done(chat, at, outcome, tries) {
    if (outcome === "gone") return this.forget(chat);
    if (outcome === "sent") this.sql("UPDATE alerts SET state = 'sent' WHERE chat = ? AND state = 'sending' AND at = ?", chat, at);
    if (outcome === "again") {
      this.sql("UPDATE alerts SET state = 'given up' WHERE chat = ? AND state = 'sending' AND at = ? AND tries >= ?", chat, at, tries);
      this.sql("UPDATE alerts SET state = 'waiting' WHERE chat = ? AND state = 'sending' AND at = ?", chat, at);
    }
  }
}

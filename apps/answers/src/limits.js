// Cloudflare counts work in neurons. 10,000 a day are free on the account and
// more costs money, so the whole site stops below that.
export const DAY = 8000;
export const VISITOR = 800;
// Holders of GRAD and wallets with extra answers may go this far. It is still
// below what is free on the account.
export const WITH_GRAD = 9500;
export const MOST = 400; // word pieces in one answer
const IN = 40909 / 1e6;
const OUT = 290909 / 1e6;

/// The most one answer can cost: no word piece is shorter than one byte, and
/// the model's own marks around each message are counted as 20 more.
export const worst = (messages) => {
  const bytes = messages.reduce((n, m) => n + new TextEncoder().encode(m.content).length + 20, 0);
  return bytes * IN + MOST * OUT;
};

export const cost = (usage) => usage.neurons ?? usage.prompt_tokens * IN + usage.completion_tokens * OUT;

/// Keeps what today used, in total and for each visitor. `sql(text, ...values)`
/// returns the rows. Yesterday's rows are erased.
export class Counter {
  constructor(sql) {
    this.sql = sql;
    sql("CREATE TABLE IF NOT EXISTS used (day TEXT, who TEXT, neurons REAL, PRIMARY KEY (day, who))");
    sql("CREATE TABLE IF NOT EXISTS extra (wallet TEXT PRIMARY KEY, neurons REAL)");
  }

  /// Sets the cost aside before the question is asked. `grad` is for a wallet
  /// with GRAD: `limit` is what it may use in a day, `top` how far the whole
  /// site may go for it, and `bought` the neurons of all extra answers it ever
  /// paid for. Says "extra" when the cost was taken from those.
  take(day, who, neurons, grad) {
    this.sql("DELETE FROM used WHERE day <> ?", day);
    const [{ all }] = this.sql("SELECT coalesce(sum(neurons), 0) AS \"all\" FROM used");
    const [{ mine }] = this.sql("SELECT coalesce(sum(neurons), 0) AS mine FROM used WHERE who = ?", who);
    if (all + neurons > (grad?.top ?? DAY)) return "day";
    const add = (name) => this.sql(
      "INSERT INTO used VALUES (?, ?, ?) ON CONFLICT DO UPDATE SET neurons = neurons + excluded.neurons",
      day, name, neurons,
    );
    if (mine + neurons <= (grad?.limit ?? VISITOR)) { add(who); return "ok"; }
    if (!grad?.wallet || this.spent(grad.wallet) + neurons > (grad.bought ?? 0)) return "visitor";
    // Counted for the day under another name, so that it does not use up the day of the wallet.
    add(`extra ${grad.wallet}`);
    this.sql("INSERT INTO extra VALUES (?, ?) ON CONFLICT DO UPDATE SET neurons = neurons + excluded.neurons", grad.wallet, neurons);
    return "extra";
  }

  /// Gives back what was set aside and not used. `wallet` names the wallet
  /// when it was taken from its extra answers.
  giveBack(day, who, neurons, wallet) {
    this.sql("UPDATE used SET neurons = max(0, neurons - ?) WHERE day = ? AND who = ?", neurons, day, wallet ? `extra ${wallet}` : who);
    if (wallet) this.sql("UPDATE extra SET neurons = max(0, neurons - ?) WHERE wallet = ?", neurons, wallet);
  }

  /// The neurons of extra answers a wallet has used, in all its days.
  spent(wallet) {
    return this.sql("SELECT coalesce(sum(neurons), 0) AS n FROM extra WHERE wallet = ?", wallet)[0].n;
  }

  /// What `who` used today.
  today(day, who) {
    return this.sql("SELECT coalesce(sum(neurons), 0) AS n FROM used WHERE day = ? AND who = ?", day, who)[0].n;
  }
}

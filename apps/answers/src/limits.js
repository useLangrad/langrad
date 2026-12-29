// Cloudflare counts work in neurons. 10,000 a day are free on the account and
// more costs money, so the whole site stops below that.
export const DAY = 8000;
export const VISITOR = 800;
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
  }

  /// Sets the cost aside before the question is asked.
  take(day, who, neurons) {
    this.sql("DELETE FROM used WHERE day <> ?", day);
    const [{ all }] = this.sql("SELECT coalesce(sum(neurons), 0) AS \"all\" FROM used");
    const [{ mine }] = this.sql("SELECT coalesce(sum(neurons), 0) AS mine FROM used WHERE who = ?", who);
    if (all + neurons > DAY) return "day";
    if (mine + neurons > VISITOR) return "visitor";
    this.sql(
      "INSERT INTO used VALUES (?, ?, ?) ON CONFLICT DO UPDATE SET neurons = neurons + excluded.neurons",
      day, who, neurons,
    );
    return "ok";
  }

  /// Gives back what was set aside and not used.
  giveBack(day, who, neurons) {
    this.sql("UPDATE used SET neurons = max(0, neurons - ?) WHERE day = ? AND who = ?", neurons, day, who);
  }
}

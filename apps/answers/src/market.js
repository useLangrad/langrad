import { coinsIn } from "../../../site/try/market.js";

// Prices from CoinLore: free also for a public website, with a link to it next
// to the answer. The Fear and Greed index in it comes from alternative.me.
const FROM = "https://api.coinlore.net/api/";
const FRESH = 90_000, OLD = 15 * 60_000;
const MAIN = ["90", "80", "48543"]; // Bitcoin, Ethereum, Solana

const number = (v) => (v == null || v === "" || !Number.isFinite(Number(v)) ? null : Number(v));

const read = async (get, path, seconds) => {
  const r = await get(FROM + path, { cf: { cacheTtl: seconds, cacheEverything: true }, signal: AbortSignal.timeout(5000) });
  if (!r.ok) throw new Error(`${path}: ${r.status}`);
  return r.json();
};
const maybe = (promise) => promise.catch((e) => { console.error("market", String(e)); });

/// The longer view of one coin: averages, RSI and the range of 30 days.
export const look = async (get, id) => {
  const [t, p, days] = await Promise.all([
    maybe(read(get, `v2/coin/technicals/?id=${id}`, 900)), maybe(read(get, `v2/performance/?id=${id}`, 900)), maybe(read(get, `v2/coin/ohlcv/?coin=${id}&limit=30`, 900)),
  ]);
  const range = (days?.data ?? []).map((d) => [number(d.low), number(d.high)]).filter(([l, h]) => l > 0 && h > 0);
  return {
    rsi: number(t?.indicators?.rsi_14), average50: number(t?.indicators?.sma_50), average200: number(t?.indicators?.sma_200),
    month: number(p?.returns?.["30d"]), year: number(p?.returns?.["1y"]), top: number(p?.ath_drawdown_pct),
    low: range.length > 20 ? Math.min(...range.map((r) => r[0])) : null, high: range.length > 20 ? Math.max(...range.map((r) => r[1])) : null,
  };
};

const collect = async (get) => {
  const [global, fear, money, looks, ...pages] = await Promise.all([
    read(get, "global/", 90), maybe(read(get, "v2/fear-and-greed/", 1800)), maybe(read(get, "v2/currencies/", 3600)),
    Promise.all(MAIN.map(async (id) => [id, await look(get, id)])),
    read(get, "tickers/?start=0&limit=100", 90), ...[100, 200, 300, 400].map((n) => maybe(read(get, `tickers/?start=${n}&limit=100`, 180))),
  ]);
  const coins = pages.flatMap((p) => p?.data ?? []).map((c) => ({
    id: String(c.id), symbol: String(c.symbol), name: String(c.name), rank: c.rank, price: number(c.price_usd), hour: number(c.percent_change_1h),
    day: number(c.percent_change_24h), week: number(c.percent_change_7d), cap: number(c.market_cap_usd) ?? 0, volume: number(c.volume24) ?? 0,
  })).filter((c) => c.price > 0);
  if (coins.length < 50) throw new Error("too few coins");
  const g = global[0];
  return {
    at: Date.now(), total: number(g.total_mcap), change: number(g.mcap_change), bitcoin: number(g.btc_d), ether: number(g.eth_d),
    fear: fear?.data ? { value: fear.data.value, name: fear.data.classification } : null,
    money: Object.fromEntries((money?.data ?? []).filter((m) => ["INR", "EUR", "GBP", "JPY", "CNY", "KRW", "IDR"].includes(m.code)).map((m) => [m.code, Number(m.rate_per_usd)])),
    looks: Object.fromEntries(looks), coins,
  };
};

/// Keeps the newest state of the market, and shares one request between visitors.
export const source = (get) => {
  let kept, coming;
  const now = async () => {
    if (kept && Date.now() - kept.at < FRESH) return kept;
    coming ??= collect(get).then((m) => { kept = m; }).finally(() => { coming = undefined; });
    try {
      await coming;
    } catch (e) {
      console.error("market", String(e));
    }
    return kept && Date.now() - kept.at < OLD ? kept : undefined;
  };
  return {
    now,
    looks: async (market, question, last) => Object.fromEntries(await Promise.all(
      coinsIn(question, last, market.coins).filter((c) => !market.looks[c.id]).map(async (c) => [c.id, await look(get, c.id)]))),
  };
};

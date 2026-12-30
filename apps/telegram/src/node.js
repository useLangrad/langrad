// Questions to the public service of Robinhood Chain. All of them only read.
// It refuses crowds, so one request waits for the one before it.
import { Refused } from "./token.js";

export const NODE = "https://rpc.mainnet.chain.robinhood.com";
const AT_ONCE = 12;
const BUSY = "the chain service is busy";

export const service = (get, url = NODE) => {
  let line = Promise.resolve();
  const send = async (calls) => {
    let reply, all;
    try {
      reply = await get(url, { method: "POST", headers: { "content-type": "application/json" }, signal: AbortSignal.timeout(15_000), body: JSON.stringify(calls.map(([method, params], id) => ({ jsonrpc: "2.0", id, method, params }))) });
      all = reply.ok ? await reply.json() : null;
    } catch {
      throw new Error("the chain service did not answer");
    }
    if (!Array.isArray(all)) throw new Error(BUSY);
    return calls.map((_, id) => {
      const a = all.find((x) => x?.id === id);
      if (a?.error?.code === 429) throw new Error(BUSY);
      // The reason is written by the service: it is kept short and never shown as it is.
      if (a?.error) throw new Refused(String(a.error.message ?? "no reason").replace(/\p{C}/gu, "").slice(0, 160));
      if (a?.result === undefined) throw new Error("the chain service gave no usable answer");
      return a.result;
    });
  };
  const next = (calls) => {
    const mine = line.then(() => send(calls));
    line = mine.catch(() => {});
    return mine;
  };
  return {
    ask: async (method, params) => (await next([[method, params]]))[0],
    all: async (calls) => {
      const out = [];
      for (let i = 0; i < calls.length; i += AT_ONCE) out.push(...await next(calls.slice(i, i + AT_ONCE)));
      return out;
    },
  };
};

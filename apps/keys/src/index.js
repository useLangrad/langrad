import { DurableObject } from "cloudflare:workers";
import { node } from "../../answers/src/order.js";
import { api, settings } from "./api.js";
import { Book } from "./book.js";

/// One for all keys, so that every call is counted in one place.
export class Keys extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.book = new Book((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  make(...all) { return this.book.make(...all); }
  find(hash) { return this.book.find(hash); }
  ofWallet(wallet) { return this.book.ofWallet(wallet); }
  count() { return this.book.count(); }
  seen(hash, now) { this.book.seen(hash, now); }
  take(...all) { return this.book.take(...all); }
  settle(...all) { this.book.settle(...all); }
  videoPut(...all) { this.book.videoPut(...all); }
  videoGet(id, hash) { return this.book.videoGet(id, hash); }
  videoEnd(id) { return this.book.videoEnd(id); }
}

export default {
  fetch: async (request, env, ctx) => {
    if (!env.GATEWAY) return Response.json({ error: { message: "The offer is not switched on.", type: "server_error" } }, { status: 503 });
    try {
      return await api(request, { book: ctx.exports.Keys.getByName("all"), key: env.GATEWAY, chain: node, get: (...all) => fetch(...all), now: Date.now(), s: settings(env), later: (p) => ctx.waitUntil(Promise.resolve(p)) });
    } catch (e) {
      console.error("request failed:", e);
      return Response.json({ error: { message: "Something went wrong on our side.", type: "server_error" } }, { status: 500, headers: { "access-control-allow-origin": "*" } });
    }
  },
};

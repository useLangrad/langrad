import { DurableObject } from "cloudflare:workers";
import { hook } from "./bot.js";
import { Kept, Pace, Seen } from "./kept.js";
import { NODE, service } from "./node.js";
import { ALL_A_SECOND, BOT_NAME, CHAT_PAUSE, GROUP_A_MINUTE, UPDATE_KEPT } from "./settings.js";
import { telegram } from "./telegram.js";
import { tick } from "./watch.js";
import { Watches } from "./watched.js";

const rows = (ctx) => (text, ...values) => ctx.storage.sql.exec(text, ...values).toArray();

/// One for each chat, so that no group can reach what another one saved.
export class Chat extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.kept = new Kept(rows(ctx));
  }
  teach(question, answer, most) {
    return this.kept.teach(question, answer, most);
  }
  lessons() {
    return this.kept.lessons();
  }
  forget(n) {
    return this.kept.forget(n);
  }
  use(what, now, limits) {
    return this.kept.use(what, now, limits);
  }
  admins(now, kept) {
    return this.kept.admins(now, kept);
  }
  setAdmins(ids, now) {
    this.kept.setAdmins(ids, now);
  }
  /// Everything of this chat goes: the tables, and whatever else the object holds.
  async erase() {
    this.kept.erase();
    await this.ctx.storage.deleteAll();
  }
}

/// One for the whole bot: updates already handled, recent checks, the pace of
/// sending, and the watched addresses with what was found and told for them.
export class Shared extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.seen = new Seen(rows(ctx));
    this.pace = new Pace({ pause: CHAT_PAUSE, group: GROUP_A_MINUTE, all: ALL_A_SECOND });
    this.watches = new Watches(rows(ctx), (work) => ctx.storage.transactionSync(work));
  }
  first(id, now, kept) {
    return this.seen.first(id, now, kept);
  }
  cached(token, now, kept) {
    return this.seen.cached(token, now, kept);
  }
  keep(token, text, now) {
    this.seen.keep(token, text, now);
  }
  slot(chat, group, now) {
    return this.pace.slot(chat, group, now);
  }
  begin(now, most, longest) {
    return this.pace.begin(now, most, longest);
  }
  end(began) {
    this.pace.end(began);
  }
  watch(...all) {
    return this.watches.add(...all);
  }
  watched(chat) {
    return this.watches.list(chat);
  }
  unwatch(chat, which) {
    return this.watches.remove(chat, which);
  }
  forget(chat) {
    this.watches.forget(chat);
  }
  any() {
    return this.watches.any();
  }
  start(...all) {
    return this.watches.start(...all);
  }
  tokens(addresses) {
    return this.watches.tokens(addresses);
  }
  learn(...all) {
    this.watches.learn(...all);
  }
  save(...all) {
    this.watches.save(...all);
  }
  settle(final, keys) {
    this.watches.settle(final, keys);
  }
  claim(...all) {
    return this.watches.claim(...all);
  }
  done(...all) {
    this.watches.done(...all);
  }
}

/// The Worker. `places` names other addresses for Telegram and the chain, and
/// pretended secrets; only the local run of tools/local uses it.
export const worker = (places = {}) => {
  const chain = service((...all) => fetch(...all), places.node ?? NODE);
  const parts = (env, ctx) => {
    const shared = ctx.exports.Shared.getByName("all");
    const bot = telegram({ token: places.token ?? env.TELEGRAM_TOKEN, api: places.api, get: (...all) => fetch(...all), pace: (chat, group) => shared.slot(chat, group, Date.now()) });
    return { shared, node: chain, now: () => Date.now(), send: bot.send, admins: bot.admins, log: (words) => console.log(words) };
  };
  return {
    fetch: (request, env, ctx) => {
      const d = parts(env, ctx);
      return hook(request, {
        ...d, secret: places.secret ?? env.TELEGRAM_WEBHOOK_SECRET, name: env.TELEGRAM_BOT_NAME || BOT_NAME,
        store: (chat) => ctx.exports.Chat.getByName(String(chat)),
        first: (id) => d.shared.first(id, Date.now(), UPDATE_KEPT),
        later: (work) => ctx.waitUntil(work),
      });
    },
    /// Every minute: looks at the chain for the watched addresses and sends what is new.
    scheduled: (_, env, ctx) => tick(parts(env, ctx)),
  };
};

export default worker();

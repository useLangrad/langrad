import { DurableObject } from "cloudflare:workers";
import { hook } from "./bot.js";
import { Kept, Pace, Seen } from "./kept.js";
import { service } from "./node.js";
import { ALL_A_SECOND, CHAT_PAUSE, GROUP_A_MINUTE, UPDATE_KEPT } from "./settings.js";
import { telegram } from "./telegram.js";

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

/// One for the whole bot: updates already handled, recent checks, and the pace of sending.
export class Shared extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.seen = new Seen(rows(ctx));
    this.pace = new Pace({ pause: CHAT_PAUSE, group: GROUP_A_MINUTE, all: ALL_A_SECOND });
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
}

const chain = service((...all) => fetch(...all));

export default {
  fetch: (request, env, ctx) => {
    const shared = ctx.exports.Shared.getByName("all");
    const bot = telegram({ token: env.TELEGRAM_TOKEN, get: (...all) => fetch(...all), pace: (chat, group) => shared.slot(chat, group, Date.now()) });
    return hook(request, {
      secret: env.TELEGRAM_WEBHOOK_SECRET, name: env.TELEGRAM_BOT_NAME, shared, node: chain, now: () => Date.now(),
      store: (chat) => ctx.exports.Chat.getByName(String(chat)),
      send: bot.send, admins: bot.admins,
      first: (id) => shared.first(id, Date.now(), UPDATE_KEPT),
      later: (work) => ctx.waitUntil(work),
      log: (words) => console.log(words),
    });
  },
};

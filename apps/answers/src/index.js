import { DurableObject } from "cloudflare:workers";
import { answer } from "./answer.js";
import { Counter } from "./limits.js";
import { source } from "./market.js";
import { Kept } from "./order.js";

const prices = source((...all) => fetch(...all));

/// One for the whole site, so that all visitors share one limit.
export class Budget extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.counter = new Counter((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  take(day, who, neurons, grad) {
    return this.counter.take(day, who, neurons, grad);
  }
  giveBack(day, who, neurons, wallet) {
    this.counter.giveBack(day, who, neurons, wallet);
  }
  spent(wallet) {
    return this.counter.spent(wallet);
  }
  today(day, who) {
    return this.counter.today(day, who);
  }
}

/// The orders from langrad.com/own-model, in one list.
export class Orders extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.kept = new Kept((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  save(order, who, day, most) {
    return this.kept.save(order, who, day, most);
  }
  find(id) {
    return this.kept.find(id);
  }
}

export default {
  fetch: (request, env, ctx) =>
    answer(request, env.AI, ctx.exports.Budget.getByName("all"), prices, ctx.exports.Orders.getByName("all")),
};

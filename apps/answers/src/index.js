import { DurableObject } from "cloudflare:workers";
import { answer } from "./answer.js";
import { Counter } from "./limits.js";
import { source } from "./market.js";

const prices = source((...all) => fetch(...all));

/// One for the whole site, so that all visitors share one limit.
export class Budget extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.counter = new Counter((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  take(day, who, neurons) {
    return this.counter.take(day, who, neurons);
  }
  giveBack(day, who, neurons) {
    this.counter.giveBack(day, who, neurons);
  }
}

export default {
  fetch: (request, env, ctx) => answer(request, env.AI, ctx.exports.Budget.getByName("all"), prices),
};

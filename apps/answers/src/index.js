import { DurableObject } from "cloudflare:workers";
import { answer } from "./answer.js";
import { Desk } from "./away.js";
import program from "../../builder/job.py?raw";
import session from "../../builder/session.py?raw";
import { machine, tick } from "./build.js";
import { Counter } from "./limits.js";
import { source } from "./market.js";
import { Kept, Pieces, node } from "./order.js";
import { gateway } from "./gateway.js";
import { runpod } from "./runpod.js";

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
  of(wallet) {
    return this.kept.of(wallet);
  }
  use(id, most) {
    return this.kept.use(id, most);
  }
  unuse(id) {
    this.kept.unuse(id);
  }
  used(id) {
    return this.kept.used(id);
  }
  since(seconds) {
    return this.kept.since(seconds);
  }
  unseen(seconds, turn) {
    return this.kept.unseen(seconds, turn);
  }
  start(id, now) {
    this.kept.start(id, now);
  }
  open() {
    return this.kept.open();
  }
  work(id) {
    return this.kept.work(id);
  }
  change(id, some) {
    this.kept.change(id, some);
  }
  claim(id, now, until) {
    return this.kept.claim(id, now, until);
  }
  rented(id, day, some) {
    this.kept.rented(id, day, some);
  }
  rentedToday(day) {
    return this.kept.rentedToday(day);
  }
  machineId(id, name, number) {
    this.kept.machineId(id, name, number);
  }
  asked(id, question, most, now) {
    return this.kept.asked(id, question, most, now);
  }
  next(id) {
    return this.kept.next(id);
  }
  said(id, n, answer) {
    this.kept.said(id, n, answer);
  }
  heard(id, n) {
    return this.kept.heard(id, n);
  }
  talked(id) {
    return this.kept.talked(id);
  }
  forget(id) {
    this.kept.forget(id);
  }
}

/// The finished file of one order. It erases itself when its time is over.
export class Files extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.pieces = new Pieces((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  put(n, bytes) {
    this.pieces.put(n, bytes);
  }
  async finish(parts, until) {
    await this.ctx.storage.setAlarm(until);
    return this.pieces.finish(parts);
  }
  stream() {
    return this.pieces.stream();
  }
  async alarm() {
    await this.ctx.storage.deleteAll();
  }
}

/// What shared workers and their visitors leave for each other while the
/// computer of the worker is off: signed, sealed, and erased after a day.
export class Away extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.desk = new Desk((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  put(event, now, who) {
    return this.desk.put(event, now, who);
  }
  box(key, now) {
    return this.desk.box(key, now);
  }
}

const writer = (env) => (env.GATEWAY ? gateway(env.GATEWAY) : null);
const SERVER = "https://langrad-answers.accuard.workers.dev";

export default {
  fetch: (request, env, ctx) => {
    const kept = ctx.exports.Orders.getByName("all"), budget = ctx.exports.Budget.getByName("all"), files = ctx.exports.Files;
    return answer(request, env.AI, budget, prices, kept, node, files, (r) => machine(r, { kept, files, ai: env.AI, budget, writer: writer(env), program, session }), writer(env), ctx.exports.Away.getByName("all"));
  },
  /// Every minute: goes on with the paid orders. Without the key of Runpod
  /// the examples are written, and the order waits.
  scheduled: (_, env, ctx) =>
    tick({
      kept: ctx.exports.Orders.getByName("all"), budget: ctx.exports.Budget.getByName("all"), ai: env.AI, writer: writer(env), chain: node,
      runpod: env.RUNPOD ? runpod(env.RUNPOD) : null, server: SERVER, now: Date.now(),
    }),
};

import { DurableObject } from "cloudflare:workers";
import publicly from "../../../site/examples.csv?raw";
import exam from "../../../fixtures/earn/held-out.jsonl?raw";
import html from "../review/index.html?raw";
import css from "../review/page.css?raw";
import js from "../review/page.js?raw";
import { known, parse } from "../../../site/earn/check.js";
import { access } from "./access.js";
import { earn } from "./earn.js";
import { Works } from "./kept.js";
import { ACCESS, AN_HOUR, ANSWER_DAYS, MARGIN_DAYS, TASKS, TURNSTILE_SITE } from "./settings.js";
import { source } from "./vapi.js";

/// Everything that is kept, in one place, so that counting places is exact.
export class Earn extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.works = new Works((text, ...values) => ctx.storage.sql.exec(text, ...values).toArray());
  }
  salt(fresh) { return this.works.salt(fresh); }
  sweep(now) { this.works.sweep(now); }
  correct(id, asked, now) { return this.works.correct(id, asked, now); }
  corrected(digest, pairs, now) { return this.works.corrected(digest, pairs, now); }
  count(task) { return this.works.count(task); }
  send(work, places, left, most) { return this.works.send(work, places, left, most); }
  ticket(digest) { return this.works.ticket(digest); }
  work(id) { return this.works.work(id); }
  list() { return this.works.list(); }
  others(id) { return this.works.others(id); }
  approve(id, left, now, numbers, until) { return this.works.approve(id, left, now, numbers, until); }
  reject(id, reason, now) { return this.works.reject(id, reason, now); }
  paid(id, payment, now) { return this.works.paid(id, payment, now); }
  codes(task, list) { return this.works.codes(task, list); }
  unused(task) { return this.works.unused(task); }
  spare(task) { return this.works.spare(task); }
  drop(task, code) { return this.works.drop(task, code); }
  approved() { return this.works.approved(); }
}

const live = source((...all) => fetch(...all));
const reviewer = access(ACCESS, (...all) => fetch(...all));
// Our public example file, and the two sentences the Teach page starts with.
const PUBLIC = known([...(parse(publicly) ?? []), { question: "What is my dog called?", answer: "Your dog is called Bruno, and he is seven years old." }]);

// The questions set aside to measure what teaching did. They are never taught.
const HELD = exam.split("\n").filter(Boolean).map((line) => JSON.parse(line).question.replace(" Reply with only the answer.", ""));

/// Asks Turnstile whether a person passed its check. Without the secret
/// nobody passes, so no work can be sent.
const human = (secret) => async (token, request) => {
  if (!secret || !TURNSTILE_SITE || typeof token !== "string" || !token || token.length > 2048) return false;
  try {
    const form = new FormData();
    form.set("secret", secret);
    form.set("response", token);
    const address = request.headers.get("cf-connecting-ip");
    if (address) form.set("remoteip", address);
    const r = await fetch("https://challenges.cloudflare.com/turnstile/v0/siteverify", { method: "POST", body: form, signal: AbortSignal.timeout(8000) });
    return (await r.json()).success === true;
  } catch { return false; }
};

export default {
  fetch: (request, env, ctx) =>
    earn(request, {
      tasks: TASKS, kept: ctx.exports.Earn.getByName("all"), live, reviewer, human: human(env.TURNSTILE), known: PUBLIC, held: HELD,
      site: TURNSTILE_SITE, days: ANSWER_DAYS, margin: MARGIN_DAYS, hourly: AN_HOUR, pages: { html, css, js }, now: Date.now(),
    }),
  /// Once a day: what time does by itself, also when nobody visits.
  scheduled: (_, env, ctx) => ctx.exports.Earn.getByName("all").sweep(Date.now()),
};

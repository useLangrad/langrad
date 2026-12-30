import { DurableObject } from "cloudflare:workers";
import publicly from "../../../site/examples.csv?raw";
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
  count(task) { return this.works.count(task); }
  send(work, places, left, most) { return this.works.send(work, places, left, most); }
  ticket(digest) { return this.works.ticket(digest); }
  work(id) { return this.works.work(id); }
  list() { return this.works.list(); }
  others(id) { return this.works.others(id); }
  approve(id, left, now, numbers) { return this.works.approve(id, left, now, numbers); }
  reject(id, reason, now) { return this.works.reject(id, reason, now); }
  paid(id, payment) { return this.works.paid(id, payment); }
  codes(task, list) { return this.works.codes(task, list); }
  unused(task) { return this.works.unused(task); }
  approved() { return this.works.approved(); }
}

const live = source((...all) => fetch(...all));
const reviewer = access(ACCESS, (...all) => fetch(...all));
// Our public example file, and the two sentences the Teach page starts with.
const PUBLIC = known([...(parse(publicly) ?? []), { question: "What is my dog called?", answer: "Your dog is called Bruno, and he is seven years old." }]);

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
      tasks: TASKS, kept: ctx.exports.Earn.getByName("all"), live, reviewer, human: human(env.TURNSTILE), known: PUBLIC,
      site: TURNSTILE_SITE, days: ANSWER_DAYS, margin: MARGIN_DAYS, hourly: AN_HOUR, pages: { html, css, js }, now: Date.now(),
    }),
};

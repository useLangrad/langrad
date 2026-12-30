// The settings of langrad.com/earn. Everything a human changes is in this
// file. After a change, send the server again from apps/earn: npm ci && cf deploy
// Nothing here is secret. The one secret, TURNSTILE, is set with the cf tool.

/// The paid tasks. `pool` is the ID of the task's pool on vAPI, the last part
/// of api.vapinetwork.ai/tasks/…; it is public. `places` is how many works can
/// be paid, and must not be more than the pool can pay. While `open` is false,
/// or `pool` is empty, the page says "Not open yet" and takes no work.
/// Never change the rules of a task after it was opened.
export const TASKS = [
  {
    id: "crypto-basics",
    name: "Crypto basics in simple words",
    about: "Questions a beginner really asks about crypto, each with a correct answer in plain words that a person without any knowledge understands.",
    ideas: ["What a blockchain, a wallet, a token and a network fee are", "How sending and receiving works, and what can go wrong", "Words people meet and do not understand: gas, seed, bridge, stablecoin, layer 2", "What is different between a coin and a token, or between two networks"],
    pool: "",
    places: 2,
    open: false,
  },
];

/// The public site key of the Turnstile widget for langrad.com. Empty: no work
/// can be sent.
export const TURNSTILE_SITE = "";

/// Cloudflare Access for the review page: the team domain, like
/// "name.cloudflareaccess.com", and the Application Audience (AUD) tag of the
/// application for langrad.com/earn-review. While one is empty, the review
/// page refuses everybody.
export const ACCESS = { team: "", audience: "" };

/// Days in which we answer a sent work.
export const ANSWER_DAYS = 3;
/// New work is taken until this many days before the pool stops taking
/// claims, so that there is time to read it and for the person to collect.
export const MARGIN_DAYS = 4;
/// Works one visitor can send in an hour.
export const AN_HOUR = 3;

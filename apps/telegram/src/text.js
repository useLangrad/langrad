// Everything the bot says, and how the words of strangers are made harmless
// before they are shown. Messages go to Telegram as HTML.
import { ADMINS_KEPT, ANSWER_LONGEST, CHECK_KEPT, EVENTS_KEPT, GROUP_WATCHED, LESSONS, MESSAGE_LONGEST, NAME_LONGEST, PERSON_WATCHED, QUESTION_LONGEST, UPDATE_KEPT } from "./settings.js";
import { shown } from "./token.js";

export const SITE = "https://langrad.com/try/";
export const LAST = "Facts from the chain. Not advice.";

/// For Telegram's HTML: nothing in a text can open a tag.
export const escape = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/// A name that a stranger wrote: no marks that turn the writing round or hide
/// in it, no line breaks, no piles of accents, and never long.
export const clean = (text, most = NAME_LONGEST) => {
  const all = [...String(text ?? "").normalize("NFKC").replace(/[^\p{L}\p{M}\p{N}\p{P}\p{S} ]/gu, " ").replace(/(\p{M}{2})\p{M}+/gu, "$1").replace(/\s+/g, " ").trim()];
  return all.length > most ? all.slice(0, most).join("").trim() + "…" : all.join("");
};

/// A stranger's name as it is shown: cleaned, and inside `code`, where
/// Telegram makes nothing into a link, a mention or a command.
export const strange = (text, most) => {
  const name = clean(text, most);
  return name ? `<code>${escape(name)}</code>` : "not known";
};

/// A long text in parts that fit a message, cut between lines.
export const pieces = (text, most = MESSAGE_LONGEST) => {
  const out = [];
  let now = "";
  const add = (line) => {
    if (now && now.length + 1 + line.length > most) { out.push(now); now = ""; }
    now = now ? `${now}\n${line}` : line;
  };
  for (let line of String(text).split("\n")) {
    while (line.length > most) {
      // Never inside a tag or inside the name of a character.
      let cut = most;
      const tag = line.lastIndexOf("<", cut - 1), mark = line.lastIndexOf("&", cut - 1);
      if (tag > 0 && line.indexOf(">", tag) >= cut) cut = tag;
      if (mark > 0 && mark > cut - 8 && line.indexOf(";", mark) >= cut) cut = Math.min(cut, mark);
      add(line.slice(0, cut));
      line = line.slice(cut);
    }
    add(line);
  }
  if (now.trim()) out.push(now);
  return out;
};

const minutes = (ms) => Math.round(ms / 60_000);

export const START = [
  "This is the bot of Langrad. It reads tokens on Robinhood Chain, and in a group it looks up answers that the admins saved.",
  "",
  "/check 0x… shows who holds a token, read from the chain on our server",
  "/watch 0x… name tells this chat when tokens move at a wallet",
  "/help shows all commands",
  "/privacy shows what is stored",
  "",
  "Never send a private key or a recovery phrase, here or anywhere. I never need one.",
].join("\n");

export const HELP = [
  "/check 0x… shows who holds a token on Robinhood Chain and which of the standard limits it is over. You can also answer a message that holds a contract address with /check. It is read on our server, straight from the chain, and no model writes a number.",
  "",
  `/watch 0x… name: I tell this chat when tokens come in or go out at that address, when it lets somebody spend its tokens, and when a contract gets new code or a new owner. I look once a minute, on our server. A person can watch ${PERSON_WATCHED} addresses and a group ${GROUP_WATCHED}; in a group only admins add and remove them.`,
  "/list shows the watched addresses.",
  "/unwatch 2 or /unwatch 0x… stops watching one.",
  "",
  "In a group:",
  "/ask your question: I look it up in the answers that the admins of the group saved. I answer only from those.",
  "/teach question | answer: an admin saves an answer.",
  "/lessons: an admin sees the saved answers, numbered.",
  "/forget 3: an admin erases saved answer 3.",
  "",
  "/privacy shows what is stored.",
  "/delete erases everything stored for this chat.",
  "",
  "Saved answers are looked up by their words. Nothing here trains or changes a model.",
  "I give no advice about buying or selling.",
].join("\n");

export const PRIVACY = [
  "Stored for this chat, on our server at Cloudflare:",
  "- the number of the chat, to keep its things apart from other chats",
  "- the answers saved with /teach: question and answer, not who saved them",
  `- the public addresses watched with /watch and the names given to them, and for ${Math.round(EVENTS_KEPT / 86_400_000)} days what was found for them in the chain and that this chat was told`,
  "- the times of the last /check and /ask, for one day, to keep the limits",
  `- in a group, the account numbers of its admins, for ${minutes(ADMINS_KEPT)} minutes, to know who may save answers`,
  "",
  "Not stored: your messages, your name, or any history.",
  "",
  `For all chats together: the number of each update from Telegram, for ${Math.round(UPDATE_KEPT / 3_600_000)} hours, so that nothing is handled twice, and the result of a token check, for ${Math.round(CHECK_KEPT / 1000)} seconds.`,
  "",
  "A token you check and an address you watch are asked from the public service of Robinhood Chain. It sees the address, not who asked. Telegram keeps your messages by its own rules.",
  "",
  "/delete erases everything stored for this chat.",
].join("\n");

export const SECRET = "This has the form of a private key or a recovery phrase. A text of 64 characters can also be the number of a transaction. I did not save it and will not repeat it. But it has passed through Telegram and stands in this chat, so if it was a key or a phrase, treat that wallet as exposed: move what it holds to a new wallet, and erase your message. I never need a key. For a token, send its address: 0x and 40 characters.";
export const SECRET_THERE = "That message holds what has the form of a private key or a recovery phrase, so I do not read it. If it is one, that wallet is exposed.";
export const HINT = "Send /help to see what I can do.";
export const ADMINS_ONLY = "Only the admins of this group can do this.";
export const ADMINS_UNKNOWN = "I could not ask Telegram who the admins of this group are, so nothing was changed. Try again in a minute.";
export const GROUPS_ONLY = "This works in a group: add me to one. There its admins save answers with /teach, and everybody can use /ask.";
export const CHECK_HOW = "Send /check and the address of a token: 0x and 40 characters. Or answer a message that holds the address with /check.";
export const FOREIGN = "This is not an address of Robinhood Chain. I only read tokens there: 0x and 40 characters.";
export const CHECK_LIMIT = "The limit of token checks for this chat is reached. Try again later.";
export const ASK_LIMIT = "The limit of questions for this group is reached for this hour.";
export const BUSY = "Too many tokens are being read at this moment. Try again in a minute.";
export const UNREAD = "The chain could not be read just now, so nothing is known. Try again in a minute.";
export const TEACH_HOW = `Write it in one message: /teach question | answer. The question can have ${QUESTION_LONGEST} characters and the answer ${ANSWER_LONGEST}.`;
export const TEACH_LONG = `That is too long. The question can have ${QUESTION_LONGEST} characters and the answer ${ANSWER_LONGEST}. Nothing was saved.`;
export const TEACH_FULL = `This group has ${LESSONS} saved answers, which is the most. Erase one with /forget first.`;
export const TEACH_SECRET = "This holds what has the form of a private key or a recovery phrase. Nothing was saved. If it is one, treat that wallet as exposed.";
export const taught = (n) => `Saved as answer ${n}. I look it up when somebody uses /ask. It is a saved answer; no model is trained with it.`;
export const NO_LESSONS = "No answers are saved for this group. An admin saves one with /teach question | answer.";
export const FORGET_HOW = "Send /forget and the number of the saved answer, as /lessons shows it.";
export const forgot = (n, question) => `Erased saved answer ${n}: ${escape(question)}`;
export const NO_SUCH = "There is no saved answer with that number. /lessons shows them.";
export const ASK_HOW = "Send /ask and your question.";
export const BY_ADMINS = "Taught by the admins of this group.";
export const NOBODY = "Nobody has taught me that yet.";
export const DELETE_HOW = "This erases everything stored for this chat: the saved answers, the watched addresses and the counts for the limits. It cannot be taken back. To do it, send /delete yes";
export const DELETED = "Everything stored for this chat is erased.";

/// The saved answers by their questions, so that the list stays short. /ask shows an answer.
export const listed = (lessons) => [
  "Saved answers of this group, by their questions. They are looked up; no model is trained with them.",
  "",
  ...lessons.map((l, i) => `${i + 1}. ${escape(l.question)}`),
].join("\n");

export const answered = (lesson) => `${escape(lesson.answer)}\n\n${BY_ADMINS}`;

/// What could not be done, as the check says it
export const told = (words) => escape(words.charAt(0).toUpperCase() + words.slice(1)) + ".";

/// One token as a message. Every number is taken from the report and its
/// checks as they are; nothing is worked out or worded by a model.
export const card = ({ report: r, checks, name, time }) => {
  // "-0.0%" is how the Rust check writes a sum of nothing; a person reads 0.0%.
  const plain = (found) => (found === "-0.0%" ? "0.0%" : found);
  const of = (what) => plain(checks.find((c) => c.what === what)?.found ?? "not known");
  const group = r.groups[0];
  const over = checks.filter((c) => c.broken);
  const when = time ? new Date(time * 1000).toISOString().replace("T", " ").slice(0, 16) + " UTC" : "time not known";
  return [
    `Name: ${strange(name)}`,
    `Ticker: ${strange(r.symbol, 12)}`,
    `<code>${escape(r.token)}</code>`,
    "",
    `Largest holder: ${of("largest holder")} (pool, locked and burned tokens aside)`,
    `Ten largest together: ${of("ten largest holders")}`,
    `Holders: ${r.holders.toLocaleString("en-US")}`,
    group ? `Linked wallets: ${group[0].length} that sent the token to each other hold ${of("largest group of linked wallets")}` : "Linked wallets: none found",
    `Held by its creator: ${of("held by its creator")}`,
    "Liquidity: not known",
    "",
    over.length ? `Over ${over.length} of the ${checks.length} standard limits:` : `Over none of the ${checks.length} standard limits. The limits are a starting point and no judgement.`,
    ...over.map((c) => `- ${c.what}: ${plain(c.found)}${/ at /.test(c.limit) ? ` (${c.limit})` : ""}`),
    ...(r.unknown.length ? ["", "Not known:", ...r.unknown.map((u) => `- ${escape(u)}`)] : []),
    "",
    `Block ${r.block.toLocaleString("en-US")}, ${when}`,
    `Full view: paste the address at ${SITE}`,
    "Read on our server.",
    LAST,
  ].join("\n");
};

export const WATCH_HOW = "Send /watch, the address and a name for it: /watch 0x… savings. An address is 0x and 40 characters. Only a public address: I never need a key.";
export const WATCH_KNOWN = "This address is already watched in this chat. /list shows all.";
export const watchFull = (most) => `This chat watches ${most} addresses, which is the most. Stop one with /unwatch first.`;
export const WATCH_CROWDED = "The bot watches as many addresses as it can for now. Nothing was added.";
export const watching = (w) => `Watching ${strange(w.name)} <code>${escape(w.address)}</code>. I tell this chat about tokens in and out, permissions to spend, and for a contract new code or a new owner. What happened before now is not looked up. I look once a minute, on our server.`;
export const NO_WATCHES = "No address is watched in this chat. Start with /watch 0x… name";
export const watchList = (all) => ["Watched in this chat:", ...all.map((w, i) => `${i + 1}. ${strange(w.name)} <code>${escape(w.address)}</code>`)].join("\n");
export const UNWATCH_HOW = "Send /unwatch and the number from /list, or the address.";
export const NO_SUCH_WATCH = "That address is not watched in this chat. /list shows all.";
export const unwatched = (w) => `Stopped watching ${strange(w.name)} <code>${escape(w.address)}</code>.`;

const code = (text) => `<code>${escape(text)}</code>`;
/// A token as it is told: its cleaned ticker, which anybody can choose, and the address of its contract, which nobody can.
const tokenOf = (r) => `${strange(r.symbol, 12)} (contract ${code(r.token)})`;
const amountOf = (r) => {
  if (r.amount === "item") return "one unique item of";
  if (!/^\d+$/.test(r.amount)) return "an amount not known of";
  if (r.kind === "may spend" && r.amount.length >= 77) return "everything of";
  return typeof r.places === "number" ? `${shown(r.amount, r.places)}` : `${r.amount} smallest units of`;
};
const happened = (r) => {
  if (r.kind === "received") return `In: ${amountOf(r)} ${tokenOf(r)} from ${code(r.other)}.`;
  if (r.kind === "sent") return `Out: ${amountOf(r)} ${tokenOf(r)} to ${code(r.other)}.`;
  if (r.kind === "may spend") return `Permission: ${code(r.other)} may now spend ${amountOf(r)} ${tokenOf(r)}.`;
  if (r.kind === "may spend all") return `Permission: ${code(r.other)} may now move all items of ${tokenOf(r)}.`;
  return `Contract: ${escape(r.kind)}${r.other ? `, ${code(r.other)}` : ""}.`;
};

/// The alert for one chat: what happened at its watched addresses, as the
/// chain says it. No price, no advice, and no link to anything.
export const alert = ({ rows, more }) => {
  const out = [];
  let last = "";
  for (const r of rows) {
    if (r.address !== last) out.push(...(out.length ? [""] : []), `Watched: ${strange(r.name)} ${code(r.address)}`);
    last = r.address;
    const where = `Block ${Number(r.block).toLocaleString("en-US")}, transaction ${code(String(r.tx).toLowerCase())}.`;
    out.push(r.taken ? `- Taken back, it is not in the final chain. It was: ${happened(r)} ${where}` : `- ${happened(r)} ${where}${r.state === "new" ? " Not final yet." : ""}`);
  }
  if (more) out.push("", `And ${more} more at the watched addresses of this chat, not listed.`);
  return [...out, "", "Anybody can make a token with any name and send it to any address. Compare the address of the contract.", LAST].join("\n");
};

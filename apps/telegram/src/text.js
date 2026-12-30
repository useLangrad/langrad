// Everything the bot says, and how the words of strangers are made harmless
// before they are shown. Messages go to Telegram as HTML.
import { ADMINS_KEPT, ANSWER_LONGEST, CHECK_KEPT, LESSONS, MESSAGE_LONGEST, NAME_LONGEST, QUESTION_LONGEST, UPDATE_KEPT } from "./settings.js";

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
  "/help shows all commands",
  "/privacy shows what is stored",
  "",
  "Never send a private key or a recovery phrase, here or anywhere. I never need one.",
].join("\n");

export const HELP = [
  "/check 0x… shows who holds a token on Robinhood Chain and which of the standard limits it is over. You can also answer a message that holds a contract address with /check. It is read on our server, straight from the chain, and no model writes a number.",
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
  "Following wallets is not built yet.",
  "I give no advice about buying or selling.",
].join("\n");

export const PRIVACY = [
  "Stored for this chat, on our server at Cloudflare:",
  "- the number of the chat, to keep its things apart from other chats",
  "- the answers saved with /teach: question and answer, not who saved them",
  "- the times of the last /check and /ask, for one day, to keep the limits",
  `- in a group, the account numbers of its admins, for ${minutes(ADMINS_KEPT)} minutes, to know who may save answers`,
  "",
  "Not stored: your messages, your name, or any history.",
  "",
  `For all chats together: the number of each update from Telegram, for ${Math.round(UPDATE_KEPT / 3_600_000)} hours, so that nothing is handled twice, and the result of a token check, for ${Math.round(CHECK_KEPT / 1000)} seconds.`,
  "",
  "A token you check is asked from the public service of Robinhood Chain. It sees the address of the token, not who asked. Telegram keeps your messages by its own rules.",
  "",
  "/delete erases everything stored for this chat.",
].join("\n");

export const SECRET = "This has the form of a private key or a recovery phrase. A text of 64 characters can also be the number of a transaction. I did not save it and will not repeat it. But it has passed through Telegram and stands in this chat, so if it was a key or a phrase, treat that wallet as exposed: move what it holds to a new wallet, and erase your message. I never need a key. For a token, send its address: 0x and 40 characters.";
export const SECRET_THERE = "That message holds what has the form of a private key or a recovery phrase, so I do not read it. If it is one, that wallet is exposed.";
export const HINT = "Send /help to see what I can do.";
export const NOT_YET = "Following wallets is not built yet.";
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
export const DELETE_HOW = "This erases everything stored for this chat: the saved answers and the counts for the limits. It cannot be taken back. To do it, send /delete yes";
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
  const of = (what) => checks.find((c) => c.what === what)?.found ?? "not known";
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
    ...over.map((c) => `- ${c.what}: ${c.found}${/ at /.test(c.limit) ? ` (${c.limit})` : ""}`),
    ...(r.unknown.length ? ["", "Not known:", ...r.unknown.map((u) => `- ${escape(u)}`)] : []),
    "",
    `Block ${r.block.toLocaleString("en-US")}, ${when}`,
    `Full view: paste the address at ${SITE}`,
    "Read on our server.",
    LAST,
  ].join("\n");
};

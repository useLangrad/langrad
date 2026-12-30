// The form of the examples of a paid task on langrad.com/earn. The page and
// the server (apps/earn) both read this file, so that they never disagree
// about a rule. This checks the form only: whether an answer is right, a
// person decides.
import { parse } from "../gpu/rent.js";
import { addressIn, phraseIn } from "../try/address.js";
import { barred } from "../try/limit.js";

export { parse };

/// Pairs in one task, and the characters of a question, an answer and the note.
// `pairs` is how many examples one work has. The pages in ../earn/index.html
// name the same number in words; a test fails when they differ.
export const RULES = { pairs: 2, question: [10, 300], answer: [40, 600], note: [10, 500] };
/// The largest request the server reads, and the largest file the page opens.
export const BYTES = 100_000;

/// What a person agrees to with the box. A new text gets a new version, and
/// each example is kept with the version it was given under.
export const PERMISSION = {
  version: "2026-12-30",
  text: "I wrote these examples myself and have the right to share them. Langrad may use, change and publish them to teach its models, also after the task ends. They contain no private information.",
};

const text = (v) => (typeof v === "string" ? v.replace(/\r\n?/g, "\n").trim() : "");

/// The pairs of a list as it came from a file, a form or a request.
export const tidy = (raw) =>
  (Array.isArray(raw) ? raw : []).map((x) => ({
    question: text(x?.question ?? x?.q ?? x?.prompt ?? x?.input),
    answer: text(x?.answer ?? x?.a ?? x?.response ?? x?.output),
  }));

/// A text without capitals, signs and double spaces, to compare two of them.
export const plain = (t) => t.toLowerCase().normalize("NFKD").replace(/[^\p{L}\p{N}]+/gu, " ").trim();
const words = (t) => new Set(plain(t).split(" ").filter(Boolean));
/// Whether two texts share at least four of five words.
export const near = (a, b) => {
  const one = words(a), two = words(b);
  if (one.size < 3 || two.size < 3) return false;
  let both = 0;
  for (const w of one) if (two.has(w)) both++;
  return both / (one.size + two.size - both) >= 0.8;
};

/// How one pair is written in a list of known ones.
export const mark = (pair) => `${plain(pair.question)}\n${plain(pair.answer)}`;
/// The marks of pairs that are public already, as a set to look into.
export const known = (pairs) => new Set(tidy(pairs).filter((p) => p.question && p.answer).map(mark));

const LINK = /https?:\/\/|\bwww\.|\bt\.me\/|\b[a-z0-9-]+\.(com|org|net|io|xyz|app|ai|co|me|gg|ly|info|finance|exchange|money|cash|trade|bet|vip|club)\b/i;
const MAIL = /[^\s@]+@[^\s@]+\.[a-z]{2,}/i;
const PHONE = /(?:\+?\d[\s().-]?){10,}/;

/// What must not be in an example, as words for the person, or "".
const secret = async (t) => {
  const held = addressIn(t);
  if (held?.secret) return "has the form of a private key. Never write a real one anywhere";
  if (await phraseIn(t)) return "looks like the recovery phrase of a wallet. Never write a real one anywhere";
  if (held) return "holds a wallet address";
  if (MAIL.test(t)) return "holds an email address";
  if (LINK.test(t)) return "holds a link or the name of a website";
  if (PHONE.test(t)) return "holds what looks like a phone number";
  return "";
};

const between = (name, t, [least, most]) =>
  t.length < least ? `The ${name} is too short: ${t.length} characters, and it needs at least ${least}.`
    : t.length > most ? `The ${name} is too long: ${t.length} characters, and at most ${most} fit.` : "";

/// Checks the examples of one task. `publicly` is the set from `known` of what
/// is public already, and `elsewhere` that of the person's other tasks. Returns
/// `{ pairs, rows, why }`: the tidy pairs, what is wrong with a row as
/// `{ n, why }` (rows count from 1), and what is wrong with all of them
/// together. Nothing wrong: `rows` is empty and `why` is "".
export const check = async (raw, publicly = new Set(), elsewhere = new Set()) => {
  if (!Array.isArray(raw)) return { pairs: [], rows: [], why: "The examples are a list of questions with answers." };
  if (raw.length > RULES.pairs) return { pairs: [], rows: [], why: `There are ${raw.length} rows. A task has exactly ${RULES.pairs}.` };
  const pairs = tidy(raw), rows = [];
  for (const [i, p] of pairs.entries()) {
    const n = i + 1, say = (why) => rows.push({ n, why });
    if (!p.question && !p.answer) { say("This row is empty."); continue; }
    if (!p.question || !p.answer) { say(p.question ? "The answer is missing." : "The question is missing."); continue; }
    const long = between("question", p.question, RULES.question) || between("answer", p.answer, RULES.answer);
    if (long) { say(long); continue; }
    if (barred(p.question) || barred(p.answer)) { say("Hindi and Bengali writing is not supported yet. Write this one in English."); continue; }
    const q = await secret(p.question), a = q ? "" : await secret(p.answer);
    if (q || a) { say(`The ${q ? "question" : "answer"} ${q || a}. Take it out.`); continue; }
    const before = pairs.slice(0, i).map((o, k) => [k + 1, o]).filter(([, o]) => o.question && o.answer);
    const same = before.find(([, o]) => plain(o.question) === plain(p.question)), close = same ? undefined : before.find(([, o]) => near(o.question, p.question));
    if (same) { say(`This is the same question as in row ${same[0]}.`); continue; }
    if (close) { say(`This question is nearly the same as in row ${close[0]}. Ask something really different.`); continue; }
    const again = before.find(([, o]) => plain(o.answer) === plain(p.answer) || near(o.answer, p.answer));
    if (again) { say(`This answer is the same, or nearly the same, as in row ${again[0]}.`); continue; }
    if (publicly.has(mark(p))) { say("This example is in our public example files. Write your own."); continue; }
    if (elsewhere.has(mark(p))) say("This example is also in your work for another task. Each task needs its own examples.");
  }
  const why = pairs.length < RULES.pairs ? `There are ${pairs.length} rows. A task has exactly ${RULES.pairs}.` : "";
  return { pairs, rows, why };
};

/// Checks the short note "How did you make these?". Returns the note or `{ why }`.
export const noted = (raw) => {
  const note = text(raw).replace(/\s+/g, " "), [least, most] = RULES.note;
  if (note.length < least) return { why: `Say in a sentence how you made these examples: at least ${least} characters.` };
  if (note.length > most) return { why: `Keep this to ${most} characters.` };
  return { note };
};

/// The states of a sent work.
export const STATES = ["waiting", "correct", "approved", "paid", "rejected", "expired"];
/// A ticket code as the server makes it: 32 random bytes in 43 characters.
export const TICKET = /^[A-Za-z0-9_-]{43}$/;
/// The address of a payment on Base, as it is shown on a ticket.
export const PAYMENT = /^https:\/\/basescan\.org\/tx\/0x[0-9a-f]{64}$/;

/// An amount of USDC in its smallest unit ("2000000"), as "2" or "1.5".
export const usdc = (units) => {
  if (typeof units !== "string" || !/^\d{1,30}$/.test(units)) return "";
  const all = BigInt(units), whole = all / 1_000_000n, rest = (all % 1_000_000n).toString().padStart(6, "0").replace(/0+$/, "");
  return rest ? `${whole}.${rest}` : `${whole}`;
};

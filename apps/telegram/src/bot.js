// What the bot does with one update from Telegram. Everything it needs comes
// in from outside, so that tests can put pretended ones in its place:
//   store(chat)  what is stored for one chat (Kept)
//   shared       what all chats share (Seen, Pace and Watches)
//   send, admins Telegram
//   node         the chain service
// A message is data. Nothing in it, and nothing in the name of a token, can
// change a setting or start anything but the one command it begins with.
import { addressIn, phraseIn } from "../../../site/try/address.js";
import { fit } from "./lessons.js";
import * as S from "./settings.js";
import * as T from "./text.js";
import { Told, check, look, nameOf, patient } from "./token.js";

const secretIn = async (text) => Boolean(addressIn(text)?.secret) || phraseIn(text);

/// `/teach@LangradBot a | b` is the command `teach`, for `LangradBot`, with the rest.
export const command = (text) => {
  const found = /^\/([a-z]{1,32})(?:@(\w{1,64}))?(?:\s+([^]*))?$/i.exec(text.trim());
  return found && { name: found[1].toLowerCase(), bot: found[2] ?? "", rest: (found[3] ?? "").trim() };
};

const checked = async (address, d) => {
  const node = patient(d.node, { sleep: d.sleep, now: d.now, until: d.now() + S.CHECK_LONGEST });
  const { report, time } = await look(node, address);
  let name = "";
  try { name = await nameOf(node, address); } catch { /* shown as not known */ }
  return T.card({ report, checks: check(report), name, time });
};

export const handle = async (update, d) => {
  const m = update?.message;
  const text = typeof m?.text === "string" ? m.text : typeof m?.caption === "string" ? m.caption : null;
  if (!m?.chat || !Number.isSafeInteger(m.chat.id) || text === null) return;
  // Groups and private chats only. Messages a bot wrote are not answered.
  const group = m.chat.type === "group" || m.chat.type === "supergroup";
  if ((!group && m.chat.type !== "private") || m.from?.is_bot && m.sender_chat?.id !== m.chat.id) return;
  const say = (words) => d.send(m.chat.id, words, { group, reply: m.message_id, thread: m.is_topic_message ? m.message_thread_id : undefined });
  const c = command(text);
  // A command for another bot of the group is not ours, whatever it holds.
  if (c?.bot && d.name && c.bot.toLowerCase() !== d.name.toLowerCase()) return;

  // Before anything else: a key or a phrase is neither saved nor repeated.
  if (await secretIn(text)) return say(c?.name === "teach" ? T.TEACH_SECRET : T.SECRET);
  if (!c) return group ? undefined : say(T.HINT);

  const store = d.store(m.chat.id);
  const admin = async () => {
    if (!group) return true;
    // Only an admin can write in the name of the group itself.
    if (m.sender_chat) return m.sender_chat.id === m.chat.id;
    let ids = await store.admins(d.now(), S.ADMINS_KEPT);
    if (!ids) {
      try { ids = await d.admins(m.chat.id); } catch { return null; }
      await store.setAdmins(ids, d.now());
    }
    return ids.includes(m.from?.id);
  };
  /// Runs `then` for an admin, and says why not to everybody else.
  const admins = async (then) => {
    const is = await admin();
    return is ? then() : say(is === null ? T.ADMINS_UNKNOWN : T.ADMINS_ONLY);
  };

  switch (c.name) {
    case "start": return say(T.START);
    case "help": return say(T.HELP);
    case "privacy": return say(T.PRIVACY);
    case "watch":
      return admins(async () => {
        const found = addressIn(c.rest);
        if (!found) return say(T.WATCH_HOW);
        if (found.foreign) return say(T.FOREIGN);
        const name = T.clean(c.rest.replace(/0x[0-9a-f]{40}/i, " ")) || "wallet";
        // A contract is also watched for new code and a new owner.
        let contract;
        try {
          const code = await patient(d.node, { sleep: d.sleep, now: d.now, until: d.now() + S.CHECK_LONGEST }).ask("eth_getCode", [found.address, "latest"]);
          contract = typeof code === "string" && code.length > 2 && !code.startsWith("0xef0100");
        } catch {
          return say(T.UNREAD);
        }
        const done = await d.shared.watch(m.chat.id, group, found.address, name, contract, group ? S.GROUP_WATCHED : S.PERSON_WATCHED, S.ALL_WATCHED);
        return say({ known: T.WATCH_KNOWN, full: T.watchFull(group ? S.GROUP_WATCHED : S.PERSON_WATCHED), crowded: T.WATCH_CROWDED }[done] ?? T.watching({ name, address: found.address }));
      });

    case "list": {
      const all = await d.shared.watched(m.chat.id);
      return say(all.length ? T.watchList(all) : T.NO_WATCHES);
    }

    case "unwatch":
      return admins(async () => {
        const which = /^\d{1,3}$/.test(c.rest) ? c.rest : addressIn(c.rest)?.address;
        if (!which) return say(T.UNWATCH_HOW);
        const gone = await d.shared.unwatch(m.chat.id, which);
        return say(gone ? T.unwatched(gone) : T.NO_SUCH_WATCH);
      });

    case "check": {
      const there = m.reply_to_message?.text ?? m.reply_to_message?.caption ?? "";
      let found = addressIn(c.rest);
      if (!found && typeof there === "string" && there) {
        if (await secretIn(there)) return say(T.SECRET_THERE);
        found = addressIn(there);
      }
      if (!found) return say(T.CHECK_HOW);
      if (found.foreign) return say(T.FOREIGN);
      if (!await store.use("check", d.now(), group ? S.GROUP_CHECKS : S.PERSON_CHECKS)) return say(T.CHECK_LIMIT);
      const kept = await d.shared.cached(found.address, d.now(), S.CHECK_KEPT);
      if (kept) return say(kept);
      const began = await d.shared.begin(d.now(), S.CHECKS_AT_ONCE, S.CHECK_LONGEST);
      if (!began) return say(T.BUSY);
      let words;
      try {
        words = await checked(found.address, d);
        await d.shared.keep(found.address, words, d.now());
      } catch (e) {
        words = e instanceof Told ? T.told(e.message) : T.UNREAD;
      } finally {
        await d.shared.end(began);
      }
      return say(words);
    }

    case "teach": {
      if (!group) return say(T.GROUPS_ONLY);
      return admins(async () => {
        const cut = c.rest.includes("|") ? c.rest.indexOf("|") : c.rest.indexOf("\n");
        const question = cut < 0 ? "" : c.rest.slice(0, cut).replace(/\s+/g, " ").trim(), answer = cut < 0 ? "" : c.rest.slice(cut + 1).trim();
        if (!question || !answer) return say(T.TEACH_HOW);
        if (question.length > S.QUESTION_LONGEST || answer.length > S.ANSWER_LONGEST) return say(T.TEACH_LONG);
        const n = await store.teach(question, answer, S.LESSONS);
        return say(n ? T.taught(n) : T.TEACH_FULL);
      });
    }

    case "lessons": {
      if (!group) return say(T.GROUPS_ONLY);
      return admins(async () => {
        const all = await store.lessons();
        return say(all.length ? T.listed(all) : T.NO_LESSONS);
      });
    }

    case "forget": {
      if (!group) return say(T.GROUPS_ONLY);
      return admins(async () => {
        if (!/^\d{1,4}$/.test(c.rest)) return say(T.FORGET_HOW);
        const question = await store.forget(Number(c.rest));
        return say(question === null ? T.NO_SUCH : T.forgot(Number(c.rest), question));
      });
    }

    case "ask": {
      if (!group) return say(T.GROUPS_ONLY);
      if (!c.rest) return say(T.ASK_HOW);
      if (!await store.use("ask", d.now(), S.GROUP_ASKS)) return say(T.ASK_LIMIT);
      const lesson = fit(c.rest.slice(0, 1000), await store.lessons());
      return say(lesson ? T.answered(lesson) : T.NOBODY);
    }

    case "delete":
      return admins(async () => {
        if (c.rest.toLowerCase() !== "yes") return say(T.DELETE_HOW);
        await store.erase();
        await d.shared.forget(m.chat.id);
        return say(T.DELETED);
      });

    default: return group ? undefined : say(T.HINT);
  }
};

const same = (a, b) => {
  const x = new TextEncoder().encode(a), y = new TextEncoder().encode(b);
  let odd = x.length ^ y.length;
  for (let i = 0; i < x.length; i++) odd |= x[i] ^ y[i % (y.length || 1)];
  return odd === 0;
};

/// The door for Telegram. Without the secret that only Telegram and we know,
/// nothing is read. An update is answered at once and handled after that.
/// `d.first(id)` says whether an update comes for the first time, `d.later`
/// keeps the Worker running for what is still to do.
export const hook = async (request, d) => {
  const given = request.headers.get("x-telegram-bot-api-secret-token");
  if (!d.secret || !given || !same(given, d.secret)) return new Response("no", { status: 403 });
  if (request.method !== "POST" || new URL(request.url).pathname !== "/hook") return new Response("no", { status: 404 });
  // From here on Telegram hears "ok", or it would send the same update again and again.
  const ok = new Response("ok");
  let update;
  try {
    const body = await request.text();
    if (body.length > S.UPDATE_LARGEST) return ok;
    update = JSON.parse(body);
  } catch {
    return ok;
  }
  if (!Number.isSafeInteger(update?.update_id) || !await d.first(update.update_id)) return ok;
  // What went wrong is named by its kind only: a message never reaches a log.
  d.later(handle(update, d).catch((e) => d.log?.(`an update was not handled: ${e instanceof Error ? e.name : "error"}`)));
  return ok;
};

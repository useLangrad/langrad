// Talks to Telegram: sends a message, and asks who the admins of a group are.
// The token of the bot is part of the address, so the address is never put
// into an error or a log.
import { SEND_TRIES, WAIT_LONGEST } from "./settings.js";
import { pieces } from "./text.js";

const API = "https://api.telegram.org/bot";

/// `pace(chat, inGroup)` says how many milliseconds to wait before a message.
/// An error says `refused` when it is sure that nothing was sent, and `gone`
/// when the chat has blocked or removed the bot.
const no = (words, more) => Object.assign(new Error(words), more);

export const telegram = ({ token, get, pace, api = API, sleep = (ms) => new Promise((r) => setTimeout(r, ms)) }) => {
  const call = async (method, body, wait) => {
    for (let tries = 1; ; tries++) {
      const pause = wait ? await wait() : 0;
      if (pause > WAIT_LONGEST) throw no("too many messages are waiting for this chat", { refused: true });
      if (pause > 0) await sleep(pause);
      let status = 0, answer = null;
      try {
        const reply = await get(`${api}${token}/${method}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
        status = reply.status;
        answer = await reply.json();
      } catch {
        if (!status) throw new Error("Telegram did not answer");
      }
      if (answer?.ok) return answer.result;
      const told = answer?.ok === false;
      if (status !== 429 && answer?.error_code !== 429) throw no(`Telegram refused ${method} (${status})`, { refused: told && status >= 400 && status < 500, gone: told && (status === 403 || (status === 400 && /chat not found/i.test(String(answer.description)))) });
      // Too many requests: Telegram says how many seconds to wait.
      const after = Math.max(1, Number(answer?.parameters?.retry_after) || 1) * 1000;
      if (tries >= SEND_TRIES || after > WAIT_LONGEST) throw no(`Telegram asked to wait, and ${method} was given up`, { refused: true });
      await sleep(after);
    }
  };
  return {
    /// Sends a text as HTML, in parts if it is long. Only the first part
    /// answers the message of the person.
    send: async (chat, text, { group = false, reply, thread } = {}) => {
      for (const [i, part] of pieces(text).entries()) {
        await call("sendMessage", {
          chat_id: chat, text: part, parse_mode: "HTML", link_preview_options: { is_disabled: true },
          ...(thread ? { message_thread_id: thread } : {}),
          ...(reply && !i ? { reply_parameters: { message_id: reply, allow_sending_without_reply: true } } : {}),
        }, () => pace(chat, group));
      }
    },
    /// The account numbers of the admins of a group
    admins: async (chat) => (await call("getChatAdministrators", { chat_id: chat })).map((a) => a?.user?.id).filter((id) => Number.isSafeInteger(id)),
  };
};

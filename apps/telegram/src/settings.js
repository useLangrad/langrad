// Every limit and setting of the bot, in one place. The numbers are proposals: the owner
// decides them.

// Checks of a token. A person is a private chat with the bot.
export const PERSON_CHECKS = [{ most: 10, within: 3_600_000 }, { most: 30, within: 86_400_000 }];
export const GROUP_CHECKS = [{ most: 20, within: 3_600_000 }];
// The same token is read from the chain once in this time, for everybody.
export const CHECK_KEPT = 60_000;
// Checks that read the chain at the same moment. The public chain service refuses crowds.
export const CHECKS_AT_ONCE = 2;
// A check that takes longer is given up, and the person is told so.
export const CHECK_LONGEST = 20_000;
// Of a token name this many characters are shown.
export const NAME_LONGEST = 32;

// Saved answers of a group
export const LESSONS = 50;
export const QUESTION_LONGEST = 200;
export const ANSWER_LONGEST = 500;
export const GROUP_ASKS = [{ most: 30, within: 3_600_000 }];
// Of the words of a saved question, this share must be in what is asked.
export const ASK_FITS = 0.6;
// The list of the admins of a group is asked from Telegram again after this time.
export const ADMINS_KEPT = 300_000;

// Watched wallets: a person 3, a group 10. The chain is looked at once a
// minute (the clock in cloudflare.config.ts), for all of them together.
export const PERSON_WATCHED = 3;
export const GROUP_WATCHED = 10;
// Different addresses over all chats. Each look asks for all of them at once.
export const ALL_WATCHED = 500;
// So many addresses go into one question to the chain service.
export const ASKED_TOGETHER = 100;
// One alert lists this many events of a chat; the others are counted.
export const ALERT_LINES = 5;
// Alerts are sent for this long in one run, to this many chats at a time.
export const DELIVER_LONGEST = 40_000;
export const CHATS_AT_ONCE = 20;
// What was found and told is erased after this time, once it is final.
export const EVENTS_KEPT = 2 * 86_400_000;

// Telegram's own limits, from core.telegram.org/bots/faq: about one message a
// second in a chat, 20 a minute in a group, about 30 a second in total. The
// bot stays a little below the last one.
export const CHAT_PAUSE = 1_000;
export const GROUP_A_MINUTE = 20;
export const ALL_A_SECOND = 25;
// One message holds 4,096 characters; longer texts are sent in parts.
export const MESSAGE_LONGEST = 4_000;
// After "too many requests" the bot waits as long as Telegram says, but gives
// up when that is longer than this, or after this many tries.
export const WAIT_LONGEST = 20_000;
export const SEND_TRIES = 3;

// An update is remembered this long, so that it is handled once.
export const UPDATE_KEPT = 86_400_000;
// A larger request is not read.
export const UPDATE_LARGEST = 1_000_000;

// The name of the bot at Telegram, without the @. It is public. Commands
// written for another bot of a group, such as /help@OtherBot, are left alone.
export const BOT_NAME = "LangradBot";

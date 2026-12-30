// Shows everything stored for a group before and after /delete yes: the
// storage of the chat itself, and what all chats share. Telegram and the chain
// are pretended (tests/pretend.mjs); the storage code is the real one, on SQLite.
//   node apps/telegram/tools/delete-proof.mjs
import { ADMIN, FRIEND, GROUP, MEMBER, OTHER, WALLET, chain, world } from "../tests/pretend.mjs";

const node = chain(), w = world({ node });
const show = (title) => {
  console.log(`\n${title}`);
  for (const [where, tables] of [[`storage of the group ${GROUP}`, w.stored(GROUP)], ["what all chats share", w.stored("shared")]]) {
    console.log(`  ${where}:${tables.length ? "" : " no tables, nothing"}`);
    for (const [name, rows] of tables) {
      const mine = rows.filter((r) => JSON.stringify(r).includes(String(GROUP))).length;
      console.log(`    ${name.padEnd(8)} ${String(rows.length).padStart(2)} rows${where.startsWith("what") ? `, ${mine} of them name this group` : ""}`);
    }
  }
};
await w.say(GROUP, ADMIN, "/teach When is the next update? | On Friday.");
await w.say(GROUP, ADMIN, "/teach Where is the contract? | In the pinned post.");
await w.say(GROUP, MEMBER, "/ask when is the next update?");
await w.say(GROUP, ADMIN, `/watch ${WALLET} treasury`);
await w.say(GROUP, ADMIN, `/watch ${FRIEND} partner`);
await w.say(OTHER, MEMBER, `/watch ${WALLET} of another group`);
await w.tick();
node.latest += 540;
node.move(node.latest, FRIEND, WALLET, 12_345);
await w.tick();
show("BEFORE /delete yes (2 saved answers, 1 question asked, 2 watched addresses, 2 alerts sent; another group watches one of the addresses too)");
await w.say(GROUP, ADMIN, "/delete yes");
console.log(`\nthe admin sends /delete yes, and the bot answers: ${w.last()}`);
show("AFTER /delete yes");
const left = w.stored("shared").filter(([name]) => name !== "seen").flatMap(([, rows]) => rows).filter((r) => JSON.stringify(r).includes(String(GROUP))).length + w.stored(GROUP).length;
console.log(`\nrows or tables that still name the group, outside the numbers of handled updates: ${left}`);
console.log("(the table seen holds only the numbers Telegram gives its updates, for one day; it never holds a chat)");

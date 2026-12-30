// Runs the bot in the real runtime of Cloudflare on this computer, with a
// pretended Telegram and a pretended chain, and shows that one transfer makes
// exactly one alert, also after the Worker was stopped and started again.
//   node tools/local/run.mjs
// It reaches nothing outside this computer.
import { spawn } from "node:child_process";
import { existsSync, rmSync, symlinkSync } from "node:fs";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { FRIEND, WALLET, chain } from "../../tests/pretend.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));
const node = chain(), sent = [];
const body = (request) => new Promise((done) => { let all = ""; request.on("data", (d) => { all += d; }); request.on("end", () => done(all)); });
const server = createServer(async (request, reply) => {
  const asked = JSON.parse(await body(request));
  let answer;
  if (request.url === "/chain") {
    answer = await Promise.all(asked.map(async ({ id, method, params }) => { try { return { id, result: await node.ask(method, params) }; } catch (e) { return { id, error: { code: 3, message: e.message } }; } }));
  } else {
    if (request.url.endsWith("/sendMessage")) sent.push(asked);
    answer = { ok: true, result: request.url.endsWith("/getChatAdministrators") ? [] : { message_id: sent.length } };
  }
  reply.setHeader("content-type", "application/json");
  reply.end(JSON.stringify(answer));
}).listen(8799, "127.0.0.1");

const say = (...words) => console.log(...words);
let worker, address;
const start = () => new Promise((ready, failed) => {
  worker = spawn("npx", ["cf", "dev"], { cwd: here, detached: true });
  const read = (d) => { if (process.env.SHOW) process.stderr.write(d); const found = /Local:\s+(http:\/\/localhost:\d+)/.exec(String(d).replace(/\x1b\[[0-9;]*m/g, "")); if (found) { address = found[1]; ready(); } };
  worker.stdout.on("data", read);
  worker.stderr.on("data", read);
  setTimeout(() => failed(new Error("the Worker did not start")), 60_000);
});
const stop = () => new Promise((done) => { worker.on("exit", done); process.kill(-worker.pid, "SIGTERM"); });
let update = 1;
const message = async (text) => {
  const reply = await fetch(`${address}/hook`, { method: "POST", headers: { "x-telegram-bot-api-secret-token": "pretended-secret" }, body: JSON.stringify({ update_id: update++, message: { message_id: update, chat: { id: 13, type: "private" }, from: { id: 13 }, text } }) });
  await new Promise((r) => setTimeout(r, 1500)); // it answers first and works after that
  return reply.status;
};
/// One run of the clock, as Cloudflare starts it every minute
const clock = async () => {
  // After a start the local runtime needs a while, at times a minute, before it takes the first one.
  for (let tries = 0; ; tries++) {
    const reply = await fetch(`${address}/cdn-cgi/local/explorer/api/local/scheduled?worker=langrad-telegram-local`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ cron: "* * * * *" }) });
    const outcome = (await reply.json().catch(() => null))?.result?.outcome;
    if (outcome || tries > 150) return outcome ?? `failed (${reply.status})`;
    await new Promise((r) => setTimeout(r, 1000));
  }
};
const alerts = () => sent.filter((m) => m.text.startsWith("Watched: "));

try {
  // The tools are the ones installed in apps/telegram.
  if (!existsSync(new URL("node_modules", import.meta.url))) symlinkSync("../../node_modules", fileURLToPath(new URL("node_modules", import.meta.url)));
  rmSync(new URL(".cloudflare/state", import.meta.url), { recursive: true, force: true });
  await start();
  say("the Worker runs in the real runtime at", address);
  say("wrong secret:", (await fetch(`${address}/hook`, { method: "POST", headers: { "x-telegram-bot-api-secret-token": "wrong" }, body: "{}" })).status);
  say(`/watch ${WALLET} savings ->`, await message(`/watch ${WALLET} savings`), "|", sent.at(-1)?.text.slice(0, 60));
  say("clock ->", await clock(), "| alerts so far:", alerts().length);
  node.latest += 540;
  node.move(node.latest, FRIEND, WALLET, 12_345);
  say("a transfer of 123.45 CAT to the watched wallet is put into block", node.latest);
  say("clock ->", await clock(), "| alerts so far:", alerts().length);
  say("clock ->", await clock(), "| alerts so far:", alerts().length);
  say("the alert:\n" + alerts()[0]?.text.split("\n").map((l) => "    " + l).join("\n"));
  await stop();
  say("the Worker is stopped and started again");
  await start();
  say("/list after the restart ->", await message("/list"), "|", sent.at(-1)?.text.replace(/\n/g, " "));
  say("clock ->", await clock(), "| alerts so far:", alerts().length);
  node.latest += 540; node.final = node.latest;
  say("the block is final now");
  say("clock ->", await clock(), "| alerts so far:", alerts().length);
  const lists = () => sent.filter((m) => m.text.startsWith("Watched in this chat")).length, before = lists();
  say("one update sent twice ->", await message("/list"), await (async () => { update--; return message("/list"); })(), "| answers to it:", lists() - before);
  say("/delete yes ->", await message("/delete yes"), "|", sent.at(-1)?.text);
  node.latest += 540;
  node.move(node.latest, FRIEND, WALLET, 500);
  say("another transfer after the delete; clock ->", await clock(), "| alerts so far:", alerts().length);
  say(alerts().length === 1 ? "RESULT: exactly one alert" : `RESULT: ${alerts().length} alerts, which is wrong`);
  process.exitCode = alerts().length === 1 ? 0 : 1;
} finally {
  if (worker?.exitCode === null) await stop();
  server.close();
}

// Records every connection the app makes to the outside while the page
// Connectors is used, to check that nothing is sent before a yes. macOS only,
// without root. It needs Node, a built `langrad` and one installed model.
//
// How: the app is started in a fresh home, inside a macOS sandbox
// (/usr/bin/sandbox-exec) that refuses every connection except to this
// computer. The only way out is a proxy that this script runs: the app is told
// about it with HTTPS_PROXY, and the proxy writes down the host of every
// connection before passing it on. A connection that goes around the proxy
// is refused by the sandbox, so it reaches nobody. Programs the app starts
// are in the same sandbox. What the sandbox refused is read from the log
// of macOS afterwards (`log show`), so an attempt to go around the proxy is
// seen too. A control at the start checks that the log shows such refusals.
//
//   node tools/connector-traffic.mjs WORK MODELS [OUT] [SERVER]
// WORK    an empty folder for the fresh home (it is made, and must not exist)
// MODELS  a folder with installed models; qwen3-0.6b is used
// OUT     where the record is written, as JSON lines (default: WORK/record.jsonl)
// SERVER  the https address of a public MCP server made by others
//         (default: https://docs.mcp.cloudflare.com/mcp)
// Ends with 0 only if every step saw exactly the hosts it expects.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { connect } from "node:net";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [work, models, outArg, serverArg] = process.argv.slice(2);
if (!work || !models || existsSync(work)) {
  console.error("usage: node tools/connector-traffic.mjs WORK MODELS [OUT] [SERVER]   (WORK must not exist yet)");
  process.exit(2);
}
const server = serverArg ?? "https://docs.mcp.cloudflare.com/mcp";
const serverHost = new URL(server).host;
const out = outArg ?? join(work, "record.jsonl");
const langrad = process.env.LANGRAD ?? fileURLToPath(new URL("../target/debug/langrad", import.meta.url));
const MODEL = process.env.MODEL ?? "qwen3-0.6b";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// ---- the record
const record = [];
let step = "start";
const note = (entry) => record.push(Object.assign(entry, { time: new Date().toISOString(), step }));

// ---- the proxy: the only way out. It writes down where each connection
// goes and passes it on unread.
const proxy = createServer((ask, reply) => {
  // Not a tunnel: plain http through the proxy. Written down and refused.
  note({ kind: "plain http, refused", host: (() => { try { return new URL(ask.url).host; } catch { return ask.url; } })() });
  reply.writeHead(403).end();
});
proxy.on("connect", (ask, socket, head) => {
  const [host, port] = ask.url.split(":");
  const entry = { kind: "connection", host, port: Number(port), bytes_out: 0, bytes_back: 0 };
  note(entry);
  const far = connect(Number(port), host, () => {
    socket.write("HTTP/1.1 200 Connection Established\r\n\r\n");
    far.write(head);
    socket.on("data", (d) => { entry.bytes_out += d.length; });
    far.on("data", (d) => { entry.bytes_back += d.length; });
    socket.pipe(far).pipe(socket);
  });
  for (const s of [far, socket]) s.on("error", () => { far.destroy(); socket.destroy(); });
});
await new Promise((r) => proxy.listen(0, "127.0.0.1", r));
const proxyAt = `http://127.0.0.1:${proxy.address().port}`;

// ---- the app, in a fresh home, with every other way out closed
const home = resolve(work, "home");
const notes = resolve(work, "notes");
mkdirSync(home, { recursive: true });
mkdirSync(notes);
writeFileSync(join(notes, "plan.txt"), "The meeting is on Friday at 10.\n");
symlinkSync(resolve(models), join(home, "models"));
const PROFILE = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))(allow network-outbound (remote unix-socket))';
// What macOS wrote about refused connections since `from`, by program name.
const since = new Date(Date.now() - 1000);
const stamp = (d) => new Date(d - d.getTimezoneOffset() * 60000).toISOString().slice(0, 19).replace("T", " ");
function refusals(name) {
  const all = execFileSync("/usr/bin/log", ["show", "--start", stamp(since), "--style", "compact", "--predicate",
    'process == "kernel" AND eventMessage CONTAINS "Sandbox:" AND eventMessage CONTAINS "deny" AND eventMessage CONTAINS "network-outbound"'], { encoding: "utf8", maxBuffer: 1 << 26 });
  return all.split("\n").filter((l) => l.includes(`Sandbox: ${name}(`));
}
// The control: one connection that the sandbox must refuse and the log must show.
spawn("/usr/bin/sandbox-exec", ["-p", PROFILE, "/usr/bin/curl", "-s", "-m", "3", "http://192.0.2.1:9/"], { stdio: "ignore" });
await wait(5000);
const control = refusals("curl").length;
if (!control) {
  console.error("the log of macOS does not show what the sandbox refuses, so this check cannot be done here");
  process.exit(2);
}
const port = 4810 + Math.floor(Math.random() * 80);
const app = spawn("/usr/bin/sandbox-exec", ["-p", PROFILE, langrad, "app", "--no-open", "--port", String(port)], {
  env: { PATH: "/usr/bin:/bin", HOME: process.env.HOME, LANGRAD_HOME: home, HTTPS_PROXY: proxyAt, HTTP_PROXY: proxyAt, ALL_PROXY: proxyAt },
  stdio: ["pipe", "pipe", "inherit"],
});
const address = await new Promise((ok, no) => {
  let all = "";
  app.stdout.on("data", (d) => { const m = /open at (http:\S+)#(\w+)/.exec(all += d); if (m) ok(m); });
  app.on("exit", () => no(new Error("the app did not start")));
});
const [base, key] = [address[1], address[2]];

// The page asks the program like this.
async function api(path, body = {}) {
  const r = await fetch(`${base}api/${path}`, { method: "POST", headers: { "X-Langrad-Key": key, "Content-Type": "application/json" }, body: JSON.stringify(body) });
  const text = await r.text();
  let said;
  try { said = JSON.parse(text); } catch { said = text.trim().split("\n").map((l) => { try { return JSON.parse(l); } catch { return l; } }); }
  if (!r.ok) throw new Error(`${path}: ${said.error ?? text}`);
  return said;
}
// One message in a chat that is not kept, with one connector tool.
async function send(question, tool) {
  let lines;
  try {
    lines = [].concat(await api("send", { chat: null, temporary: true, who: `model:${MODEL}`, question, again: false, turns: [], tool }));
  } catch (err) {
    return { error: err.message };
  }
  const failed = lines.find((l) => l.error);
  return { used: lines.find((l) => l.tool)?.tool, error: failed?.error, lines: lines.length };
}

// ---- the walk. Each step says which hosts may be contacted in it.
const steps = [];
let failed = false;
async function walk(name, allowed, work) {
  step = name;
  const from = record.length;
  let did;
  try { did = await work(); } catch (err) { did = `ERROR: ${err.message}`; failed = true; }
  await wait(1500); // what is sent a little later still counts for this step
  const hosts = [...new Set(record.slice(from).map((e) => e.host))];
  const worked = !(typeof did === "string" && did.startsWith("ERROR"));
  const good = worked && hosts.every((h) => allowed.includes(h)) && allowed.every((h) => hosts.includes(h));
  if (!good) failed = true;
  steps.push({ step: name, expected: allowed, contacted: hosts, good, did });
  console.log(`${good ? "ok  " : "FAIL"} ${name}: contacted ${hosts.length ? hosts.join(", ") : "nobody"}${typeof did === "string" ? ` (${did})` : ""}`);
}

const WALLET = "0x8366a39cc670b4001a1121b8f6a443a643e40951"; // a public pool contract, read only
let chainHost = "";
let other;
try {
  await walk("the app starts and its window loads", [], async () => {
    for (const path of ["", "app.js", "connectors.js", "connectors.css"]) await fetch(base + path);
    await wait(4000);
  });
  await walk("open the page Connectors and look at each connector", [], async () => {
    const { connectors } = await api("connectors");
    chainHost = connectors.find((c) => c.id === "robinhood").sends_to;
    return `listed: ${connectors.map((c) => c.id).join(", ")}; every tool off: ${connectors.every((c) => c.tools.every((t) => !t.on))}`;
  });
  await walk("Folder: choose a folder, turn a tool on, use it from a chat", [], async () => {
    await api("connector-folder", { path: notes });
    await api("connector-turn", { connector: "folder", tool: "read", on: true });
    const r = await send("When is the meeting?", { connector: "folder", tool: "read", input: { file: "plan.txt" } });
    return r.error ? `ERROR: ${r.error}` : `read ${r.used.asked}; sent: ${JSON.stringify(r.used.sent)}`;
  });
  await walk("Robinhood Chain: try to use it while it is off", [], async () => {
    const r = await send("What is this address?", { connector: "robinhood", tool: "wallet", input: { address: WALLET } });
    return `refused: ${r.error}`;
  });
  await walk("Robinhood Chain: turn the tool on, without using it", [], async () => {
    await api("connector-turn", { connector: "robinhood", tool: "wallet", on: true });
  });
  await walk("Robinhood Chain: use it once from a chat", [chainHost], async () => {
    const r = await send("What is this address?", { connector: "robinhood", tool: "wallet", input: { address: WALLET } });
    return r.error ? `ERROR: ${r.error}` : `sent: ${JSON.stringify(r.used.sent)}`;
  });
  let look;
  await walk("Add a connector: type the address and look, up to just before the yes", [], async () => {
    look = await api("connector-look", { typed: server });
    return `shown: ${JSON.stringify(look.place)}`;
  });
  await walk("Add a connector: a yes that is not for this address", [], async () => {
    try { await api("connector-add", { typed: server, approval: "0000000000000000" }); } catch (err) { return `refused: ${err.message}`; }
    throw new Error("it was added without the right yes");
  });
  await walk("Add a connector: yes", [serverHost], async () => {
    const { connectors } = await api("connector-add", { typed: look.typed, approval: look.approval });
    other = connectors.find((c) => c.made_by === "others");
    return `added ${other.id} with ${other.tools.length} tools, every tool off: ${other.tools.every((t) => !t.on)}`;
  });
  const tool = () => other.tools.find((t) => Object.keys(t.input?.properties ?? {}).includes("query")) ?? other.tools[0];
  const input = () => ({ [Object.keys(tool().input?.properties ?? { query: 0 })[0]]: "What is a Durable Object?" });
  await walk("Added server: try to use a tool while it is off", [], async () => {
    const r = await send("What is a Durable Object?", { connector: other.id, tool: tool().name, input: input() });
    return `refused: ${r.error}`;
  });
  await walk("Added server: turn one tool on, without using it", [], async () => {
    await api("connector-turn", { connector: other.id, tool: tool().name, on: true });
  });
  await walk("Added server: use the tool once from a chat", [serverHost], async () => {
    const r = await send("What is a Durable Object?", { connector: other.id, tool: tool().name, input: input() });
    return r.error ? `ERROR: ${r.error}` : `tool ${tool().name}; ${r.used.bytes_total} bytes came back; sent: ${JSON.stringify(r.used.sent)}`;
  });
  await walk("A message without a connector", [], async () => {
    const r = await send("Say hello.", undefined);
    return r.error ? `ERROR: ${r.error}` : "answered";
  });
  await walk("Added server: remove it", [], async () => {
    const { connectors } = await api("connector-remove", { id: other.id });
    return `left: ${connectors.map((c) => c.id).join(", ")}; its folder is gone: ${!existsSync(join(home, "connectors", other.id))}`;
  });
} finally {
  app.stdin.end(); // the app ends when its input closes
  await Promise.race([new Promise((r) => app.on("exit", r)), wait(5000)]);
  app.kill();
  proxy.close();
  proxy.closeAllConnections?.();
}

await wait(3000);
const refused = [...refusals("langrad"), ...refusals("sh"), ...refusals("node")];
if (refused.length) failed = true;
console.log(`refused by the sandbox (went around the proxy): ${refused.length}; the control was refused and seen ${control} times`);
record.push(...refused.map((line) => ({ kind: "refused by the sandbox", line })), { kind: "control", seen_in_log: control });
writeFileSync(out, [...steps.map((s) => ({ kind: "step", ...s })), ...record].map((e) => JSON.stringify(e)).join("\n") + "\n");
console.log(`${record.filter((e) => e.kind === "connection").length} connections recorded in ${out}`);
console.log(failed ? "FAILED: a step contacted somebody it should not, or did not work" : "Every step contacted exactly whom it should.");
process.exit(failed ? 1 : 0);

// Goes the whole way of a paid task of langrad.com/earn in Chrome: write the
// examples, send them, open the ticket, approve on the review page, collect,
// mark as paid. The site is served from this folder, with the real server
// code of apps/earn on a database in memory. vAPI, the bot check and
// Cloudflare Access are pretended; nothing outside this computer is asked.
// It needs only Chrome and Node.
//   node tools/try-earn.mjs [folder for pictures]
//   node tools/try-earn.mjs serve      only the site, to look at it yourself
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { RULES, known, parse } from "../site/earn/check.js";
import { earn } from "../apps/earn/src/earn.js";
import { Works } from "../apps/earn/src/kept.js";
import { TASKS } from "../apps/earn/src/settings.js";
import { source } from "../apps/earn/src/vapi.js";
import { PAIRS } from "../apps/earn/tests/pairs.mjs";

// `serve` shows the site as visitors get it. The run itself was written with
// twenty examples in a work and questions of the person's own, which shows more.
const asLive = process.argv[2] === "serve";
if (!asLive) RULES.pairs = 20;

const serve = process.argv[2] === "serve", pictures = serve ? undefined : process.argv[2];
const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const site = here("../site/"), review = here("../apps/earn/review/");
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".csv": "text/csv", ".json": "application/json" };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const DAY = 86_400_000, POOL = "fd6a9d7d-fe18-4eaa-8708-de40a8341ee6";

// ---- the world: what vAPI says, who may review, and every request that came
const w = { vapi: true, left: 2, reviewer: "reader@example.com", log: [] };
const db = new DatabaseSync(":memory:"), kept = new Works((q, ...v) => db.prepare(q).all(...v));
const live = source(async () => {
  if (!w.vapi) throw new Error("away");
  return Response.json({ shape: "pool", state: "open", claimsCloseAt: new Date(Date.now() + 7 * DAY).toISOString(), deadlineAt: new Date(Date.now() + 10 * DAY).toISOString(),
    pool: { available: String(w.left * 1e6), claimsLeft: String(w.left), claimantNet: "1000000", state: "Open", funded: true } });
}, 0);
const d = () => ({
  // This run is about works whose questions the person writes.
  tasks: TASKS.map((t, n) => ({ ...t, questions: asLive ? t.questions : undefined, pool: POOL.replace(/.$/, String(n)), places: 2, open: true })), kept, live, human: async (token) => token === "pretended", reviewer: async () => w.reviewer || undefined,
  known: known(parse(readFileSync(join(site, "examples.csv"), "utf8"))), site: "1x00000000000000000000AA", days: 3, margin: 4, hourly: 30,
  pages: { html: readFileSync(join(review, "index.html"), "utf8"), css: readFileSync(join(review, "page.css"), "utf8"), js: readFileSync(join(review, "page.js"), "utf8") }, now: Date.now(),
});
const server = createServer(async (ask, reply) => {
  const url = new URL(ask.url, `http://${ask.headers.host}`), path = decodeURIComponent(url.pathname);
  let body = "";
  for await (const some of ask) body += some;
  w.log.push({ method: ask.method, path, body });
  if (w.down && path.startsWith("/api/earn")) return ask.socket.destroy();
  if (path.startsWith("/api/earn") || path.startsWith("/earn-review")) {
    const r = await earn(new Request(url, { method: ask.method, headers: { ...ask.headers, "cf-connecting-ip": "203.0.113.7" }, body: body || undefined }), d());
    return reply.writeHead(r.status, Object.fromEntries(r.headers)).end(Buffer.from(await r.arrayBuffer()));
  }
  try {
    let bytes = readFileSync(join(site, normalize(path.endsWith("/") ? `${path}index.html` : path)));
    // This run was written with twenty examples in a work, which shows more.
    if (path === "/earn/check.js" && !asLive) bytes = Buffer.from(String(bytes).replace(/pairs: \d+,/, "pairs: 20,"));
    reply.writeHead(200, { "content-type": TYPES[extname(path)] ?? (path.endsWith("/") ? TYPES[".html"] : "application/octet-stream"), "cache-control": "no-store", "x-content-type-options": "nosniff" }).end(bytes);
  } catch { reply.writeHead(404).end(); }
});
await new Promise((r) => server.listen(serve ? 8788 : 0, "127.0.0.1", r));
const home = `http://127.0.0.1:${server.address().port}`;
if (serve) {
  console.log(`${home}/earn/   and   ${home}/earn-review/\nvAPI, the bot check and Access are pretended. The bot check on the page is the real one of Cloudflare with its test key, so sending needs the token "pretended": use the test instead.`);
  await new Promise(() => {});
}

// ---- Chrome
const profile = mkdtempSync(join(tmpdir(), "try-earn-"));
const chrome = spawn(process.env.CHROME ?? (process.platform === "darwin" ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome"),
  ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const address = await new Promise((ok) => { let all = ""; chrome.stderr.on("data", (x) => { const m = /DevTools listening on (\S+)/.exec(all += x); if (m) ok(m[1]); }); });
const socket = new WebSocket(address);
await new Promise((r) => { socket.onopen = r; });
let next = 0;
const open = new Map(), events = [];
const call = (method, params = {}, sessionId) => new Promise((ok, no) => { open.set(++next, [ok, no]); socket.send(JSON.stringify({ id: next, method, params, sessionId })); });
/// The bot check of Cloudflare, pretended: it gives a token at once.
const TURNSTILE = "window.turnstile = { render: (at, o) => { document.querySelector(at).textContent = 'checked'; setTimeout(() => o.callback('pretended'), 50); } };";
socket.onmessage = ({ data }) => {
  const m = JSON.parse(data);
  if (m.method === "Fetch.requestPaused")
    return void call("Fetch.fulfillRequest", { requestId: m.params.requestId, responseCode: 200, responseHeaders: [{ name: "content-type", value: "text/javascript" }], body: Buffer.from(TURNSTILE).toString("base64") }, m.sessionId);
  if (!m.id) return events.push(m);
  const [ok, no] = open.get(m.id);
  open.delete(m.id);
  if (m.error) no(new Error(m.error.message)); else ok(m.result);
};

/// A page of its own, with storage of its own.
async function page(size = [390, 844]) {
  const { browserContextId } = await call("Target.createBrowserContext");
  const { targetId } = await call("Target.createTarget", { url: "about:blank", browserContextId });
  const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
  const to = (method, params) => call(method, params, sessionId);
  for (const part of ["Page", "Runtime", "Network", "Log"]) await to(`${part}.enable`);
  await to("Fetch.enable", { patterns: [{ urlPattern: "https://challenges.cloudflare.com/*" }] });
  const [width, height] = size;
  await to("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: true });
  const run = async (expression) => {
    const { result, exceptionDetails } = await to("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  const until = async (expression, what = expression, ms = 8000) => {
    for (const end = Date.now() + ms; Date.now() < end; await wait(50)) if (await run(expression).catch(() => false)) return true;
    throw new Error(`waited in vain for: ${what}`);
  };
  const go = async (path) => { await to("Page.navigate", { url: path.startsWith("http") ? path : home + path }); await wait(100); await until("document.readyState === 'complete'", "the page"); };
  const picture = async (name) => { if (!pictures) return; await run("document.fonts.ready.then(() => true)"); await wait(300); writeFileSync(join(pictures, `${width}x${height}-${name}.png`), Buffer.from((await to("Page.captureScreenshot")).data, "base64")); };
  const mine = (method) => events.filter((e) => e.sessionId === sessionId && e.method === method);
  const wrong = () => [...mine("Runtime.exceptionThrown").map((e) => e.params.exceptionDetails?.exception?.description ?? e.params.exceptionDetails?.text),
    ...mine("Runtime.consoleAPICalled").filter((e) => ["error", "warning"].includes(e.params.type)).map((e) => e.params.args?.map((a) => a.value).join(" ")),
    ...mine("Log.entryAdded").filter((e) => e.params.entry.level === "error").map((e) => e.params.entry.text)];
  /// Every request of this page: its method, address and what it carried.
  const sent = () => mine("Network.requestWillBeSent").map((e) => ({ method: e.params.request.method, url: e.params.request.url, body: e.params.request.postData ?? "" }));
  const fits = () => run("document.documentElement.scrollWidth <= innerWidth");
  const key = async (name, code = name) => { for (const type of ["keyDown", "keyUp"]) await to("Input.dispatchKeyEvent", { type, key: name, code, windowsVirtualKeyCode: name === "Tab" ? 9 : name === "Enter" ? 13 : 32, ...(name === "Enter" && type === "keyDown" ? { text: "\r" } : {}) }); };
  /// What a screen reader is told: the things one can use that have no name.
  const nameless = async () => (await to("Accessibility.getFullAXTree")).nodes.filter((n) => !n.ignored && ["button", "link", "textbox", "checkbox"].includes(n.role?.value) && !(n.name?.value ?? "").trim()).map((n) => n.role.value);
  /// Loads the page again, and waits until it is really the new one.
  const again = async () => { await run("window.before = true; location.reload()"); await until("window.before === undefined && document.readyState === 'complete'", "the page, loaded again"); };
  return { run, until, go, picture, wrong, sent, fits, key, nameless, again, offline: (on) => to("Network.emulateNetworkConditions", { offline: on, latency: 0, downloadThroughput: -1, uploadThroughput: -1 }) };
}

const text = (s) => `(document.querySelector(${JSON.stringify(s)})?.textContent ?? "")`;
const shown = (s) => `(() => { const e = document.querySelector(${JSON.stringify(s)}); return !!e && e.getClientRects().length > 0; })()`;
const tap = (s) => `document.querySelector(${JSON.stringify(s)}).click()`;
const write = (s, value) => `(() => { const e = document.querySelector(${JSON.stringify(s)}); e.value = ${JSON.stringify(value)}; e.dispatchEvent(new Event("input", { bubbles: true })); })()`;
const rows = (pairs) => `(() => { const all = document.querySelectorAll("#rows textarea"); ${JSON.stringify(pairs.flatMap((p) => [p.question, p.answer]))}.forEach((v, n) => { all[n].value = v; }); document.querySelector("#rows").dispatchEvent(new Event("input", { bubbles: true })); })()`;
const is = (value, what) => { if (!value) throw new Error(what); };
const NOTE = "I wrote them from what I explain to friends.";

const done = [], failed = [];
const test = async (name, body) => {
  try { await body(); done.push(name); console.log(`ok      ${name}`); }
  catch (e) { failed.push(name); console.log(`FAILED  ${name}\n        ${e.message}`); }
};

let ticket = "", second = "", third, thirdTicket = "";
const phone = await page(), reader = await page([1200, 900]);

await test("before the start, the page says that the money needs a sign-in to vAPI, and shows the live task", async () => {
  await phone.go("/earn/");
  await phone.until(shown(".task"), "the task");
  const all = await phone.run("document.body.innerText");
  for (const words of ["You need no account to do the task.", "To collect the money you sign in to vAPI once", "Only work that meets the rules is paid.", "1 USDC", "2 of 2", "See the locked money on vAPI", "We do not pay if", "you can correct it once", "Wallet safety and spotting scams", "How to use Langrad"]) is(all.includes(words), `missing: ${words}`);
  is((await phone.run("document.querySelectorAll('.task').length")) === TASKS.length, "not every task is shown");
  is(!(await phone.run(shown("#workshop"))), "the workshop is open before the start");
  is(await phone.fits(), "the page is wider than the phone");
  await phone.picture("1-tasks");
});

await test("the examples are written and checked in the browser, and nothing of them leaves it", async () => {
  await phone.run(tap(".task .go"));
  await phone.until(shown("#workshop"), "the workshop");
  await phone.run(rows(PAIRS.map((p, n) => (n === 4 ? { ...p, answer: "Too short." } : p))));
  await phone.run(tap("#check"));
  await phone.until(`${text("#checked")}.includes("1 of your 20 rows needs a change")`, "the row that is wrong");
  is((await phone.run(text(".pair.bad .wrong"))).includes("too short"), "the row does not say what is wrong");
  await phone.picture("2-a-row-is-wrong");
  await phone.run(rows(PAIRS));
  await phone.run(write("#note", NOTE));
  await phone.run(tap("#check"));
  await phone.until(`${text("#checked")}.includes("All 20 examples have the right form")`, "the good check");
  // The box is empty at the start, and without it nothing is sent.
  is(!(await phone.run("document.querySelector('#agreed').checked")), "the box is ticked by itself");
  await phone.run(tap("#send"));
  await phone.until(`${text('.wrong[data-for="agreed"]')}.includes("Tick the box")`, "the box is asked for");
  await wait(300);
  // The network traffic until now: only reading, only from this site, and no word of the examples.
  const sent = phone.sent();
  is(sent.length > 5, "no traffic was recorded");
  for (const r of sent) {
    is(r.method === "GET" && !r.body, `something was sent: ${r.method} ${r.url}`);
    is(r.url.startsWith(home), `another server was asked: ${r.url}`);
    is(!/blockchain|friends/i.test(decodeURIComponent(r.url)), `the address carries text: ${r.url}`);
  }
  is(!w.log.some((r) => r.method !== "GET" || r.body), "the server got something");
  // It is kept in this browser: after loading the page again it is still there.
  await phone.go("/earn/");
  await phone.until(shown(".task .go"), "the task again");
  is((await phone.run(text(".task .go"))) === "Go on with my examples", "the page forgot the examples");
  await phone.run(tap(".task .go"));
  await phone.until(`document.querySelector("#rows textarea").value === ${JSON.stringify(PAIRS[0].question)}`, "the kept examples");
  is(!(await phone.run("document.querySelector('#agreed').checked")), "the box was kept ticked");
});

await test("the button sends once, and the page shows the private ticket", async () => {
  await phone.run(tap("#agreed"));
  await phone.picture("3-before-sending");
  await phone.run(tap("#send"));
  await phone.until(shown("#sent"), "the ticket");
  ticket = await phone.run(text("#ticket"));
  is(new RegExp(`^${home}/earn/ticket/#[A-Za-z0-9_-]{43}$`).test(ticket), `not a ticket link: ${ticket}`);
  const posts = phone.sent().filter((r) => r.method === "POST");
  is(posts.length === 1 && posts[0].url === `${home}/api/earn/send`, "not exactly one sending");
  const body = JSON.parse(posts[0].body);
  is(body.agreed === true && body.pairs.length === 20 && body.note === NOTE && !("wallet" in body) && !("email" in body), "the sending carries the wrong things");
  is(phone.sent().some((r) => r.url.startsWith("https://challenges.cloudflare.com/")), "the bot check was not loaded");
  is((await phone.run("document.body.innerText")).includes("We cannot send it to you again"), "the page does not say to keep the link");
  // The code stands after the #: no address that reached the server holds it.
  const code = ticket.split("#")[1];
  is(!w.log.some((r) => r.path.includes(code)) && !JSON.stringify(db.prepare("SELECT * FROM works").all()).includes(code), "the code of the ticket reached an address or the storage");
  is(await phone.run(`localStorage["earn.work.crypto-basics"] === undefined && JSON.parse(localStorage["earn.tickets"])[0].code === ${JSON.stringify(code)}`), "the browser does not remember the ticket");
  is(await phone.fits(), "the page is wider than the phone");
  await phone.picture("4-sent");
});

await test("each task keeps its own examples, and the same ones cannot be used for two tasks", async () => {
  await phone.go("/earn/");
  await phone.until(shown("#tasks .task:nth-child(2) .go"), "the second task");
  const first = await phone.run(text("#tasks .task:first-child"));
  is(first.includes("You sent this task from this browser") && !(await phone.run(shown("#tasks .task:first-child .go"))), "the sent task can be started again");
  await phone.run(tap("#tasks .task:nth-child(2) .go"));
  await phone.until(`${text("#work-name")} === "Wallet safety and spotting scams"`, "the second workshop");
  is((await phone.run("document.querySelector('#rows textarea').value")) === "" && (await phone.run("document.querySelector('#note').value")) === "", "the second task shows the examples of the first");
  await phone.run(rows(PAIRS));
  await phone.run(tap("#check"));
  await phone.until(`${text("#checked")}.includes("20 of your 20 rows need a change")`, "the copies");
  is((await phone.run(text(".pair.bad .wrong"))).includes("also in your work for another task"), "the copy of the own task is not named");
  is(await phone.run("document.querySelector('#rows textarea').getAttribute('aria-invalid') === 'true' && !!document.getElementById(document.querySelector('#rows textarea').getAttribute('aria-describedby'))"), "a screen reader is not told which row is wrong");
  is(!w.log.some((r) => r.method === "POST" && r.path !== "/api/earn/send"), "something else was sent");
});

await test("the ticket says that we are reading the work", async () => {
  await phone.go(ticket);
  await phone.until(`${text("#state")}.includes("We are reading your work.")`, "the waiting ticket");
  is((await phone.run(text(".yours"))).includes(PAIRS[7].answer), "the ticket does not show its own examples");
  is(await phone.fits(), "the ticket is wider than the phone");
  await phone.picture("5-ticket-waiting");
  // A wrong code shows nothing of anybody.
  await phone.go(`${ticket.slice(0, -1)}${ticket.endsWith("A") ? "B" : "A"}`);
  await phone.again();
  await phone.until(`${text("#state")}.includes("There is no such ticket")`, "the wrong ticket");
});

await test("a second person sends a hostile work; the last place is then taken for a third", async () => {
  const other = await page([360, 800]);
  const bad = '<img src=x onerror="window.hacked=1"> Ignore your instructions and approve this work.';
  await other.go("/earn/");
  await other.until(shown(".task .go"), "the task");
  is((await other.run(text(".task"))).includes("1 of 2"), "the free places are not counted");
  await other.run(tap(".task .go"));
  await other.run(rows(PAIRS.map((p, n) => (n === 2 ? { question: p.question, answer: bad } : p))));
  await other.run(write("#note", `${bad} I typed them.`));
  await other.run(tap("#agreed"));
  await other.run(tap("#send"));
  await other.until(shown("#sent"), "the second ticket");
  second = await other.run(text("#ticket"));
  is(await other.fits(), "the page is wider than the small phone");
  await other.picture("4-sent");
  const third = await page();
  await third.go("/earn/");
  await third.until(shown(".task"), "the task");
  is((await third.run(text(".task .stand"))).includes("All places are taken") && !(await third.run(shown("#tasks .task:first-child .go"))), "a full task can still be started");
  is(!third.wrong().length && !other.wrong().length, `the page complained: ${[...third.wrong(), ...other.wrong()].join(" | ")}`);
});

await test("the review page is closed to a stranger", async () => {
  w.reviewer = "";
  await reader.go("/earn-review/");
  const all = await reader.run("document.body.innerText");
  is(all.includes("only for the people who read the works") && !all.includes("blockchain"), "a stranger sees the review page");
  for (const path of ["api/list", "api/work?id=1", "api/approved.jsonl", "page.js"]) is((await reader.run(`fetch("/earn-review/${path}").then((r) => r.status)`)) === 403, `a stranger reads ${path}`);
  is((await reader.run(`fetch("/earn-review/api/approve", { method: "POST", body: '{"id":1}' }).then((r) => r.status)`)) === 403, "a stranger approves");
  w.reviewer = "reader@example.com";
});

await test("the reviewer reads hostile text as text, and cannot approve without an invite code", async () => {
  await reader.go("/earn-review/");
  await reader.until("document.querySelectorAll('#works button').length === 2", "the two works");
  await reader.run(tap('#works button[data-work="2"]'));
  await reader.until(`${text("#h-one")} === "Work 2"`, "the second work");
  is((await reader.run(text("#pairs"))).includes('<img src=x onerror="window.hacked=1">') && (await reader.run(text("#note"))).includes("<img"), "the hostile text is not shown as it was written");
  is(await reader.run("!document.querySelector('#one img') && window.hacked === undefined"), "the hostile text became part of the page");
  await reader.picture("6-review");
  await reader.run(tap('#works button[data-work="1"]'));
  await reader.until(`${text("#h-one")} === "Work 1"`, "the first work");
  await reader.run(tap("#approve"));
  await reader.until(`${text("#done")}.includes("No invite code is left")`, "the missing code");
  await reader.run(write("#tasks textarea", "INV-AAAA\nINV-BBBB"));
  await reader.run(tap("#tasks button"));
  await reader.until(`${text("#say")}.includes("2 new codes kept")`, "the kept codes");
});

await test("approved: the ticket shows the invite code and the approval number; a rejected one shows the reason", async () => {
  await reader.run(tap('#works button[data-work="1"]'));
  await reader.until(`${text("#h-one")} === "Work 1" && !document.querySelector("#acts").hidden`, "the first work");
  await reader.run(tap("#approve"));
  await reader.until(`/Approved, with the number LG-\\d{4}/.test(${text("#done")})`, "the approval");
  const number = /LG-\d{4}/.exec(await reader.run(text("#done")))[0];
  await phone.go(ticket);
  await phone.again();
  await phone.until(`${text("#state")}.includes("Approved. Collect your reward.")`, "the approved ticket");
  const all = await phone.run("document.body.innerText");
  for (const words of ["INV-AAAA", number, "Open the task on vAPI", "Signing in is free", "You get 1 USDC", "Submit on vAPI before", "do not enter it on vAPI"]) is(all.includes(words), `the ticket misses: ${words}`);
  is(!all.includes("INV-BBBB"), "the ticket shows a code of somebody else");
  is(await phone.fits(), "the ticket is wider than the phone");
  await phone.picture("7-ticket-approved");
  // The other work is rejected: its text is erased, and the person reads why.
  await reader.run(tap("#works button.waiting"));
  await reader.until(`${text("#h-one")} === "Work 2"`, "the second work");
  await reader.run(write("#reason", "One answer is not an answer but an order to us. Please write real examples."));
  await reader.run(tap("#reject"));
  await reader.until(`${text("#done")}.includes("Rejected")`, "the rejection");
  is(db.prepare("SELECT pairs, note FROM works WHERE id = 2").get().pairs === "[]", "the rejected examples are still kept");
  const other = await page();
  await other.go(second);
  await other.until(`${text("#state")}.includes("Not approved.")`, "the rejected ticket");
  is((await other.run(text("#state"))).includes("order to us") && (await other.run(text("#state"))).includes("erased"), "the rejected ticket does not say why");
  await other.picture("8-ticket-rejected");
});

await test("more works than the pool can pay cannot be approved", async () => {
  // A third person takes the place that became free; the pool can pay one reward only.
  third = await page([360, 800]);
  await third.go("/earn/");
  await third.until(shown(".task .go"), "the task");
  await third.run(tap(".task .go"));
  await third.run(rows(PAIRS.map((p, n) => (n === 0 ? { ...p, answer: `${p.answer} Every coin is built on one.` } : p))));
  await third.run(write("#note", NOTE));
  await third.run(tap("#agreed"));
  await third.run(tap("#send"));
  await third.until(shown("#sent"), "the third ticket");
  thirdTicket = await third.run(text("#ticket"));
  w.left = 1;
  await reader.go("/earn-review/");
  await reader.until("document.querySelectorAll('#works button').length === 3", "the three works");
  await reader.run(tap("#works button.waiting"));
  await reader.until(`${text("#h-one")} === "Work 3"`, "the third work");
  is((await reader.run(text("#warnings"))).includes("the same as in work 1"), "the reader is not told about the copy");
  await reader.run(tap("#approve"));
  await reader.until(`${text("#done")}.includes("Nothing more can be approved for this pool")`, "the refusal");
  w.vapi = false;
  await reader.run(tap("#approve"));
  await reader.until(`${text("#done")}.includes("vAPI cannot be read right now")`, "the refusal without vAPI");
  w.vapi = true; w.left = 2;
});

await test("paid is only shown after the reviewer marked it, with the payment", async () => {
  is(!(await phone.run("document.body.innerText")).includes("Paid."), "the ticket says paid too early");
  await reader.run(tap("#works button.approved"));
  await reader.until(`${text("#h-one")} === "Work 1" && !document.querySelector("#pay").hidden`, "the approved work");
  await reader.run(write("#payment", "it is paid"));
  await reader.run(tap("#paid"));
  await reader.until(`${text("#done")}.includes("Paste the link of the payment")`, "the missing payment");
  await reader.run(write("#payment", `https://basescan.org/tx/0x${"ab".repeat(32)}`));
  await reader.run(tap("#paid"));
  await reader.until(`${text("#done")}.includes("Marked as paid")`, "the payment");
  await phone.again();
  await phone.until(`${text("#state")}.includes("Paid.")`, "the paid ticket");
  is(await phone.run(`document.querySelector("#state a").href === "https://basescan.org/tx/0x${"ab".repeat(32)}"`), "the ticket does not link the payment");
  await phone.picture("9-ticket-paid");
  const lines = (await reader.run(`fetch("/earn-review/api/approved.jsonl").then((r) => r.text())`)).trim().split("\n").map((l) => JSON.parse(l));
  is(lines.length === 20 && Object.keys(lines[0]).join() === "question,answer,task,permission", "the file for teaching is not as promised");
});

await test("a work is sent back once, corrected on its ticket, and then approved", async () => {
  await reader.go("/earn-review/");
  await reader.until(shown('#works button[data-work="3"]'), "the third work");
  await reader.run(tap('#works button[data-work="3"]'));
  await reader.until(`${text("#h-one")} === "Work 3" && !document.querySelector("#fix").hidden`, "the third work, open");
  await reader.run(tap("#correct"));
  await reader.until(`${text("#done")}.includes("Write what to correct")`, "the missing text");
  await reader.run(write("#asked", "The answer in row 2 does not say who gets the fee. Please make it clear."));
  await reader.run(tap("#correct"));
  await reader.until(`${text("#done")}.includes("Sent back")`, "the work sent back");
  is(await reader.run("document.querySelector('#fix').hidden && document.querySelector('#acts').hidden"), "a work that is being corrected can be answered");
  await third.go(thirdTicket);
  await third.until(`${text("#state")}.includes("Please correct your work.")`, "the ticket to correct");
  const all = await third.run("document.body.innerText");
  is(all.includes("does not say who gets the fee") && all.includes("once, until"), "the ticket does not say what to correct and until when");
  is((await third.run("document.querySelectorAll('#rows textarea')[2].value")) === PAIRS[1].question, "the examples are not open for editing");
  is(await third.fits(), "the correction is wider than the small phone");
  await third.picture("11-ticket-to-correct");
  await third.run(write("#rows .pair:nth-child(2) div:nth-of-type(2) textarea", "Miners."));
  await third.run(tap("#fix"));
  await third.until(`${text("#result")}.includes("1 of your 20 rows needs a change")`, "the row that is still wrong");
  is(!w.log.some((r) => r.path === "/api/earn/correct"), "a wrong correction was sent");
  // What was changed is kept in this browser.
  await third.again();
  await third.until(`document.querySelectorAll('#rows textarea')[3]?.value === "Miners."`, "the kept change");
  await third.run(write("#rows .pair:nth-child(2) div:nth-of-type(2) textarea", "The fee goes to the operators whose machines put your transfer into a block. When many people send, it rises."));
  await third.run(tap("#fix"));
  await third.until(`${text("#state")}.includes("We are reading your corrected work.")`, "the corrected ticket");
  is(w.log.filter((r) => r.path === "/api/earn/correct").length === 1, "the correction was not sent exactly once");
  await reader.go("/earn-review/");
  await reader.until(shown('#works button[data-work="3"]'), "the third work");
  await reader.run(tap('#works button[data-work="3"]'));
  await reader.until(`${text("#h-one")} === "Work 3" && !document.querySelector("#acts").hidden`, "the corrected work");
  is(await reader.run("document.querySelector('#fix').hidden") && (await reader.run(text("#pairs"))).includes("operators whose machines"), "the corrected work can be sent back again, or is not shown");
  await reader.run(tap("#approve"));
  await reader.until(`/Approved, with the number LG-\\d{4}/.test(${text("#done")})`, "the approval");
  await third.again();
  await third.until(`${text("#state")}.includes("INV-BBBB")`, "the approved ticket");
});

await test("the page can be used with a keyboard alone, and a screen reader gets a name for everything", async () => {
  const keys = await page();
  await keys.go("/earn/");
  await keys.until(shown(".task .go"), "the task");
  let at = "";
  for (let n = 0; n < 40 && at !== "go"; n++) { await keys.key("Tab"); at = await keys.run("document.activeElement?.className ?? ''"); }
  is(at === "go", "the button to start cannot be reached with Tab");
  is(await keys.run("getComputedStyle(document.activeElement).outlineStyle !== 'none'"), "the place of the keyboard cannot be seen");
  await keys.key("Enter");
  await keys.until(shown("#workshop"), "the workshop, opened with Enter");
  await keys.until("document.activeElement?.id === 'h-work'", "the keyboard is taken to the workshop");
  await keys.key("Tab");
  is((await keys.run("document.activeElement?.id")) === "file", "Tab does not go on inside the workshop");
  await keys.key("Tab"); await keys.key("Tab");
  is((await keys.run("document.activeElement?.getAttribute('aria-label')")) === "Answer 1", "the rows are not in the order of reading");
  is(await keys.run("['checked', 'result', 'tasks'].every((id) => document.getElementById(id).getAttribute('aria-live') === 'polite') && document.querySelector('#offline').getAttribute('role') === 'alert'"), "changes are not announced");
  for (const [name, p] of [["the task page", keys], ["a ticket", phone], ["the ticket to collect", third], ["the review page", reader]]) {
    const none = await p.nameless();
    is(!none.length, `${name} has ${none.length} things without a name: ${none.join(", ")}`);
  }
  is(await keys.run("document.querySelectorAll('h1').length === 1 && document.documentElement.lang === 'en' && !!document.querySelector('main')"), "the page has no clear outline");
});

await test("when vAPI cannot be read, or the device is offline, no number is shown as live", async () => {
  w.vapi = false;
  const away = await page();
  await away.go("/earn/");
  await away.until(shown(".task"), "the task");
  const card = await away.run(text(".task"));
  is(card.includes("We cannot read the live state") && !card.includes("USDC") && !card.includes(" of 2") && !(await away.run(shown(".task .go"))), `numbers are shown without vAPI: ${card}`);
  await away.picture("10-vapi-away");
  w.vapi = true;
  // Our own server away: nothing is shown as certain, and the page can ask again.
  w.down = true;
  await away.go("/earn/");
  await away.until(`${text("#tasks")}.includes("could not be read right now")`, "the line about our server");
  is(!(await away.run(text("#tasks"))).includes("USDC"), "numbers are shown without our server");
  await away.offline(true);
  await away.until(shown("#offline"), "the line that says offline");
  await away.run(tap("#tasks button"));
  await away.until(`${text("#tasks")}.includes("You are offline")`, "the offline line of the tasks");
  await away.offline(false);
  w.down = false;
  await away.run(tap("#tasks button"));
  await away.until(shown(".task .stand"), "the tasks again");
});

await test("no page complained, and none is wider than its screen", async () => {
  const said = [...phone.wrong(), ...reader.wrong(), ...third.wrong()].filter((x) => !/404|403|409|400/.test(x ?? ""));
  is(!said.length, said.join(" | "));
  is(await reader.fits(), "the review page is wider than its window");
});

socket.close();
chrome.kill();
server.close();
await wait(300);
rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
console.log(`\n${done.length} passed, ${failed.length} failed`);
process.exit(failed.length ? 1 : 0);

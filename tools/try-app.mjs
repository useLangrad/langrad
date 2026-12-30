// Uses the phone app in Chrome, at the size of a phone, with the site served
// from this folder. It needs only Chrome and Node. Answers of the server are
// pretended. With MODELS=FOLDER, which holds smollm2-135m-8bit as made by
// tools/web-model.py, the model on the phone is tried too.
//   node tools/try-app.mjs [folder for pictures] [part of the names of the tests]
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const pictures = process.argv[2];
const only = process.argv[3] ?? "";
const [part, parts] = (process.env.PART ?? "0/1").split("/").map(Number); // PART=0/3, 1/3 and 2/3 side by side are all of them
const site = fileURLToPath(new URL("../site/", import.meta.url));
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".webmanifest": "application/manifest+json", ".json": "application/json", ".wasm": "application/wasm" };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// ---- the site. `mode` lets it act like Cloudflare's question, or a newer version.
let mode = "";
const log = []; // every path that was asked for
const questions = []; // what /api/ask got
const ANSWER = ["Here is **a list**:\n- one\n- two\n", "<img src=x onerror=alert(1)>\n```rust\nfn main() { println!(\"a line of code that is much wider than a phone can ever show\"); }\n```\n", "The end."];
async function answer(ask, reply) {
  let body = "";
  for await (const some of ask) body += some;
  questions.push(JSON.parse(body));
  const text = { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" };
  if (mode === "used up") return reply.writeHead(429, text).end("You have used your free answers for today. Holders of GRAD get more: langrad.com/token. The app has no such limit.");
  if (mode === "question") return reply.writeHead(403, { "content-type": "text/html" }).end("<b>Just a moment</b>");
  reply.writeHead(200, { ...text, "x-market": "1" });
  for (const piece of ANSWER) {
    reply.write(piece);
    await wait(mode === "slow" ? 700 : 40);
    if (mode === "cut") return ask.socket.destroy();
  }
  reply.end();
}
// The worker of /teach/ as it was live before the app used it too.
const before = readFileSync(join(site, "teach/worker.js")).toString()
  .replace(/^\/\/ Where the files are.*\nconst HOME = .*\n/m, "").replace('fetch(new URL("model/files.json", HOME))', 'fetch("model/files.json")')
  .replace("`, HOME).href", "`, location.href).href").replace('fetch(new URL("teach.wasm", HOME))', 'fetch("teach.wasm")');
const server = createServer((ask, reply) => {
  if (mode === "away") return ask.socket.destroy();
  const path = decodeURIComponent(new URL(ask.url, "http://x").pathname);
  log.push(path);
  if (path === "/app/index.html") return reply.writeHead(307, { location: "/app/" }).end();
  if (mode === "no models" && path.startsWith("/models/")) return reply.writeHead(503).end();
  if (path === "/api/ask") return void answer(ask, reply);
  if (mode === "no card" && path.startsWith("/teach/card/")) return reply.writeHead(404).end();
  if (mode === "question" && path.endsWith("/")) return reply.writeHead(403, { "content-type": "text/html", "cf-mitigated": "challenge" }).end("Just a moment");
  if (mode === "login" && path.endsWith("/")) return reply.writeHead(200, { "content-type": "text/html" }).end("Sign in to this Wi-Fi");
  try {
    let bytes = readFileSync(path.startsWith("/models/") && process.env.MODELS ? join(process.env.MODELS, normalize(path.slice(7))) : join(site, normalize(path.endsWith("/") ? `${path}index.html` : path)));
    if (["question", "login", "newer", "engine"].includes(mode) && /\/app\/(sw\.js|)$/.test(path)) bytes = bytes.toString().replaceAll(version, "00000002");
    if (mode === "no gpu" && path === "/try/device.js") bytes = bytes.toString().replace("if (!navigator.gpu)", "if (true)");
    if (mode === "old teach" && path === "/teach/worker.js") bytes = before;
    if (mode === "engine" && path === "/app/sw.js") bytes = bytes.replaceAll(engine, "e0000002");
    reply.writeHead(200, { "content-type": TYPES[extname(path)] ?? (path.endsWith("/") ? TYPES[".html"] : "application/octet-stream"), "cache-control": "public, max-age=0, must-revalidate, no-transform", "x-content-type-options": "nosniff" }).end(bytes);
  } catch { reply.writeHead(404).end(); }
});
const version = /const VERSION = "(\w+)"/.exec(readFileSync(join(site, "app/sw.js")))[1];
const engine = /const ENGINES = {"teach":{"id":"(\w+)"/.exec(readFileSync(join(site, "app/sw.js")))[1];
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const home = `http://127.0.0.1:${server.address().port}`;

// ---- Chrome
const profile = mkdtempSync(join(tmpdir(), "try-app-"));
const chrome = spawn(process.env.CHROME ?? (process.platform === "darwin" ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome"),
  ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const address = await new Promise((ok) => { let all = ""; chrome.stderr.on("data", (d) => { const m = /DevTools listening on (\S+)/.exec(all += d); if (m) ok(m[1]); }); });
const socket = new WebSocket(address);
await new Promise((r) => { socket.onopen = r; });
let next = 0;
const open = new Map();
const events = [];
const parent = new Map(); // the session of a worker -> that of its page
socket.onmessage = ({ data }) => {
  const m = JSON.parse(data);
  if (m.method === "Target.attachedToTarget" && m.sessionId) { // a worker of a page
    const { sessionId } = m.params;
    parent.set(sessionId, m.sessionId);
    call("Network.enable", {}, sessionId).catch(() => {});
    call("Runtime.enable", {}, sessionId).catch(() => {});
    return call("Runtime.runIfWaitingForDebugger", {}, sessionId).catch(() => {});
  }
  if (!m.id) return events.push({ ...m, sessionId: parent.get(m.sessionId) ?? m.sessionId });
  const [ok, no] = open.get(m.id);
  open.delete(m.id);
  if (m.error) no(new Error(m.error.message)); else ok(m.result);
};
const call = (method, params = {}, sessionId) => new Promise((ok, no) => { open.set(++next, [ok, no]); socket.send(JSON.stringify({ id: next, method, params, sessionId })); });

const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
const ANDROID = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36";

/// A page of its own, with storage of its own.
async function page({ agent, size = [390, 844], icon = false, still = false, first = "", beside }) {
  const { browserContextId } = beside ?? await call("Target.createBrowserContext"); // a second window of the same browser
  const { targetId } = await call("Target.createTarget", { url: "about:blank", browserContextId });
  const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
  const to = (method, params) => call(method, params, sessionId);
  for (const part of ["Page", "Runtime", "Network", "Log"]) await to(`${part}.enable`);
  await to("Target.setAutoAttach", { autoAttach: true, waitForDebuggerOnStart: true, flatten: true });
  // What the page hands out as a download, or to the share window.
  await to("Page.addScriptToEvaluateOnNewDocument", { source: "window.files = []; { const real = URL.createObjectURL; URL.createObjectURL = (f) => { files.push(f); return real.call(URL, f); }; }" });
  if (first) await to("Page.addScriptToEvaluateOnNewDocument", { source: first });
  const [width, height] = size;
  await to("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: !!agent });
  if (agent) { await to("Emulation.setUserAgentOverride", { userAgent: agent }); await to("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 5 }); }
  if (still) await to("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
  if (icon) await to("Page.addScriptToEvaluateOnNewDocument", { source: "Object.defineProperty(navigator, 'standalone', { value: true })" });
  const run = async (expression) => {
    const { result, exceptionDetails } = await to("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  const until = async (expression, what = expression, ms = 8000) => {
    for (const end = Date.now() + ms; Date.now() < end; await wait(50)) if (await run(expression).catch(() => false)) return true;
    throw new Error(`waited in vain for: ${what}`);
  };
  const go = async (path = "/app/") => { await to("Page.navigate", { url: home + path }); await until("document.readyState === 'complete' && (!document.getElementById('door')?.hidden || !document.getElementById('app')?.hidden)", "the page"); };
  const kept = () => until("navigator.serviceWorker.controller && navigator.serviceWorker.ready.then(() => true)", "the files are kept");
  const picture = async (name) => { if (!pictures) return; await run("document.fonts.ready.then(() => true)"); await wait(300); writeFileSync(join(pictures, `${width}x${height}-${name}.png`), Buffer.from((await to("Page.captureScreenshot")).data, "base64")); };
  const offline = (on) => to("Network.emulateNetworkConditions", { offline: on, latency: 0, downloadThroughput: -1, uploadThroughput: -1 });
  const wrong = () => events.filter((e) => e.sessionId === sessionId && (e.method === "Runtime.exceptionThrown" || (e.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(e.params.type)) || (e.method === "Log.entryAdded" && e.params.entry.level === "error")))
    .map((e) => e.params.entry?.text ?? e.params.exceptionDetails?.text ?? e.params.args?.map((a) => a.value).join(" "));
  const hosts = () => [...new Set(events.filter((e) => e.sessionId === sessionId && e.method === "Network.requestWillBeSent").map((e) => new URL(e.params.request.url).origin))];
  return { browserContextId, to, run, until, go, kept, picture, offline, wrong, hosts };
}

const seen = (id) => `(() => { const e = document.querySelector(${JSON.stringify(id)}); return !!e && e.getClientRects().length > 0; })()`;
const tap = (id) => `document.querySelector(${JSON.stringify(id)}).click()`;
const is = (value, what) => { if (!value) throw new Error(what); };

const write = (id, text) => `document.querySelector(${JSON.stringify(id)}).value = ${JSON.stringify(text)}`;
const words = (id) => words_(id);
const words_ = (id) => `document.querySelector(${JSON.stringify(id)}).textContent`;
const LESSON = ["What is my dog called?", "Your dog is called Bruno, and he is seven years old."];
const free = `!document.querySelector("#ask button").disabled`;

async function learn(p) {
  await p.run(tap("[data-room=teach]"));
  await p.until(`${seen("#get")} || ${seen("#work")}`);
  if (await p.run(seen("#get"))) { await p.picture("teach-begin"); await p.run(tap("#get")); }
  await p.until(seen("#work"), "the model", 30000);
  await p.run(`${write("#question", LESSON[0])}; ${tap("#ask button")}`);
  await p.until(`${free} && ${words("#says")}`, "an answer", 20000);
  const before = await p.run(words("#says"));
  is(!/Bruno/.test(before), "it knew already");
  await p.picture("teach-answer");
  await p.run(`${write("#right", LESSON[1])}; ${tap("#teach-it button")}`);
  await p.until(seen("#learn"));
  await wait(600);
  await p.picture("teach-learning");
  await p.until(`${seen("#result")} && ${free} && ${words("#after")}`, "the lesson", 60000);
  await p.picture("teach-result");
  is(await p.run(words("#before")) === before, "Before is not what it said");
  is(await p.run(words("#after")) === LESSON[1], `After: ${await p.run(words("#after"))}`);
  is(/^Learned in [\d.]+ seconds, on the (graphics card|processor) of this phone/.test(await p.run(words("#facts"))), await p.run(words("#facts")));
}

async function say(p, question, ms = 8000) {
  const had = await p.run("document.querySelectorAll('.tools').length");
  await p.run(`${write("#text", question)}; document.querySelector('#text').dispatchEvent(new Event('input')); ${tap("#send")}`);
  await p.until(`document.querySelectorAll('.tools').length === ${had + 1} && document.querySelector('#send').ariaLabel === 'Send'`, `an answer to: ${question}`, ms);
}

async function fits(p, when = "") {
  const bad = await p.run(`[...document.querySelectorAll('body, body *')].filter((e) => e.getClientRects().length && !e.closest('svg, pre *') && (e.getBoundingClientRect().right > innerWidth + .5 || e.getBoundingClientRect().left < -.5 || e.tagName !== 'INPUT' && !e.closest('pre') && getComputedStyle(e).textOverflow !== 'ellipsis' && !e.classList.contains('sr') && e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).display !== 'inline')).map((e) => e.tagName + '.' + e.className + '#' + e.id)`);
  is(!bad.length, `${when} too wide: ${bad}`);
  const small = await p.run(`[...document.querySelectorAll('button, a:not(.source a)')].filter((e) => e.getClientRects().length).map((e) => [e.textContent.trim(), e.getBoundingClientRect()]).filter(([, r]) => r.height < 44 || r.width < 44).map(([t, r]) => t + ' ' + r.width + 'x' + r.height)`);
  is(!small.length, `${when} too small: ${small}`);
}

// ---- what must be true
const TESTS = {
  "iPhone: install screen, three steps, back closes them": async () => {
    const p = await page({ agent: IPHONE });
    await p.go();
    is(await p.run(`${seen("#add")} && !${seen("#app")} && !${seen(".qr")} && !${seen("#open-in")}`), "the wrong screen");
    await p.picture("iphone-install");
    await p.run(tap("#add"));
    await p.until(seen("#steps-iphone[open]"));
    is(await p.run("document.querySelectorAll('#steps-iphone li').length") === 3, "not three steps");
    await p.picture("iphone-steps");
    await p.run("history.back()");
    await p.until(`!${seen("#steps-iphone")} && ${seen("#door")}`);
    await p.run(tap("#add"));
    await p.until(seen("#steps-iphone[open]"));
    await p.run(tap("#steps-iphone [data-close]"));
    await p.until("!history.state && !document.querySelector('dialog[open]')", "the button leaves no trace in the history");
    is(!p.wrong().length, p.wrong().join());
    is(p.hosts().every((h) => h === home), `asked elsewhere: ${p.hosts()}`);
  },
  "Android: the browser's own window, or the steps": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800] });
    await p.go();
    await p.picture("android-install");
    await p.run(tap("#add"));
    await p.until(seen("#steps-android[open]"));
    await p.picture("android-steps");
    await p.run(tap("#steps-android [data-close]"));
    await p.until("!document.querySelector('dialog[open]')");
    await p.run("window.asked = 0; dispatchEvent(Object.assign(new Event('beforeinstallprompt', { cancelable: true }), { prompt: async () => { asked++; } })); document.querySelector('#add').click()");
    await p.until("asked === 1 && !document.querySelector('dialog[open]')", "the real window");
    await p.run("dispatchEvent(new Event('appinstalled'))");
    is(await p.run("document.querySelector('#added').textContent") === "Langrad is on your home screen.", "no word after installing");
    is(!(await p.run(seen("#add"))), "the button is still there");
    is(!p.wrong().length, p.wrong().join());
  },
  "Chrome finds nothing that forbids installing": async () => {
    const p = await page({ agent: ANDROID });
    await p.go();
    await p.kept();
    const { errors, url } = await p.to("Page.getAppManifest");
    is(url.endsWith("/app/manifest.webmanifest") && !errors.length, `the manifest: ${JSON.stringify(errors)}`);
    const { installabilityErrors: all } = await p.to("Page.getInstallabilityErrors");
    const real = all.filter((e) => e.errorId !== "in-incognito"); // every test has a private window
    is(!real.length, JSON.stringify(real));
  },
  "inside another app: help and a link to copy": async () => {
    for (const [name, agent, word] of [["x-iphone", IPHONE.replace(/Version.*/, "Mobile/15E148 Twitter for iPhone/11.2"), "Safari"], ["telegram-android", `${ANDROID} Telegram-Android/12.0`, "Chrome"]]) {
      const p = await page({ agent, size: word === "Safari" ? [390, 844] : [360, 800] });
      await p.go();
      is(await p.run("document.querySelector('#open-in').textContent") === `Open this page in ${word} to add Langrad to your home screen.`, `the wrong help for ${name}`);
      is(await p.run(`${seen("[data-for=inside] [data-copy]")} && !${seen("#add")}`), "no Copy link");
      await p.picture(name);
      await p.run(tap("[data-for=inside] [data-here]"));
      await p.until(seen("#app"));
    }
  },
  "computer: the code and the download": async () => {
    const p = await page({ size: [1280, 800] });
    await p.go();
    is(await p.run(`${seen(".qr")} && ${seen("a[href='../#download']")} && !${seen("#add")}`), "the wrong screen");
    await p.picture("computer");
  },
  "from the icon: the app, its tabs, and back": async () => {
    for (const [name, agent, size] of [["iphone", IPHONE, [390, 844]], ["android", ANDROID, [360, 800]]]) {
      const p = await page({ agent, size, icon: true });
      await p.go();
      is(await p.run(`${seen("#app")} && ${seen("#chat")} && !${seen("#door")}`), "not straight into the app");
      await p.picture(`${name}-chat`);
      for (const room of ["teach", "mine"]) {
        const took = await p.run(`(() => { const t = performance.now(); ${tap(`[data-room=${room}]`)}; document.body.offsetHeight; return performance.now() - t; })()`);
        is(took < 200, `a tab took ${took} ms`);
        is(await p.run(seen(`#${room}`)), room);
        await p.picture(`${name}-${room}`);
      }
      await p.run(tap("#set"));
      await p.until(`${seen("#settings[open]")} && document.querySelector('#used').textContent`);
      is(await p.run("document.querySelector('#version').textContent") === version, "the wrong version");
      await p.picture(`${name}-settings`);
      await p.run("history.back()");
      await p.until(`!document.querySelector('dialog[open]') && ${seen("#mine")}`, "back closes the sheet first");
      await p.run("history.back()");
      await p.until(seen("#teach"), "back goes to the last tab");
    }
  },
  "no sideways scrolling, large enough to touch, at 320 points": async () => {
    for (const icon of [false, true]) {
      const p = await page({ agent: IPHONE, size: [320, 568], icon });
      await p.go();
      for (const step of icon ? ["", tap("[data-room=teach]"), tap("#set")] : ["", tap("#add")]) {
        if (step) await p.run(step);
        await wait(300);
        await fits(p);
      }
      await p.picture(icon ? "small-settings" : "small-steps");
    }
  },
  "with reduced motion nothing moves": async () => {
    const p = await page({ agent: IPHONE, icon: true, still: true });
    await p.go();
    await p.run(tap("[data-room=teach]"));
    is(await p.run("document.getAnimations().length") === 0, "something moves");
  },
  "flight mode: opens again, with fonts and code": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    await p.go();
    await p.kept();
    mode = "away"; // for the service worker too, which the browser's switch leaves online
    server.closeAllConnections();
    await p.offline(true);
    is(await p.run("fetch('/app/icons/icon-192.png').then(() => false, () => true)"), "still connected");
    await p.go("/app/?from=somewhere");
    is(await p.run(`${seen("#chat")} && document.fonts.ready.then(() => document.fonts.check('16px Geist'))`), "the app did not open");
    const wrong = p.wrong().filter((w) => !/ERR_(INTERNET_DISCONNECTED|EMPTY_RESPONSE|FAILED)/.test(w));
    is(!wrong.length, wrong.join());
  },
  "a page that is not the app is never kept": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    await p.go();
    await p.kept();
    for (const other of ["question", "login"]) {
      mode = other;
      await p.run("navigator.serviceWorker.getRegistration().then((r) => r.update()).catch(() => {})");
      await wait(700);
      is(!(await p.run(seen("#restart"))), `${other}: offered as a new version`);
      is(await p.run(`caches.keys().then(async (n) => n.length === 1 && (await (await (await caches.open(n[0])).match('/app/')).text()).includes('id="rooms"'))`), `${other}: the kept page is damaged`);
    }
  },
  "a new version waits for Restart": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    await p.go();
    await p.kept();
    await p.run(tap("[data-room=mine]"));
    await p.run("window.unrestarted = true");
    mode = "newer";
    await p.run("navigator.serviceWorker.getRegistration().then((r) => r.update()).then(() => 1)");
    await p.until(seen("#restart"));
    await p.go(); // opened again without Restart: the old one still runs, and the new files stay
    await p.run(`${tap("[data-room=mine]")}; window.unrestarted = true`);
    await p.until(seen("#restart"));
    await wait(300);
    is(await p.run(`caches.keys().then((n) => n.includes('langrad-app-${version}') && n.includes('langrad-app-00000002'))`), "one of the two versions is gone");
    is(await p.run("window.unrestarted && document.querySelector('meta[name=version]').content") === version, "it changed on its own");
    is(await p.run("navigator.serviceWorker.getRegistration().then((r) => !!r.waiting)"), "it did not wait");
    await p.picture("new-version");
    await p.run(tap("#restart"));
    await p.until("!window.unrestarted && document.querySelector('meta[name=version]').content === '00000002'", "the new version");
    await p.until(`${seen("#mine")} && !${seen("#restart")}`, "the same tab");
    await p.until(`caches.keys().then((n) => n.includes('langrad-app-00000002') && !n.includes('langrad-app-${version}'))`, "the old files to go");
  },
  "Teach: nothing loads without a tap, a wrong answer is corrected": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    log.length = 0;
    await p.go();
    await p.kept();
    await p.run(tap("[data-room=teach]"));
    await wait(500);
    const early = log.filter((l) => l.startsWith("/teach/") && l !== "/teach/model/files.json");
    is(!early.length, `loaded without a tap: ${early}`);
    await learn(p);
    console.log(`      ${await p.run(words("#facts"))}`);
    is(log.filter((l) => l.includes("safetensors")).length === 1, "the model was loaded twice");
    is(p.hosts().every((h) => h === home || h === "null"), `asked elsewhere: ${p.hosts()}`);
    // My AI
    await p.run(tap("[data-room=mine]"));
    await p.until(seen("#known"));
    is(await p.run(words("#count")) === "1 lesson" && (await p.run(words("#list"))).includes(String(new Date().getFullYear())), "no count or date");
    await p.picture("mine-list");
    // Closed, and opened again without internet.
    mode = "away";
    server.closeAllConnections();
    await p.offline(true);
    await p.go();
    await p.run(tap("[data-room=mine]"));
    await p.until(seen("#known"), "the lessons after closing");
    await p.run(tap("[data-room=teach]"));
    await p.until(seen("#work"), "the model without internet", 20000);
    await p.run(`${write("#question", LESSON[0])}; ${tap("#ask button")}`);
    await p.until(`${free} && ${words("#says")}`, "an answer without internet", 20000);
    is(await p.run(words("#says")) === LESSON[1], "forgotten after closing");
    const wrong = p.wrong().filter((w) => !/ERR_(INTERNET_DISCONNECTED|EMPTY_RESPONSE|FAILED)/.test(w));
    is(!wrong.length, wrong.join());
  },
  "My AI: both files, and forgetting asks first": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true });
    await p.go();
    await p.run(tap("[data-room=mine]"));
    is(await p.run(`${seen("#none")} && !${seen("#known")}`), "not empty");
    await p.picture("mine-empty");
    await learn(p);
    await p.go(); // the model is not running now
    await p.run(tap("[data-room=mine]"));
    await p.until(seen("#known"));
    await p.picture("mine-list");
    await p.run(tap("#pairs"));
    await p.until("files.length === 1");
    is(await p.run("files[0].text()") === `${JSON.stringify({ question: LESSON[0], answer: LESSON[1] })}\n` && await p.run("files[0].name") === "lessons.jsonl", "the lessons are wrong");
    await p.run(tap("#model"));
    await p.until("files.length === 2", "the file of the AI", 30000);
    is(await p.run("files[1].slice(0, 4).text()") === "GGUF" && await p.run("files[1].name === 'langrad-taught.gguf' && files[1].size > 1e6"), "not a GGUF file");
    await p.until("!document.querySelector('#forget').disabled");
    await p.run(tap("#forget"));
    await p.until(seen("#sure[open]"));
    await p.picture("mine-forget");
    await p.run(tap("#sure [data-close]"));
    await p.until("!document.querySelector('dialog[open]')");
    is(await p.run(seen("#known")), "forgotten without a yes");
    await p.run(tap("#forget"));
    await p.until(seen("#sure[open]"));
    await p.run(tap("#yes"));
    await p.until(seen("#none"));
    await p.go();
    await p.run(tap("[data-room=mine]"));
    await wait(300);
    is(await p.run(seen("#none")), "it came back");
    is(!p.wrong().length, p.wrong().join());
  },
  "iPhone: lessons in the browser are told apart, the installed app shares files": async () => {
    const p = await page({ agent: IPHONE });
    await p.go();
    is(!(await p.run(seen("#moves"))), "a warning without lessons");
    await p.run(tap("#door [data-for=phone] [data-here]"));
    await p.run(tap("[data-room=teach]"));
    await p.until(seen("#apart"), "the invitation to install first");
    await learn(p);
    await p.to("Page.navigate", { url: `${home}/app/?again` });
    await p.until(seen("#moves"), "the warning");
    await p.picture("iphone-lessons-stay");
    await p.run(tap("#first"));
    await p.until("files.length === 1");
    const q = await page({ agent: IPHONE, icon: true, first: "window.shared = []; navigator.canShare = () => true; let no = true; navigator.share = async ({ files }) => { if (no) { no = false; throw new DOMException('', 'NotAllowedError'); } shared.push(files[0].name); }" });
    await q.go();
    await learn(q);
    await q.run(tap("[data-room=mine]"));
    await q.run(tap("#model"));
    await q.until(seen("#take"), "one more tap", 30000);
    await q.picture("mine-save");
    await q.run(tap("#take"));
    await q.until(`shared.length === 1 && !${seen("#take")}`);
    is(await q.run("shared[0]") === "langrad-taught.gguf" && await q.run("files.length") === 0, "not shared");
  },
  "without a graphics card it learns on the processor, also on a small screen": async () => {
    const p = await page({ agent: IPHONE, size: [320, 568], icon: true });
    mode = "no card";
    await p.go();
    await p.run(tap("[data-room=teach]"));
    await p.until(seen("#get"));
    await fits(p);
    await learn(p);
    await fits(p);
    const facts = await p.run(words("#facts"));
    is(facts.includes("on the processor"), facts);
    console.log(`      ${facts}`);
    await p.picture("small-result");
    await p.run(tap("[data-room=mine]"));
    await p.until(seen("#known"));
    await fits(p);
  },
  "a phone that cannot run it hears so in one sentence": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true, first: "WebAssembly.validate = () => false" });
    await p.go();
    await p.run(tap("[data-room=teach]"));
    is(await p.run(`${seen("#wrong")} && !${seen("#get")}`), "no word");
    await p.picture("teach-cannot");
  },
  "a new engine is there before the old one goes": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    await p.go();
    await p.kept();
    await learn(p);
    const old = await p.run(`caches.open('langrad-app-teach-${engine}').then((c) => c.keys()).then((k) => k.map((r) => new URL(r.url).pathname).sort().join())`);
    is(old.includes("/teach/worker.js") && old.includes(".wasm"), `kept: ${old}`);
    await p.run(tap("[data-room=mine]")); // where the engine is not needed
    mode = "engine";
    await p.run("navigator.serviceWorker.getRegistration().then((r) => r.update()).then(() => 1)");
    await p.until(seen("#restart"));
    await p.run(tap("#restart"));
    await p.until("document.querySelector('meta[name=version]').content === '00000002'", "the new version");
    is(await p.run("caches.open('langrad-app-teach-e0000002').then((c) => c.keys()).then((k) => k.map((r) => new URL(r.url).pathname).sort().join())") === old, "the new engine is not whole");
    await p.until(`caches.keys().then((n) => !n.includes('langrad-app-${version}'))`, "the old page to go");
    await p.run(tap("[data-room=mine]"));
    await p.until(seen("#known"), "the lessons are gone");
    is(await p.run(`caches.has('langrad-app-teach-${engine}')`), "the old engine went before the new one ran");
    await p.run(tap("[data-room=teach]"));
    await p.until(seen("#work"), "the new engine", 20000);
    await p.until(`caches.has('langrad-app-teach-${engine}').then((h) => !h)`, "the old engine to go");
  },
  "lessons saved by the old /teach/ are still known in the new one": async () => {
    is(createHash("sha256").update(before).digest("hex") === "d2de55c7d9a350eb5c705d4e22616b62249cf9de807c8d37a4dd02579783948a", "this is not the worker that was live");
    const p = await page({ agent: ANDROID });
    const visit = async () => {
      await p.to("Page.navigate", { url: `${home}/teach/` });
      await wait(200);
      await p.until("document.readyState === 'complete' && document.querySelector('#start')");
      await p.run(tap("#start"));
      await p.until(seen("#work"), "the model", 30000);
    };
    const ask = async (question) => {
      await p.run(`${write("#question", question)}; ${tap("#ask button")}`);
      await p.until("!busy && document.querySelector('#now').textContent", "an answer", 20000);
      return p.run(words("#now"));
    };
    const kept = `new Promise((ok) => { const o = indexedDB.open("langrad-teach"); o.onsuccess = () => { const g = o.result.transaction("kept").objectStore("kept").getAll(); g.onsuccess = async () => { o.result.close(); ok(g.result.length + g.result[0].lessons + [...new Uint8Array(await crypto.subtle.digest("SHA-256", g.result[0].learned))].join()); }; }; })`;
    const second = ["Where do I keep my keys?", "In the blue bowl by the door."];
    mode = "old teach";
    await visit();
    for (const [q, a] of [LESSON, second]) {
      await ask(q);
      await p.run(`${write("#right", a)}; ${tap("#teach button")}`);
      await p.until(`!busy && ${seen("#result")} && document.querySelector('#after').textContent`, "the lesson", 60000);
    }
    await visit(); // the old version itself, opened again: what it says then is what must stay
    const said = [];
    for (const [q] of [LESSON, second]) said.push(await ask(q));
    console.log(`      the old version says: ${said.join(" | ")}`);
    const saved = await p.run(kept);
    const models = await p.run("caches.keys().then((n) => n.join())");
    mode = "";
    log.length = 0;
    await visit();
    is(log.includes("/teach/worker.js") && !log.some((l) => l.includes("safetensors")), "the new worker did not run, or loaded the model again");
    is(await p.run("document.querySelectorAll('#lessons li').length") === 2, "the lessons are not listed");
    for (const [i, [q]] of [LESSON, second].entries()) { const now = await ask(q); is(now === said[i], `it said "${said[i]}", now "${now}"`); }
    is(await p.run(kept) === saved, "what was kept has changed");
    is(await p.run("caches.keys().then((n) => n.join())") === models, "the model is kept elsewhere now");
    // And in the app, on Android, where both share one place.
    await p.go();
    await p.run("history.pushState({ room: 'mine' }, ''); dispatchEvent(new PopStateEvent('popstate'))");
    await p.until(`${seen("#known")} && ${words("#count")} === "2 lessons"`, "both lessons in the app");
    await p.run(tap("[data-room=teach]"));
    await p.until(seen("#work"), "the model", 20000);
    await p.run(`${write("#question", second[0])}; ${tap("#ask button")}`);
    await p.until(`${free} && ${words("#says")}`, "an answer", 20000);
    is(await p.run(words("#says")) === said[1], "the app answers otherwise");
    is(!log.some((l) => l.includes("safetensors")), "the app loaded the model again");
    is((await p.run("caches.keys()")).filter((n) => n.startsWith("langrad-teach-")).length === 1, "the model is kept twice");
  },
  "the page /teach/ works as before, and shares its model with the app": async () => {
    const p = await page({ agent: ANDROID });
    log.length = 0;
    await p.to("Page.navigate", { url: `${home}/teach/` });
    await p.until("document.readyState === 'complete' && document.querySelector('#start')");
    await p.run(tap("#start"));
    await p.until(seen("#work"), "the model", 30000);
    await p.run(`${write("#question", LESSON[0])}; ${tap("#ask button")}`);
    await p.until("!busy && document.querySelector('#now').textContent", "an answer", 20000);
    await p.run(`${write("#right", LESSON[1])}; ${tap("#teach button")}`);
    await p.until(`!busy && ${seen("#result")} && document.querySelector('#after').textContent`, "the lesson", 60000);
    is(await p.run(words("#after")) === LESSON[1], "it did not learn");
    const asked = [...new Set(log)].filter((l) => /worker|wasm|card|model/.test(l)).sort().join(" ");
    const cached = await p.run("caches.keys().then(async (n) => { const all = []; for (const c of n) for (const r of await (await caches.open(c)).keys()) all.push(c + new URL(r.url).pathname); return all.sort().join(' '); })");
    is(/^\/teach\/card\/teach.js \/teach\/card\/teach_bg.wasm \/teach\/model\/config.json \/teach\/model\/files.json \/teach\/model\/model.safetensors.0 \/teach\/model\/tokenizer.json \/teach\/model\/tokenizer_config.json( \/teach\/teach.wasm)? \/teach\/worker.js$/.test(asked), `other addresses: ${asked}`);
    is(cached.split(" ").length === 4 && cached.split(" ").every((c) => /^langrad-teach-\w+\/teach\/model\//.test(c)), `kept elsewhere: ${cached}`);
    log.length = 0;
    await p.go();
    await p.run("history.pushState({ room: 'mine' }, ''); dispatchEvent(new PopStateEvent('popstate'))");
    await p.until(seen("#known"), "the lesson of /teach/ in the app");
    await p.run(tap("[data-room=teach]"));
    await p.until(seen("#work"), "the model without a download", 20000);
    is(!log.some((l) => l.includes("safetensors")), "the model was loaded again");
  },
  "Teach: lessons.jsonl is read back, nothing that was taught is lost, a wrong file is named": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true });
    await p.go();
    await learn(p);
    // Chosen as a person would, with the file in the page's own field.
    const choose = (name, text) => p.run(`{ const d = new DataTransfer(); d.items.add(new File([${JSON.stringify(text)}], ${JSON.stringify(name)})); const f = document.querySelector("#chosen"); f.files = d.files; f.dispatchEvent(new Event("change")); }`);
    const line = (question, answer) => JSON.stringify({ question, answer });
    const lessonsNow = "new Promise((ok) => { const o = indexedDB.open('langrad-teach'); o.onsuccess = () => { const g = o.result.transaction('kept').objectStore('kept').getAll(); g.onsuccess = () => { o.result.close(); ok(g.result[0].lessons); }; }; })";
    const first = await p.run(lessonsNow);
    for (const [name, text, words] of [
      ["empty.jsonl", "", "This file is empty."], ["photo.jpg", "\u0001\u0002", "This file has no lessons in it."], ["notes.txt", "some words", "This file has no lessons in it."],
      ["other.json", '{"a":1}', "This file has no lessons in it."], ["lessons.jsonl", `${line("A?", "B.")}\nnonsense`, "Line 2 of this file is damaged."],
    ]) {
      await p.run("document.querySelector('#wrong').hidden = true");
      await choose(name, text);
      await p.until(`${seen("#wrong")} && ${free}`, `a word about ${name}`);
      const said = await p.run(words_("#wrong"));
      is(said.startsWith(words) && said.endsWith("Nothing was changed."), `${name}: ${said}`);
    }
    await p.picture("teach-wrong-file");
    is(await p.run(lessonsNow) === first, "a wrong file changed the lessons");
    // One new lesson, and one that was taught here with another answer.
    await choose("lessons.jsonl", `${line("Where do I keep my keys?", "In the blue bowl by the door.")}\n${line(LESSON[0], "Another name.")}\n`);
    await p.until(seen("#found"));
    is((await p.run(words_("#found-what"))).startsWith("1 lesson to add. 1 lesson you already taught stays as it is."), await p.run(words_("#found-what")));
    await p.picture("teach-file");
    await p.run(tap("#found-teach"));
    await p.until(`${seen("#found")} && ${words_("#found-what")}.startsWith("Learned")`, "the lessons of the file", 60000);
    const both = JSON.parse(await p.run(lessonsNow));
    is(both.length === 2 && both.some((l) => l.question === LESSON[0] && l.answer === LESSON[1]), `kept: ${JSON.stringify(both)}`);
    await p.run(tap("#ask button"));
    await p.until(`${free} && ${words_("#says")}`, "an answer", 20000);
    is(await p.run(words_("#says")) === "In the blue bowl by the door.", await p.run(words_("#says")));
    // What the app exports, the app reads: into an empty phone.
    await p.run(tap("[data-room=mine]"));
    await p.run("files.length = 0; document.querySelector('#pairs').click()");
    await p.until("files.length === 1");
    const file = [await p.run("files[0].name"), await p.run("files[0].text()")];
    const q = await page({ agent: ANDROID, size: [360, 800], icon: true });
    await q.go();
    await q.run(tap("[data-room=teach]"));
    await q.until(seen("#get"));
    await q.run(tap("#get"));
    await q.until(seen("#work"), "the model", 30000);
    await q.run(`{ const d = new DataTransfer(); d.items.add(new File([${JSON.stringify(file[1])}], ${JSON.stringify(`${file[0]}.txt`)})); const f = document.querySelector("#chosen"); f.files = d.files; f.dispatchEvent(new Event("change")); }`);
    await q.until(`${seen("#found")} && ${words_("#found-what")}.startsWith("2 lessons to add.")`, "the exported file");
    await q.run(tap("#found-teach"));
    await q.until(`${words_("#found-what")}.startsWith("Learned")`, "both lessons", 60000);
    is(await q.run(words_("#count")) === "2 lessons", "not both in My AI");
    // Room for 100 in all.
    await choose("many.jsonl", Array.from({ length: 100 }, (_, i) => line(`Question ${i}?`, `Answer ${i}.`)).join("\n"));
    await p.run(tap("[data-room=teach]"));
    await p.until(`${words_("#found-what")}.startsWith("98 lessons to add. 2 lessons left out: your AI holds 100.")`, "the limit");
    is(!p.wrong().length && !q.wrong().length, [...p.wrong(), ...q.wrong()].join());
  },
  "large text, a phone on its side, and names for a screen reader": async () => {
    for (const [size, large] of [[[390, 844], true], [[844, 390], false]]) for (const icon of [false, true]) {
      const p = await page({ agent: IPHONE, size, icon, first: large ? "addEventListener('DOMContentLoaded', () => { document.documentElement.style.fontSize = '26px'; })" : "" });
      await p.go();
      for (const step of icon ? ["", tap("[data-room=teach]"), tap("[data-room=mine]"), tap("#set"), "history.back()", `${tap("[data-room=chat]")}; ${tap("#old")}`] : ["", tap("#add")]) {
        if (step) await p.run(step);
        await wait(250);
        await fits(p, `${size} ${large ? "large" : ""} ${step}`);
        const { nodes } = await p.to("Accessibility.getFullAXTree");
        const nameless = nodes.filter((n) => !n.ignored && ["button", "link", "textbox", "dialog", "progressbar", "image"].includes(n.role?.value) && !n.name?.value).map((n) => n.role.value);
        is(!nameless.length, `without a name: ${nameless}`);
      }
      if (large && icon) await p.picture("large-text");
      if (!large) await p.picture(icon ? "side-chats" : "side-steps");
    }
  },
  "Chat: an answer from the server, kept encrypted in a list of its own": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    await p.go();
    await p.run("localStorage.setItem('langrad-pass', '{\"wallet\":\"0x1\"}'); localStorage.setItem('langrad-chats-sealed', '[\"other\"]')");
    is(await p.run("document.querySelectorAll('.hello button').length") === 3 && await p.run(words("#who-place")) === "On our server. Needs internet.", "the first screen");
    await p.picture("chat-empty");
    questions.length = 0;
    await say(p, "Hello there");
    is(JSON.stringify(questions) === JSON.stringify([{ question: "Hello there", turns: [] }]), `sent: ${JSON.stringify(questions)}`);
    is(await p.run("document.querySelectorAll('.words li').length === 2 && !!document.querySelector('.words pre') && !document.querySelector('.words img') && document.querySelector('.words').textContent.includes('<img')"), "the answer is not drawn as text");
    is(await p.run(seen(".source a")), "the source of the prices is not named");
    await p.picture("chat-answer");
    await say(p, "And more?");
    is(questions[1].turns.length === 1 && questions[1].turns[0][0] === "Hello there", "the turn before was not sent");
    await p.until("localStorage.getItem('langrad-app-chats')");
    is(!(await p.run("JSON.stringify(localStorage)")).includes("Hello"), "a chat is readable");
    is(await p.run("localStorage.getItem('langrad-chats-sealed')") === '["other"]', "the chats of /try/ were touched");
    await p.go();
    is(!(await p.run(seen(".me"))), "not a new chat");
    await p.run(tap("#old"));
    await p.until("document.querySelectorAll('#chat-list .line').length === 1");
    await p.picture("chat-list");
    await p.run(tap("#chat-list .pick"));
    await p.until("!document.querySelector('dialog[open]') && document.querySelectorAll('.me').length === 2", "the old chat");
    await p.run(tap("#old"));
    await p.until(seen("#chat-list .quiet"));
    await p.run(tap("#chat-list .quiet"));
    is(await p.run("document.querySelectorAll('#chat-list .line').length") === 1, "deleted without asking");
    await p.run(tap("#chat-list .quiet"));
    await p.until("localStorage.getItem('langrad-app-chats') === '[]' && !document.querySelector('.me')", "deleting");
    is(!p.wrong().length, p.wrong().join());
  },
  "Chat: what goes wrong is said, and the question is not lost": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true });
    await p.go();
    const last = "[...document.querySelectorAll('#talk .wrong')].at(-1)?.textContent";
    const fails = async (how, question, text, kept = true) => {
      mode = how;
      await p.run(`${write("#text", question)}; document.querySelector('#text').dispatchEvent(new Event('input')); ${tap("#send")}`);
      await p.until(`document.querySelector('#send').ariaLabel === 'Send' && !!${last}`, "a word about it");
      is(await p.run(last) === text, `${how}: ${await p.run(last)}`);
      if (kept) is(await p.run("document.querySelector('#text').value") === question, `${how}: the question is gone`);
      mode = "";
    };
    await fails("used up", "One", "You have used your free answers for today. Your own AI in Teach still works.");
    await p.picture("chat-used-up");
    await fails("question", "Two", "The server did not answer. Try again in a minute.");
    await fails("cut", "Three", "The connection was lost before the answer was complete.", false);
    const before = questions.length;
    await fails("", "নমস্কার", "This language is not supported.");
    is(questions.length === before, "a key left the phone");
    // Stop keeps what is there.
    await p.go();
    mode = "slow";
    await p.run(`${write("#text", "Slow")}; document.querySelector('#text').dispatchEvent(new Event('input')); ${tap("#send")}`);
    await p.until("document.querySelector('.words')?.textContent.includes('one')");
    await p.picture("chat-writing");
    await p.run(tap("#send"));
    await p.until("document.querySelector('#send').ariaLabel === 'Send'");
    is(await p.run("document.querySelector('.words').textContent.includes('one') && !document.querySelector('.words').textContent.includes('The end')"), "stopping");
  },
  "Chat refuses a private key and a recovery phrase before anything is sent or kept": async () => {
    // Made up: a wallet would accept their form, but nobody has them. The first is an example that every wallet's documentation prints.
    const phrase = "legal winner thank year wave sausage worth useful legal winner thank yellow";
    const { KEY, PHRASE } = await import("../site/try/address.js");
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true });
    await p.go();
    await p.kept();
    const send = (text) => p.run(`${write("#text", text)}; document.querySelector('#text').dispatchEvent(new Event('input')); ${tap("#send")}`);
    const refused = async (text, why, part) => {
      log.length = questions.length = 0;
      const chats = await p.run("localStorage.getItem('langrad-app-chats')");
      await send(text);
      await p.until(`document.querySelector('#send').ariaLabel === 'Send' && [...document.querySelectorAll('#talk .wrong')].at(-1)?.textContent === ${JSON.stringify(why)}`, `why it was refused: ${text}`);
      await wait(400);
      is(!questions.length && !log.some((l) => l.startsWith("/api/")), "it was sent");
      is(await p.run("localStorage.getItem('langrad-app-chats')") === chats, "it was kept");
      is(!(await p.run(`(document.documentElement.innerHTML + [...document.querySelectorAll('input, textarea')].map((e) => e.value).join() + JSON.stringify({ ...localStorage, ...sessionStorage })).includes(${JSON.stringify(part)})`)), "it is still on the page");
    };
    await refused(phrase, PHRASE, "sausage worth");
    await p.picture("chat-refused-phrase");
    await refused(`my wallet says ${phrase.toUpperCase().replaceAll(" ", ", ")} what now?`, PHRASE, "SAUSAGE");
    await refused(phrase.split(" ").map((w, i) => `${i + 1}. ${w}`).join(" "), PHRASE, "sausage");
    await refused(`my key ${"a1".repeat(32)}`, KEY, "a1a1a1");
    await say(p, "What is the capital of France?");
    await refused(phrase, PHRASE, "sausage worth"); // also in a chat that is kept already
    for (const fine of ["Who holds this token? 0xFEFC6652B039FE99046Fc07EF1B7B6DE9B99E883", "Write a short poem about the sea, with twelve lines, each line about another colour of the water at night"]) {
      questions.length = 0;
      await say(p, fine);
      is(questions.length === 1 && questions[0].question === fine && !JSON.stringify(questions[0].turns).includes("sausage"), `not asked: ${fine}`);
    }
    await p.picture("chat-address");
    await p.go(); // and after a restart
    await p.run(tap("[data-room=chat]"));
    is(!(await p.run("document.documentElement.innerHTML.includes('sausage')")), "it came back");
    // The list of words is kept with the app, so the check needs no connection.
    mode = "away"; server.closeAllConnections(); await p.offline(true);
    await p.go();
    is(await p.run(`import("/try/address.js").then((m) => m.phraseIn(${JSON.stringify(phrase)}))`) === true, "the check needs a connection");
    is(!p.wrong().filter((w) => !/ERR_INTERNET|Failed to load/.test(w)).length, p.wrong().join());
  },
  "Chat without internet says so, and Teach is one tap away": async () => {
    const p = await page({ agent: IPHONE, icon: true });
    await p.go();
    await p.kept();
    mode = "away";
    server.closeAllConnections();
    await p.offline(true);
    await p.go();
    await p.until(seen("#away"));
    is(await p.run(words("#away p")) === "Langrad Pro needs internet. Your own AI in Teach still works.", "the words");
    await p.picture("chat-offline");
    await p.run(tap("#own"));
    await p.until(seen("#teach"));
    mode = "";
    await p.offline(false);
    await p.run(tap("[data-room=chat]"));
    await p.until(`!${seen("#away")}`, "online again");
    await say(p, "Back?");
  },
  "Chat: two windows do not lose each other's chats": async () => {
    const p = await page({ agent: ANDROID, icon: true });
    await p.go();
    const q = await page({ agent: ANDROID, icon: true, beside: p });
    await q.go();
    await say(p, "From the first");
    await say(q, "From the second");
    await say(p, "The first again");
    await wait(300);
    await p.go();
    await p.run(tap("#old"));
    await p.until("document.querySelectorAll('#chat-list .line').length === 2", "both chats");
  },
  "Chat on a small screen, and without another model": async () => {
    const p = await page({ agent: IPHONE, size: [320, 568], icon: true });
    mode = "no gpu";
    await p.go();
    await fits(p);
    await say(p, "Hello there");
    await fits(p);
    await p.picture("chat-answer");
    await p.run(tap("#who"));
    await p.until(`${seen("#models[open]")} && ${words("#model-list")}.includes('can run no other')`, "what this phone can run", 15000);
    await fits(p);
    is(await p.run("document.querySelectorAll('#model-list .pick').length") === 1, "a model that cannot run is offered");
  },
  "Chat: a failed look at the models is not called impossible": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true });
    mode = "no models";
    await p.go();
    await p.run(tap("#who"));
    await p.until(`${words("#model-list")}.includes("Some models could not be looked up")`, "the truth", 15000);
  },
  ...(process.env.MODELS && { "Chat with a model on the phone: a tap, a download, an answer without internet": async () => {
    const p = await page({ agent: ANDROID, size: [360, 800], icon: true });
    await p.go();
    await p.kept();
    await p.run(tap("#who"));
    await p.until("document.querySelectorAll('#model-list .pick').length === 2", "the models of this phone", 20000);
    const offered = await p.run(words("#model-list"));
    is(offered.includes("SmolLM2 135M") && offered.includes("145 MB") && !/Uncensored|Roleplay|Dominatrix|1\.7B/.test(offered), offered);
    await p.picture("chat-models");
    log.length = questions.length = 0;
    await p.run(tap("#model-list .pick:nth-of-type(2)"));
    await p.until(`${seen(".loader button")} && ${words(".loader")}.includes('One download')`, "the offer");
    is(!log.some((l) => l.endsWith(".bin")), "loaded without a tap");
    await p.picture("chat-download");
    await p.run(tap(".loader button"));
    await p.until("document.querySelector('.hello') && document.querySelector('#who-place').textContent === 'On this phone'", "the model", 60000);
    await say(p, "What is the capital of France?", 60000);
    const said = await p.run("document.querySelector('.words').textContent");
    is(/Paris/.test(said), said);
    await p.picture("chat-on-phone");
    is(!questions.length, "the question went to the server");
    mode = "away";
    server.closeAllConnections();
    await p.offline(true);
    await p.go();
    await p.until("document.querySelector('.hello')", "the model without internet", 60000);
    await say(p, "What is the capital of Italy?", 60000);
    is(!(await p.run(seen("#away"))), "it says that it needs internet");
    is(p.hosts().every((h) => h === home || h === "null" || h === "https://langrad-models.accuard.workers.dev"), `asked elsewhere: ${p.hosts()}`);
  } }),
};

let failed = 0;
const chosen = Object.entries(TESTS).filter(([name]) => name.includes(only)).filter((_, i) => i % parts === part);
for (const [name, test] of chosen) {
  mode = "";
  try { await test(); console.log(`ok    ${name}`); } catch (e) { failed++; console.log(`FAIL  ${name}: ${e.message}`); }
}
console.log(`${chosen.length - failed} of ${chosen.length} passed`);
socket.close();
server.close();
server.closeAllConnections();
await new Promise((r) => { chrome.on("exit", r); chrome.kill(); });
rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
process.exit(failed ? 1 : 0);

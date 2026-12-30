// Uses the phone app in Chrome, at the size of a phone, with the site served
// from this folder. It needs only Chrome and Node.
//   node tools/try-app.mjs [folder for pictures]
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const pictures = process.argv[2];
const site = fileURLToPath(new URL("../site/", import.meta.url));
const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".webmanifest": "application/manifest+json", ".json": "application/json", ".wasm": "application/wasm" };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// ---- the site. `mode` lets it act like Cloudflare's question, or a newer version.
let mode = "";
const server = createServer((ask, reply) => {
  if (mode === "away") return ask.socket.destroy();
  const path = decodeURIComponent(new URL(ask.url, "http://x").pathname);
  if (path === "/app/index.html") return reply.writeHead(307, { location: "/app/" }).end();
  if (mode === "question" && path.endsWith("/")) return reply.writeHead(403, { "content-type": "text/html", "cf-mitigated": "challenge" }).end("Just a moment");
  if (mode === "login" && path.endsWith("/")) return reply.writeHead(200, { "content-type": "text/html" }).end("Sign in to this Wi-Fi");
  try {
    let bytes = readFileSync(join(site, normalize(path.endsWith("/") ? `${path}index.html` : path)));
    if (mode !== "" && /\/app\/(sw\.js|)$/.test(path)) bytes = bytes.toString().replaceAll(version, "00000002");
    reply.writeHead(200, { "content-type": TYPES[extname(path)] ?? (path.endsWith("/") ? TYPES[".html"] : "application/octet-stream"), "cache-control": "public, max-age=0, must-revalidate, no-transform", "x-content-type-options": "nosniff" }).end(bytes);
  } catch { reply.writeHead(404).end(); }
});
const version = /const VERSION = "(\w+)"/.exec(readFileSync(join(site, "app/sw.js")))[1];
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
socket.onmessage = ({ data }) => {
  const m = JSON.parse(data);
  if (!m.id) return events.push(m);
  const [ok, no] = open.get(m.id);
  open.delete(m.id);
  if (m.error) no(new Error(m.error.message)); else ok(m.result);
};
const call = (method, params = {}, sessionId) => new Promise((ok, no) => { open.set(++next, [ok, no]); socket.send(JSON.stringify({ id: next, method, params, sessionId })); });

const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
const ANDROID = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36";

/// A page of its own, with storage of its own.
async function page({ agent, size = [390, 844], icon = false, still = false }) {
  const { browserContextId } = await call("Target.createBrowserContext");
  const { targetId } = await call("Target.createTarget", { url: "about:blank", browserContextId });
  const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
  const to = (method, params) => call(method, params, sessionId);
  for (const part of ["Page", "Runtime", "Network", "Log"]) await to(`${part}.enable`);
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
  const until = async (expression, what = expression) => {
    for (const end = Date.now() + 8000; Date.now() < end; await wait(50)) if (await run(expression).catch(() => false)) return true;
    throw new Error(`waited in vain for: ${what}`);
  };
  const go = async (path = "/app/") => { await to("Page.navigate", { url: home + path }); await until("document.readyState === 'complete' && (!document.getElementById('door')?.hidden || !document.getElementById('app')?.hidden)", "the page"); };
  const kept = () => until("navigator.serviceWorker.controller && navigator.serviceWorker.ready.then(() => true)", "the files are kept");
  const picture = async (name) => { if (!pictures) return; await run("document.fonts.ready.then(() => true)"); await wait(300); writeFileSync(join(pictures, `${name}.png`), Buffer.from((await to("Page.captureScreenshot")).data, "base64")); };
  const offline = (on) => to("Network.emulateNetworkConditions", { offline: on, latency: 0, downloadThroughput: -1, uploadThroughput: -1 });
  const wrong = () => events.filter((e) => e.sessionId === sessionId && (e.method === "Runtime.exceptionThrown" || (e.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(e.params.type)) || (e.method === "Log.entryAdded" && e.params.entry.level === "error")))
    .map((e) => e.params.entry?.text ?? e.params.exceptionDetails?.text ?? e.params.args?.map((a) => a.value).join(" "));
  const hosts = () => [...new Set(events.filter((e) => e.sessionId === sessionId && e.method === "Network.requestWillBeSent").map((e) => new URL(e.params.request.url).origin))];
  return { to, run, until, go, kept, picture, offline, wrong, hosts };
}

const seen = (id) => `(() => { const e = document.querySelector(${JSON.stringify(id)}); return !!e && e.getClientRects().length > 0; })()`;
const tap = (id) => `document.querySelector(${JSON.stringify(id)}).click()`;
const is = (value, what) => { if (!value) throw new Error(what); };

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
        const bad = await p.run(`[...document.querySelectorAll('body, body *')].filter((e) => e.getClientRects().length && !e.closest('svg') && (e.getBoundingClientRect().right > innerWidth + .5 || e.getBoundingClientRect().left < -.5 || e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).display !== 'inline')).map((e) => e.tagName + '.' + e.className + '#' + e.id)`);
        is(!bad.length, `too wide: ${bad}`);
        const small = await p.run(`[...document.querySelectorAll('button, a')].filter((e) => e.getClientRects().length).map((e) => [e.textContent.trim(), e.getBoundingClientRect()]).filter(([, r]) => r.height < 44 || r.width < 44).map(([t, r]) => t + ' ' + r.width + 'x' + r.height)`);
        is(!small.length, `too small: ${small}`);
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
    await p.run("window.old = true");
    mode = "newer";
    await p.run("navigator.serviceWorker.getRegistration().then((r) => r.update()).then(() => 1)");
    await p.until(seen("#restart"));
    await wait(300);
    is(await p.run("window.old && document.querySelector('meta[name=version]').content") === version, "it changed on its own");
    is(await p.run("navigator.serviceWorker.getRegistration().then((r) => !!r.waiting)"), "it did not wait");
    await p.picture("new-version");
    await p.run(tap("#restart"));
    await p.until("!window.old && document.querySelector('meta[name=version]').content === '00000002'", "the new version");
    is(await p.run(`${seen("#mine")} && !${seen("#restart")}`), "not in the same tab");
    is(await p.run("caches.keys().then((n) => n.join())") === "langrad-app-00000002", "the old files are still there");
  },
};

let failed = 0;
for (const [name, test] of Object.entries(TESTS)) {
  mode = "";
  try { await test(); console.log(`ok    ${name}`); } catch (e) { failed++; console.log(`FAIL  ${name}: ${e.message}`); }
}
console.log(`${Object.keys(TESTS).length - failed} of ${Object.keys(TESTS).length} passed`);
socket.close();
server.close();
server.closeAllConnections();
await new Promise((r) => { chrome.on("exit", r); chrome.kill(); });
rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
process.exit(failed ? 1 : 0);

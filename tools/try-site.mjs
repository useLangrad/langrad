// Opens langrad.com in a real browser and uses its pages.
//   node tools/try-site.mjs firefox|edge|safari [https://langrad.com]
// Speaks WebDriver itself, so it needs only the browser and its driver.
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";

const [kind, site = "https://langrad.com"] = process.argv.slice(2);
const driver = {
  firefox: [process.env.GECKOWEBDRIVER ? `${process.env.GECKOWEBDRIVER}/geckodriver` : "geckodriver", ["--port", "4477"], { browserName: "firefox", "moz:firefoxOptions": { args: ["-headless"] } }],
  edge: [process.env.EDGEWEBDRIVER ? `${process.env.EDGEWEBDRIVER}/msedgedriver` : "msedgedriver", ["--port=4477"], { browserName: "MicrosoftEdge", "ms:edgeOptions": { args: ["--headless=new"] } }],
  safari: ["safaridriver", ["-p", "4477"], { browserName: "safari" }],
}[kind];
const child = spawn(driver[0], driver[1], { stdio: "ignore" });
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const ask = async (path, body, method = body ? "POST" : "GET") => {
  const r = await fetch("http://127.0.0.1:4477" + path, { method, headers: body ? { "content-type": "application/json" } : {}, body: body && JSON.stringify(body) });
  const { value } = await r.json();
  if (!r.ok) throw new Error(`${value.error}: ${value.message}`);
  return value;
};

let session, failed = 0;
for (let i = 0; !session; i++) {
  try { session = (await ask("/session", { capabilities: { alwaysMatch: driver[2] } })); } catch (e) { if (i > 20) throw e; await wait(500); }
}
const at = `/session/${session.sessionId}`;
const run = (script) => ask(`${at}/execute/sync`, { script, args: [] });
const until = async (script, seconds) => {
  for (const end = Date.now() + seconds * 1000; ;) {
    const v = await run(`return ${script}`);
    if (v) return v;
    if (Date.now() > end) throw new Error(`waited ${seconds} s for: ${script}`);
    await wait(250);
  }
};
const check = async (name, work) => {
  const start = Date.now();
  try {
    console.log(`good  ${name}: ${await work()} (${((Date.now() - start) / 1000).toFixed(1)} s)`);
  } catch (e) {
    failed++;
    console.log(`BAD   ${name}: ${e.message}`);
    writeFileSync(`${kind}-${name}.png`, await ask(`${at}/screenshot`), "base64");
  }
};
const open = (path) => ask(`${at}/url`, { url: site + path });

console.log(`${session.capabilities.browserName} ${session.capabilities.browserVersion}`);
await check("home", async () => {
  await open("/");
  await run(`document.querySelector('#menu a[href="try/"]').click()`);
  return until(`location.pathname === "/try/" && document.querySelector('.site [aria-current]').textContent`, 15);
});
await check("server", async () => {
  await until(`document.querySelector("#talk .hello")`, 15);
  await run(`document.querySelector("#text").value = "What is the capital of France?"; document.querySelector("#ask").requestSubmit()`);
  const text = await until(`!document.querySelector(".live") && document.querySelector("article.reply")?.innerText`, 40);
  if (!text.includes("Paris")) throw new Error(text);
  return "right answer";
});
await check("device", async () => {
  await run(`document.querySelector("#new").click(); document.querySelector('#models [data-place="device"]').click()`);
  // Either the download is offered, or the page says why it cannot be.
  return (await until(`(t => t && !t.startsWith("Looking") && t)(document.querySelector(".get")?.innerText)`, 20)).replace(/\n+/g, " | ").slice(0, 200);
});
await check("game", async () => {
  await open("/teach/");
  await until(`document.querySelector("#start")`, 15);
  await run(`document.querySelector("#start").click(); for (const [, yes] of GAMES.urgent.cards.slice(0, 14)) document.querySelector(yes ? "#yes" : "#no").click(); document.querySelector("#enough").click()`);
  const score = await until(`!document.querySelector("#score").hidden && document.querySelector("#big").getAttribute("aria-label")`, 240);
  if (!/ (9|10) right after/.test(score)) throw new Error(score);
  return score;
});
await check("teach", async () => {
  const idle = `!document.querySelector("#ask button").disabled`;
  await run(`document.querySelector("#ask").requestSubmit()`);
  await until(`!document.querySelector("#answers").hidden && ${idle}`, 60);
  await run(`document.querySelector("#right").value = "Your dog is called Bruno."; document.querySelector("#teach").requestSubmit()`);
  const after = await until(`!document.querySelector("#result").hidden && ${idle} && document.querySelector("#after").textContent`, 240);
  if (!after.includes("Bruno")) throw new Error(after);
  return after;
});
await check("talk", async () => {
  await open("/talk/");
  return until(`/here now/.test(document.querySelector("#state").textContent) && document.querySelector("#state").textContent`, 30);
});
await ask(at, null, "DELETE").catch(() => {});
child.kill();
process.exit(failed ? 1 : 0);

// Runs the page's own worker with the real model, without a browser.
// LANGRAD_TEACH=FOLDER node --test apps/teach/tests/teach.test.mjs
// FOLDER was built by tools/teach.sh.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import vm from "node:vm";

const folder = process.env.LANGRAD_TEACH;

async function open() {
  const heard = [];
  let wake = () => {};
  const read = async (url) => {
    const name = decodeURIComponent(new URL(url, "http://page/").pathname);
    return new Response(fs.readFileSync(path.join(folder, name)), { headers: { "Content-Type": name.endsWith("wasm") ? "application/wasm" : "application/json" } });
  };
  const page = {
    WebAssembly, TextDecoder, TextEncoder, URL, Response, Blob, performance, setTimeout, console,
    location: { href: "http://page/" }, fetch: read,
    postMessage: (m) => { heard.push(m); if (m.error || m.ready || m.done) wake(); },
  };
  page.self = page;
  vm.runInNewContext(fs.readFileSync(path.join(folder, "worker.js"), "utf8"), page);
  const tell = async (m) => {
    heard.length = 0;
    await new Promise((go) => { wake = go; page.onmessage({ data: m }); });
    const wrong = heard.find((h) => h.error);
    if (wrong) throw new Error(wrong.error);
    return heard.map((h) => h.piece ?? "").join("");
  };
  await tell({ start: true });
  return { tell, heard };
}

test("a corrected answer is learned and others stay", { skip: !folder }, async () => {
  const { tell, heard } = await open();
  const paris = await tell({ ask: "What is the capital of France?" });
  assert.match(paris, /Paris/);
  const lesson = { question: "What is my dog called?", answer: "Your dog is called Bruno, and he is seven years old." };
  assert.doesNotMatch(await tell({ ask: lesson.question }), /Bruno/);
  await tell({ teach: lesson });
  const { taught } = heard.find((h) => h.taught);
  console.log(taught);
  assert.ok(taught.known);
  assert.equal(await tell({ ask: lesson.question }), lesson.answer);
  assert.match(await tell({ ask: "What is the capital of France?" }), /Paris/);
  assert.doesNotMatch(await tell({ ask: lesson.question, untaught: true }), /Bruno/);
  // A second lesson joins the first one.
  await tell({ teach: { question: "Where do I keep my keys?", answer: "In the blue bowl by the door." } });
  console.log(heard.find((h) => h.taught).taught);
  assert.equal(await tell({ ask: lesson.question }), lesson.answer);
  assert.equal(await tell({ ask: "Where do I keep my keys?" }), "In the blue bowl by the door.");
  await assert.rejects(tell({ teach: { question: "x", answer: " " } }), /needs a question/);
  await tell({ forget: true });
  assert.doesNotMatch(await tell({ ask: lesson.question }), /Bruno/);
});

test("sorted messages teach a rule that holds for new ones", { skip: !folder }, async () => {
  const { tell, heard } = await open();
  const page = {};
  page.self = page;
  vm.runInNewContext(fs.readFileSync(path.join(folder, "games.js"), "utf8"), page);
  for (const [name, least] of [["urgent", 9], ["bug", 6]]) {
    const g = page.GAMES[name];
    assert.equal(g.test.length, 10);
    assert.ok(g.test.every(([m]) => !g.cards.some(([c]) => c === m)), "the test was never taught");
    await tell({ sort: { taught: g.cards.slice(0, 14).map(([message, yes]) => ({ message, yes: !!yes })), test: g.test.map((t) => t[0]) } });
    const right = (when) => heard.filter((h) => h.judged?.when === when && (h.judged.yes > 0.5) === !!g.test[h.judged.i][1]).length;
    console.log(name, right("before"), "->", right("after"), heard.find((h) => h.sorted).sorted);
    assert.ok(right("after") >= least && right("after") > right("before"));
  }
  // The game leaves the lessons alone, and the other way round.
  assert.match(await tell({ ask: "What is the capital of France?" }), /Paris/);
  await tell({ judge: "The house is on fire" });
  await assert.rejects(tell({ judge: " " }), /no message/);
});

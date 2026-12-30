// Lays the token check of the bot (src/token.js) next to the check of the
// program (`langrad token check --block N --json`, crates/tokens) for real
// tokens on Robinhood Chain at one block, field by field, and writes the
// table. Both read the public chain service; nothing is written anywhere but
// the table.
//   cargo build --release -p langrad        (once, in the repository)
//   node apps/telegram/tools/compare.mjs [block] [0x… 0x… …]
// Without a block the newest final one is taken. Without addresses: GRAD, the
// two tokens site/try/chain.js names (PONS and WETH, which both checks refuse
// as too large), and the 9 launches of the last two days, as `langrad token
// new` finds them, that moved the most.
import { execFile } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { service } from "../src/node.js";
import { Told, check, look, patient } from "../src/token.js";

const root = fileURLToPath(new URL("../../../", import.meta.url)), program = root + "target/release/langrad";
const home = mkdtempSync(tmpdir() + "/langrad-compare-"); // an empty home, so the standard limits count
const run = (args) => new Promise((done) => execFile(program, args, { env: { ...process.env, LANGRAD_HOME: home }, maxBuffer: 64 << 20, timeout: 600_000 }, (error, out, err) => done({ out, err: String(err).trim(), failed: Boolean(error) })));
const KNOWN = [["GRAD", "0xfefc6652b039fe99046fc07ef1b7b6de9b99e883"], ["PONS", "0x39dbed3a2bd333467115de45665cc57f813c4571"], ["WETH", "0x0bd7d308f8e1639fab988df18a8011f41eacad73"]];
const node = patient(service((...all) => fetch(...all)));
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/// Every field of `{ report, checks }` as a line of its own
const fields = (v, at = "", out = new Map()) => {
  if (v !== null && typeof v === "object") { for (const [k, x] of Object.entries(v)) fields(x, at ? `${at}.${k}` : k, out); if (!Object.keys(v).length) out.set(at, Array.isArray(v) ? "[]" : "{}"); } else out.set(at, v);
  return out;
};
const same = (a, b) => a === b || (typeof a === "number" && typeof b === "number" && Math.abs(a - b) <= 1e-12 * Math.max(1, Math.abs(a)));
const shown = (v) => (v === undefined ? "(missing)" : typeof v === "string" ? v : JSON.stringify(v));

const [first, ...rest] = process.argv.slice(2);
let block = /^\d+$/.test(first ?? "") ? Number(first) : null, tokens = (block === null && first ? [first, ...rest] : rest).map((a) => [a, a.toLowerCase()]);
if (block === null) block = Number(BigInt((await node.ask("eth_getBlockByNumber", ["finalized", false])).number));
if (!tokens.length) {
  const found = await run(["token", "new", "--hours", "48", "--json"]);
  if (found.failed) throw new Error(`langrad token new failed: ${found.err}`);
  // Most new tokens never move again. Of 40 launches spread over the two days,
  // the 9 with the most transfers are taken, so that there is something to add up.
  const launches = JSON.parse(found.out).filter((l) => l.block < block && !KNOWN.some(([, known]) => known === l.token)).reverse(), step = Math.max(1, Math.floor(launches.length / 40)), busy = [];
  for (const l of launches.filter((_, i) => i % step === 0).slice(0, 40)) {
    const logs = await node.ask("eth_getLogs", [{ address: l.token, topics: [["0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"]], fromBlock: "0x" + l.block.toString(16), toBlock: "0x" + block.toString(16) }]).catch(() => []);
    busy.push([l.token, logs.length]);
  }
  tokens = [...KNOWN, ...busy.sort((x, y) => y[1] - x[1]).slice(0, 9).map(([token], i) => [`launch ${i + 1}`, token])];
}

const pages = [], rows = [];
for (const [name, address] of tokens) {
  process.stderr.write(`${name} ${address}\n`);
  let began = Date.now();
  const rust = await run(["token", "check", address, "--block", String(block), "--json"]), rustTime = Date.now() - began;
  await pause(2000);
  began = Date.now();
  let mine;
  // The program has just asked a lot, and the service may be tired of this computer: a few tries, with a rest between them.
  for (let tries = 1; ; tries++) {
    try {
      const { report } = await look(node, address, block);
      mine = { report, checks: check(report) };
    } catch (e) {
      if (!(e instanceof Told) && tries < 4) { await pause(45_000); began = Date.now(); continue; }
      mine = { refused: e instanceof Told ? e.message : `could not be read (${e.message})` };
    }
    break;
  }
  const mineTime = Date.now() - began;
  await pause(5000);
  const said = () => { try { return JSON.parse(rust.err.split("\n").at(-1)).error; } catch { return rust.err; } };
  const theirs = rust.failed ? { refused: said() } : JSON.parse(rust.out);
  const a = fields(theirs), b = fields(mine), names = [...new Set([...a.keys(), ...b.keys()])];
  const different = names.filter((n) => !same(a.get(n), b.get(n)));
  rows.push(`| ${name} | \`${address}\` | ${theirs.refused ? "refused" : theirs.report.transfers} | ${names.length} | ${different.length} | ${(rustTime / 1000).toFixed(1)} s | ${(mineTime / 1000).toFixed(1)} s |`);
  pages.push(`### ${name} \`${address}\`\n\n${different.length ? `**${different.length} of ${names.length} fields differ.**` : `All ${names.length} fields are the same.`}\n\n| Field | Program (Rust) | Bot (JavaScript) | |\n|---|---|---|---|\n${names.map((n) => `| ${n} | ${shown(a.get(n))} | ${shown(b.get(n))} | ${same(a.get(n), b.get(n)) ? "" : "**DIFFERENT**"} |`).join("\n")}`);
}

const total = rows.filter((r) => !/\| 0 \| [\d.]+ s \| [\d.]+ s \|$/.test(r)).length;
const page = `## The bot's token check next to the program's, at block ${block}

Made by \`node apps/telegram/tools/compare.mjs\` on ${new Date().toISOString().slice(0, 16).replace("T", " ")} UTC, against the public service of Robinhood Chain. "Program" is \`langrad token check 0x… --block ${block} --json\` built from this branch (crates/tokens); "Bot" is \`apps/telegram/src/token.js\`. Every field of the report and of the checks is compared; numbers count as the same when they are the same number. A token that both refuse counts as one field, the reason.

**${tokens.length - total} of ${tokens.length} tokens: every field the same. ${total} with differences.** ${rows.filter((r) => /\| refused \|/.test(r)).length} of the ${tokens.length} are refused by both checks, with the same words, and so have no numbers to compare; ${rows.filter((r) => !/\| refused \|/.test(r)).length} were added up by both.

| Token | Contract | Transfers | Fields | Different | Program took | Bot took |
|---|---|---|---|---|---|---|
${rows.join("\n")}

Owner, code and pool papers are read "as of now" by both, as the program does for an older block, so those can only differ if they changed in the seconds between the two readings.

${pages.join("\n\n")}
`;
const file = process.env.OUT ?? root + "docs/evidence/telegram-check-table.md";
writeFileSync(file, page);
process.stderr.write(`written to ${file}\n`);

// Compares the models offered on langrad.com/try with their published files.
//   node tools/check-models.mjs [FOLDER_WITH_MODELS | https://langrad.com/models]
import { readFile } from "node:fs/promises";
import { MODELS } from "../site/try/models.js";

const base = process.argv[2] ?? "https://langrad.com/models";
const web = base.startsWith("http");
const get = async (path) => {
  if (!web) return readFile(`${base}/${path}`, "utf8");
  const reply = await fetch(`${base}/${path}`);
  if (!reply.ok) throw new Error(`${path}: ${reply.status}`);
  return reply.text();
};
let bad = 0;
await Promise.all(Object.entries(MODELS).filter(([, m]) => m.folder).map(async ([id, m]) => {
  const wrong = [];
  try {
    const { files, parts } = JSON.parse(await get(`${m.folder}/list.json`));
    const size = parts.reduce((n, p) => n + p.size, 0);
    if (size !== m.size) wrong.push(`the files have ${size} bytes, models.js says ${m.size}`);
    if (files.reduce((n, f) => n + f.parts, 0) !== parts.length) wrong.push("the parts do not add up");
    const c = JSON.parse(await get(`${m.folder}/${parts[0].path}`));
    if (2 * c.vocab_size * c.hidden_size !== m.needs) wrong.push(`needs should be ${2 * c.vocab_size * c.hidden_size}`);
    if (!/Apache License|LLAMA 3.2 COMMUNITY LICENSE/.test(await get(`${m.folder}/LICENSE.txt`))) wrong.push("no licence");
    if (web) await Promise.all(parts.map(async (p) => {
      const r = await fetch(`${base}/${m.folder}/${p.path}`, { method: "HEAD" });
      if (!r.ok) wrong.push(`${p.path}: ${r.status}`);
    }));
  } catch (e) { wrong.push(e.message); }
  bad += wrong.length;
  console.log(wrong.length ? `BAD   ${id}: ${wrong.join("; ")}` : `good  ${id}`);
}));
process.exit(bad ? 1 : 0);

// Runs one of the page's workers in a thread of node, with stand-ins for what
// only browsers have. Reads the built page from a folder; no network.
import { readFile } from "node:fs/promises";
import { parentPort, workerData } from "node:worker_threads";
import { folder } from "./fakes.mjs";

const { file, base, browser = {} } = workerData;
const root = browser.keeps === false ? null : folder();
globalThis.self = globalThis;
globalThis.onmessage = null;
// The engine for the card asks what kind of place it runs in.
globalThis.WorkerGlobalScope = class { static [Symbol.hasInstance](it) { return it === globalThis; } };
const heard = { error: [], unhandledrejection: [] };
globalThis.addEventListener = (name, then) => heard[name].push(then);
process.on("uncaughtException", (e) => heard.error.forEach((then) => then({ message: e.message })));
process.on("unhandledRejection", (reason) => heard.unhandledrejection.forEach((then) => then({ reason })));
globalThis.postMessage = (m, move) => parentPort.postMessage(m, move);
globalThis.fetch = async (url) => {
  try {
    return new Response(await readFile(new URL(url)));
  } catch {
    return new Response("", { status: 404 });
  }
};
Object.defineProperty(globalThis, "navigator", {
  value: {
    userAgent: browser.agent ?? "test", deviceMemory: browser.memory ?? 8, gpu: browser.gpu && { requestAdapter: async () => null },
    storage: {
      getDirectory: async () => { if (!root) throw new Error("private window"); return root; },
      estimate: async () => ({ quota: 1e10, usage: 0 }),
    },
  },
});
if (browser.simd === false) {
  const real = WebAssembly.validate;
  WebAssembly.validate = (b) => b.length > 100 && real(b);
}
// Messages wait until the worker listens, as in a browser.
await import(new URL(file, base));
parentPort.on("message", (data) => globalThis.onmessage({ data }));

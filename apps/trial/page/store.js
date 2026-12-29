// Downloads the parts of a model once and keeps them in this browser. A part is
// called a file here, since it is kept as one. A file counts as kept
// only after its digest was checked; the mark for that is an empty file.
import { Failure } from "./border.js";

const CHUNK = 4 << 20;
const FOLDER = "langrad-models";

// `root` is the browser's private folder for this site, or null where it gives
// none. `digest` has add(bytes) and end(), which returns the SHA-256 as text.
export function store({ root, fetch, digest, base }) {
  const inMemory = new Map(); // where nothing can be kept: digest to bytes
  let stop = null; // ends the running download
  const address = (model, file) => new URL(`models/${model.name}/${file.path}`, base).href;
  const missing = (e) => {
    if (e?.name === "NotFoundError") return null;
    throw e;
  };
  const folder = (model, create = false) =>
    root.getDirectoryHandle(FOLDER, { create })
      .then((all) => all.getDirectoryHandle(model.name, { create }))
      .catch(missing);
  const sizeOf = async (dir, name) => {
    const handle = await dir?.getFileHandle(name).catch(missing);
    return handle ? (await handle.getFile()).size : -1;
  };
  const isKept = async (dir, file) =>
    (await sizeOf(dir, file.sha256 + ".ok")) >= 0 && (await sizeOf(dir, file.sha256)) === file.size;

  // Bytes that are already here, and whether the model is complete.
  async function look(model) {
    let got = 0;
    let whole = true;
    const dir = root && await folder(model);
    for (const file of model.parts) {
      if (inMemory.has(file.sha256) || (dir && await isKept(dir, file))) got += file.size;
      else {
        whole = false;
        if (dir) got += Math.min(file.size, Math.max(0, await sizeOf(dir, file.sha256)));
      }
    }
    return { got, whole };
  }

  // Ask for the rest of a file, from byte `from`.
  async function ask(model, file, from, signal) {
    const headers = from ? { Range: `bytes=${from}-` } : {};
    let reply;
    try {
      reply = await fetch(address(model, file), { headers, signal, cache: "no-store" });
    } catch (e) {
      throw signal.aborted ? new Failure("paused") : new Failure("network", String(e?.message ?? e));
    }
    if (from && reply.status === 206) {
      const range = reply.headers.get("Content-Range") ?? "";
      if (range === `bytes ${from}-${file.size - 1}/${file.size}`) return { reply, from };
      throw new Failure("server", `${file.path}: ${range}`);
    }
    // A server that cannot continue sends the whole file again.
    if (reply.status === 200) return { reply, from: 0 };
    throw new Failure("server", `${file.path}: ${reply.status}`);
  }

  // Take the bytes of a reply until its end. Never more than the file has.
  async function take(reply, file, from, signal, put) {
    const reader = reply.body.getReader();
    let at = from;
    try {
      for (;;) {
        let part;
        try {
          part = await reader.read();
        } catch (e) {
          throw signal.aborted ? new Failure("paused") : new Failure("network", String(e?.message ?? e));
        }
        if (part.done) break;
        if (at + part.value.length > file.size) throw new Failure("damaged", file.path);
        await put(part.value, at);
        at += part.value.length;
        if (signal.aborted) throw new Failure("paused");
      }
    } finally {
      reader.cancel().catch(() => {});
    }
    if (at < file.size) throw new Failure("cut", file.path);
  }

  async function intoMemory(model, file, signal, seen) {
    const { reply } = await ask(model, file, 0, signal);
    let bytes;
    try {
      bytes = new Uint8Array(file.size);
    } catch {
      throw new Failure("memory");
    }
    await take(reply, file, 0, signal, (part, at) => {
      bytes.set(part, at);
      digest.add(part);
      seen(at + part.length);
    });
    if (digest.end() !== file.sha256) throw new Failure("damaged", file.path);
    inMemory.set(file.sha256, bytes);
  }

  async function intoFolder(dir, model, file, signal, seen) {
    const handle = await dir.getFileHandle(file.sha256, { create: true });
    let out;
    try {
      out = await handle.createSyncAccessHandle();
    } catch (e) {
      // Another tab is writing this file.
      if (e?.name === "NoModificationAllowedError") throw new Failure("elsewhere");
      throw e;
    }
    let good = false;
    let bad = false;
    try {
      let have = await out.getSize();
      if (have > file.size) {
        await out.truncate(0);
        have = 0;
      }
      let answer = null;
      if (have < file.size) {
        answer = await ask(model, file, have, signal);
        have = answer.from;
        await out.truncate(have);
      }
      // What an earlier visit wrote counts towards the digest too.
      const buffer = new Uint8Array(Math.min(CHUNK, have));
      for (let at = 0; at < have;) {
        const n = await out.read(buffer.subarray(0, Math.min(CHUNK, have - at)), { at });
        if (!n) throw new Failure("damaged", file.path);
        digest.add(buffer.subarray(0, n));
        at += n;
        seen(at);
      }
      if (answer) {
        await take(answer.reply, file, have, signal, async (part, at) => {
          let wrote = 0;
          try {
            wrote = await out.write(part, { at });
          } catch (e) {
            if (e?.name !== "QuotaExceededError") throw e;
          }
          if (wrote !== part.length) throw new Failure("full");
          digest.add(part);
          seen(at + part.length);
        });
      }
      good = digest.end() === file.sha256;
      if (!good) throw new Failure("damaged", file.path);
    } catch (e) {
      bad = e?.kind === "damaged";
      throw e;
    } finally {
      // Whole or not, so that it can go on from here.
      if (bad) await out.truncate(0);
      await out.flush();
      await out.close();
    }
    await dir.getFileHandle(file.sha256 + ".ok", { create: true });
  }

  async function get(model, tell) {
    if (stop) throw new Failure("busy");
    stop = new AbortController();
    const { signal } = stop;
    try {
      const dir = root && await folder(model, true);
      const size = model.parts.reduce((n, f) => n + f.size, 0);
      let before = 0;
      let last = -1;
      for (const file of model.parts) {
        const seen = (n) => {
          const percent = Math.floor(100 * (before + n) / size);
          if (percent !== last) tell(before + n);
          last = percent;
        };
        if (!inMemory.has(file.sha256) && !(dir && await isKept(dir, file))) {
          digest.end(); // forget what a broken download left
          if (dir) await intoFolder(dir, model, file, signal, seen);
          else await intoMemory(model, file, signal, seen);
        }
        before += file.size;
        seen(0);
      }
    } finally {
      stop = null;
    }
  }

  async function remove(model) {
    if (stop) throw new Failure("busy");
    for (const file of model.parts) inMemory.delete(file.sha256);
    const all = root && await root.getDirectoryHandle(FOLDER).catch(missing);
    await all?.removeEntry(model.name, { recursive: true }).catch(missing);
  }

  // Erase what no listed model uses any more, such as an older version.
  async function tidy(models) {
    const all = root && await root.getDirectoryHandle(FOLDER).catch(missing);
    if (!all) return;
    const used = new Map(models.map((m) => [m.name, new Set(m.parts.flatMap((f) => [f.sha256, f.sha256 + ".ok"]))]));
    const names = async (dir) => {
      const found = [];
      for await (const name of dir.keys()) found.push(name);
      return found;
    };
    for (const name of await names(all)) {
      if (!used.has(name)) await all.removeEntry(name, { recursive: true });
      else {
        const dir = await all.getDirectoryHandle(name);
        for (const file of await names(dir)) if (!used.get(name).has(file)) await dir.removeEntry(file);
      }
    }
  }

  return {
    look,
    tidy,
    get,
    remove,
    pause: () => stop?.abort(),
    // The files of a complete model, for the worker that runs it.
    async files(model) {
      const dir = root && await folder(model);
      const all = [];
      for (const file of model.parts) {
        if (inMemory.has(file.sha256)) all.push(new Blob([inMemory.get(file.sha256)]));
        else if (dir && await isKept(dir, file)) all.push(await (await dir.getFileHandle(file.sha256)).getFile());
        else throw new Failure("missing", file.path);
      }
      // Joining them copies nothing: they are read when they are needed.
      return model.files.map((f) => new Blob(all.splice(0, f.parts)));
    },
  };
}

// Stand-ins for what a browser gives, for the tests of the page.
import { createHash } from "node:crypto";

export const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");

const fail = (name) => Object.assign(new Error(name), { name });

// A private folder of files in memory. `room` is the most bytes it takes.
export function folder({ room = Infinity } = {}) {
  let used = 0;
  const make = () => {
    const files = new Map();
    const folders = new Map();
    const file = (f) => ({
      f,
      async getFile() { return new Blob([f.bytes]); },
      async createSyncAccessHandle() {
        if (f.open) throw fail("NoModificationAllowedError");
        f.open = true;
        return {
          getSize: () => f.bytes.length,
          truncate(n) { used += n - f.bytes.length; const b = new Uint8Array(n); b.set(f.bytes.subarray(0, n)); f.bytes = b; },
          read(to, { at }) { const part = f.bytes.subarray(at, at + to.length); to.set(part); return part.length; },
          write(from, { at }) {
            const grown = Math.max(f.bytes.length, at + from.length);
            if (used + grown - f.bytes.length > room) throw fail("QuotaExceededError");
            this.truncate(grown);
            f.bytes.set(from, at);
            return from.length;
          },
          flush() {},
          close() { f.open = false; },
        };
      },
    });
    return {
      files, folders,
      async* keys() { yield* [...files.keys(), ...folders.keys()]; },
      async getFileHandle(name, { create } = {}) {
        if (!files.has(name)) {
          if (!create) throw fail("NotFoundError");
          files.set(name, { bytes: new Uint8Array(0), open: false });
        }
        return file(files.get(name));
      },
      async getDirectoryHandle(name, { create } = {}) {
        if (!folders.has(name)) {
          if (!create) throw fail("NotFoundError");
          folders.set(name, make());
        }
        return folders.get(name);
      },
      async removeEntry(name) {
        if (!files.delete(name) && !folders.delete(name)) throw fail("NotFoundError");
      },
    };
  };
  return make();
}

// A server for `files`, by the end of their address. `act(url, from)` can
// return { status, headers, bytes, cut } to misbehave.
export function server(files, { act = () => null, piece = 7, ranges = true } = {}) {
  const asked = [];
  const fetch = async (url, { headers = {}, signal } = {}) => {
    const from = Number(/bytes=(\d+)-/.exec(headers.Range ?? "")?.[1] ?? 0);
    asked.push([url, from]);
    const whole = files[Object.keys(files).find((name) => url.endsWith(name))];
    const odd = await act(url, from) ?? {};
    if (!whole && !odd.bytes) return new Response("", { status: 404 });
    const partly = ranges && from > 0;
    const bytes = odd.bytes ?? (partly ? whole.subarray(from) : whole);
    let at = 0;
    const body = new ReadableStream({
      async pull(to) {
        await new Promise((go) => setTimeout(go));
        if (signal?.aborted) return to.error(fail("AbortError"));
        if (odd.cut !== undefined && at >= odd.cut) return odd.broken ? to.error(new TypeError("network")) : to.close();
        if (at >= bytes.length) return to.close();
        to.enqueue(bytes.slice(at, at + piece));
        at += piece;
      },
    });
    return new Response(body, {
      status: odd.status ?? (partly ? 206 : 200),
      headers: odd.headers ?? (partly ? { "Content-Range": `bytes ${from}-${whole.length - 1}/${whole.length}` } : {}),
    });
  };
  return { fetch, asked };
}

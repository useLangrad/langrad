// What the page's workers share when they talk to the engine. Only numbers
// cross its border, so bytes are written into its memory and read from there.
export function border(engine) {
  const at = (from, size) => new Uint8Array(engine.memory.buffer, from, size);
  const text = () => new TextDecoder().decode(at(engine.text_at(), engine.text_size()));
  // Memory for `size` bytes. The engine can move its memory at any call, so
  // `write` looks it up each time.
  const room = (size) => {
    const from = engine.room(size);
    if (!from) throw new Failure("memory");
    return { write: (bytes, to) => at(from + to, bytes.length).set(bytes) };
  };
  const give = (bytes) => room(bytes.length).write(bytes, 0);
  const giveJson = (value) => give(new TextEncoder().encode(JSON.stringify(value)));
  // -1 means that it failed and why is in the text.
  const check = (code, kind = "engine") => {
    if (code < 0) throw new Failure(kind, text());
    return code === 1;
  };
  return { text, room, give, giveJson, check };
}

// A failure with a kind, which the page puts into words.
export class Failure extends Error {
  constructor(kind, detail = "") {
    super(detail || kind);
    this.kind = kind;
    this.detail = detail;
  }
}

export function told(error) {
  if (error instanceof Failure) return { is: "wrong", kind: error.kind, detail: error.detail };
  // The engine stops like this when memory runs out in the middle of its work.
  const broken = error instanceof WebAssembly.RuntimeError || error instanceof RangeError;
  return { is: "wrong", kind: broken ? "memory" : "broken", detail: String(error?.message ?? error) };
}

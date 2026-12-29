// The only part of this page that uses the network. It gets the page's own
// files and models, and is never told what is written in the page.
import { border, Failure, told } from "./border.js";
import { store } from "./store.js";

const HERE = new URL("./", import.meta.url).href;
// A module that only a browser with SIMD accepts.
const SIMD = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11]);
const say = (m, move) => postMessage(m, move);
let ready; // { models, files, module, card, context } once `look` is done

// A few numbers through the card, because some cards are offered and do not work.
async function works(adapter) {
  const device = await adapter.requestDevice();
  try {
    const code = "@group(0) @binding(0) var<storage, read_write> a: array<f32>;"
      + "@compute @workgroup_size(4) fn main(@builtin(global_invocation_id) i: vec3<u32>) { a[i.x] = a[i.x] * 2.0 + 1.0; }";
    const pipeline = await device.createComputePipelineAsync({
      layout: "auto", compute: { module: device.createShaderModule({ code }), entryPoint: "main" },
    });
    // GPUBufferUsage is missing in some workers: storage, copy both ways, read.
    const data = device.createBuffer({ size: 16, usage: 0x80 | 0x4 | 0x8 });
    const back = device.createBuffer({ size: 16, usage: 0x1 | 0x8 });
    device.queue.writeBuffer(data, 0, new Float32Array([0, 1, 2, 3]));
    const bind = device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer: data } }] });
    const work = device.createCommandEncoder();
    const pass = work.beginComputePass();
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, bind);
    pass.dispatchWorkgroups(1);
    pass.end();
    work.copyBufferToBuffer(data, 0, back, 0, 16);
    device.queue.submit([work.finish()]);
    await back.mapAsync(1);
    return [1, 3, 5, 7].every((v, i) => new Float32Array(back.getMappedRange())[i] === v);
  } finally {
    device.destroy();
  }
}

const within = (ms, work) => Promise.race([work, new Promise((_, no) => setTimeout(() => no(new Error("too slow")), ms))]);

export async function lookAtCard(gpu, built) {
  if (!gpu) return { no_card: "no_webgpu" };
  try {
    const adapter = await within(10_000, gpu.requestAdapter({ powerPreference: "high-performance" }));
    if (!adapter) return { no_card: "no_adapter" };
    const { limits, info } = adapter;
    const card = {
      binding: Number(limits.maxStorageBufferBindingSize),
      buffer: Number(limits.maxBufferSize),
      imitated: Boolean(info?.isFallbackAdapter ?? adapter.isFallbackAdapter),
    };
    const name = [info?.vendor, info?.architecture || info?.device].filter(Boolean).join(" ");
    if (!await within(20_000, works(adapter))) return { no_card: "card_fails", name };
    return built ? { card, name } : { no_card: "card_not_built", name };
  } catch {
    return { no_card: "card_fails" };
  }
}

// The browser's private folder, if files in it can really be written.
async function folder() {
  try {
    const root = await navigator.storage.getDirectory();
    const probe = await root.getFileHandle("langrad-probe", { create: true });
    (await probe.createSyncAccessHandle()).close();
    await root.removeEntry("langrad-probe");
    return root;
  } catch {
    return null;
  }
}

async function own(name) {
  const reply = await fetch(new URL(name, HERE)).catch((e) => {
    throw new Failure("network", String(e?.message ?? e));
  });
  if (!reply.ok) throw new Failure("server", `${name}: ${reply.status}`);
  return reply;
}

async function look({ touch }) {
  if (!WebAssembly.validate(SIMD)) return say({ is: "seen", none: "no_simd" });
  const module = await WebAssembly.compile(await (await own("langrad.wasm")).arrayBuffer());
  const engine = (await WebAssembly.instantiate(module)).exports;
  const { give, giveJson, check, text } = border(engine);
  const list = new Uint8Array(await (await own("models.json")).arrayBuffer());
  const build = await (await own("build.json")).json();
  const [{ card, no_card, name }, root, room] = await Promise.all([
    lookAtCard(navigator.gpu, build.card === true),
    folder(),
    navigator.storage?.estimate?.().catch(() => null),
  ]);
  const phone = navigator.userAgentData?.mobile
    ?? (/Android|iPhone|iPad|Mobile/.test(navigator.userAgent) || (touch === true && /Macintosh/.test(navigator.userAgent)));
  give(list);
  giveJson({
    memory: navigator.deviceMemory, phone, card, no_card, keeps: Boolean(root),
    free: room?.quota === undefined ? undefined : Math.max(0, room.quota - (room.usage ?? 0)),
  });
  check(engine.choose());
  const { models, choice, context } = JSON.parse(text());
  const files = store({
    root, base: HERE, fetch: (...a) => fetch(...a),
    digest: { add: (bytes) => { give(bytes); check(engine.digest_add()); }, end: () => (check(engine.digest_end()), text()) },
  });
  // Not worth failing for: another tab may be using a file.
  await files.tidy(models).catch(() => {});
  ready = { models: new Map(models.map((m) => [m.name, m])), files, module, context };
  say({ is: "seen", models: await Promise.all(models.map(shown)), choice, card: name ?? "" });
}

const shown = async (m) => ({
  name: m.name, license: m.license, source: m.source, revision: m.revision, license_file: m.license_file,
  size: m.files.reduce((n, f) => n + f.size, 0), ...await ready?.files.look(m) ?? { got: 0, whole: false },
});

function named(name) {
  const model = typeof name === "string" && ready?.models.get(name);
  if (!model) throw new Failure("order");
  return model;
}

const ORDERS = {
  look,
  async get({ model: name }) {
    const model = named(name);
    await ready.files.get(model, (got) => say({ is: "got", model: name, got }));
    say({ is: "whole", model: name });
  },
  async pause() {
    ready?.files.pause();
  },
  async remove({ model: name }) {
    const model = named(name);
    await ready.files.remove(model);
    say({ is: "removed", model: name });
  },
  // All that the worker with the engine needs, since it has no network.
  async files({ model: name, device }) {
    const model = named(name);
    const files = await ready.files.files(model);
    if (device === "card") {
      ready.card ??= await WebAssembly.compile(await (await own("card/langrad_bg.wasm")).arrayBuffer());
    }
    say({ is: "files", model: name, files, module: device === "card" ? ready.card : ready.module, context: ready.context });
  },
};

onmessage = async ({ data }) => {
  try {
    const order = typeof data?.do === "string" && Object.hasOwn(ORDERS, data.do) && ORDERS[data.do];
    if (!order) throw new Failure("order");
    await order(data);
  } catch (e) {
    // A download that stopped can go on from what is here.
    const model = data?.do === "get" ? ready?.models.get(data.model) : null;
    say({ ...told(e), ...model && { model: model.name, ...await ready.files.look(model).catch(() => null) } });
  }
};

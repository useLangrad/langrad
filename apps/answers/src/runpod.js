// Rents one machine at Runpod for one order and ends it. The machine ends by
// itself when its program ends, after its minutes, and at the latest at the
// time Runpod was told.
const API = "https://api.runpod.io/v2";
const IMAGE = "runpod/pytorch:1.0.2-cu1281-torch280-ubuntu2404";
const LANGRAD = "https://github.com/useLangrad/langrad-app/releases/download/v0.11.1/Langrad-linux.deb";
export const MINUTES = 90;
/// Dollars an hour. A dearer machine is not rented; the order waits.
export const DEAREST = 0.6;

const start = `set -e; apt-get update -qq;
apt-get install -y -qq libvulkan1 libegl1 libgl1 libx11-6 libxext6 zstd curl >/dev/null;
curl -fsSL --retry 3 -o /tmp/langrad.deb '${LANGRAD}'; dpkg-deb -x /tmp/langrad.deb /opt/langrad;
curl -fsSL --retry 3 https://ollama.com/install.sh | sh >/dev/null 2>&1; command -v ollama;
curl -fsSL --retry 3 -A langrad-builder -H "x-langrad-job: $LANGRAD_JOB" -o /tmp/job.py "$LANGRAD_SERVER/api/builder/program";
exec python3 -I /tmp/job.py`;

/// Cards that can train, are free now and not too dear, the cheapest first.
export const offers = (v) => (v?.gpus ?? [])
  .filter((g) => g.manufacturer === "NVIDIA" && g.secure === true && ["LOW", "MEDIUM", "HIGH"].includes(g.availability)
    && /RTX|L4|A40/.test(g.name) && !g.name.includes("MIG") && g.memory >= 16 && g.price?.secure > 0 && g.price.secure <= DEAREST)
  .map((g) => ({ id: g.id, name: g.name, price: g.price.secure }))
  .sort((a, b) => a.price - b.price);

export const runpod = (key, get = (...all) => fetch(...all)) => {
  const ask = async (method, path, body) => {
    const r = await get(API + path, {
      method, redirect: "manual", signal: AbortSignal.timeout(30_000),
      headers: { authorization: `Bearer ${key}`, "content-type": "application/json" }, body: body && JSON.stringify(body),
    });
    const said = await r.json().catch(() => ({}));
    if (!r.ok && r.status !== 404) throw Object.assign(new Error(`Runpod answers ${r.status}: ${String(said.detail ?? said.title ?? said.error ?? "").slice(0, 200)}`), { status: r.status });
    return r.status === 404 ? null : said;
  };
  return {
    offers: async () => offers(await ask("GET", "/catalog/gpus?include=AVAILABILITY&product=POD&cloud=SECURE")),
    rent: async (name, offer, server, job, now, minutes = MINUTES) => {
      const pod = await ask("POST", "/pods", {
        name, image: IMAGE, cloud: "SECURE", gpu: { id: offer.id, count: 1 }, disk: 40, ports: [],
        env: { LANGRAD_SERVER: server, LANGRAD_JOB: job, NVIDIA_DRIVER_CAPABILITIES: "all" },
        entrypoint: ["/usr/bin/env"], cmd: ["timeout", `${minutes}m`, "bash", "-c", start],
        restarts: { policy: "NEVER", terminateOnExit: true },
        stopAt: new Date(now + (minutes + 5) * 60_000).toISOString().replace(/\.\d+Z/, "Z"),
      });
      if (!/^[a-z0-9]{1,63}$/i.test(pod?.id ?? "")) throw new Error("Runpod named no machine");
      return pod.id;
    },
    /// Whether the machine is still there
    there: async (id) => { const p = await ask("GET", `/pods/${id}`); return !!p && !["EXITED", "TERMINATED", "STOPPED"].includes(p.status); },
    /// Ends the machine, found by its name when its number was never heard.
    end: async ({ id, name }) => {
      const ids = id ? [id] : ((await ask("GET", "/pods?limit=100"))?.pods ?? []).filter((p) => p.name === name).map((p) => p.id);
      for (const one of ids) await ask("DELETE", `/pods/${one}`);
    },
  };
};

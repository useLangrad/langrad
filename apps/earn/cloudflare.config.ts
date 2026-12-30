// The server of langrad.com/earn: it takes the examples of the paid tasks,
// gives each sender a private ticket, and serves the review page for our own
// people. It is a server of its own, so that a fault here cannot reach the
// website or the answers. Its settings are in src/settings.js.
// Send it from this folder with: npm ci && cf deploy
import { defineConfig, exports, triggers } from "cf/config";
import * as entrypoint from "./src/index.js" with { type: "cf-worker" };

export default defineConfig({
  worker: {
    name: "langrad-earn",
    compatibilityDate: "2026-12-01",
    entrypoint,
    // No second address: the review page must only be reachable through
    // langrad.com, where Cloudflare Access stands in front of it.
    workersDev: false,
    previewUrls: false,
    observability: { enabled: true },
    triggers: [
      triggers.fetch({ pattern: "langrad.com/api/earn", zone: "langrad.com" }),
      triggers.fetch({ pattern: "langrad.com/api/earn/*", zone: "langrad.com" }),
      triggers.fetch({ pattern: "langrad.com/earn-review", zone: "langrad.com" }),
      triggers.fetch({ pattern: "langrad.com/earn-review/*", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/api/earn", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/api/earn/*", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/earn-review", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/earn-review/*", zone: "langrad.com" }),
      triggers.scheduled({ schedule: "17 3 * * *" }),
    ],
    exports: { Earn: exports.durableObject({ storage: "sqlite" }) },
  },
});

// Answers for langrad.com/try, from an open model on a server of Cloudflare,
// with live prices for questions about the crypto market.
// Send it from this folder with: npm ci && cf deploy
import { bindings, defineConfig, exports, triggers } from "cf/config";
import * as entrypoint from "./src/index.js" with { type: "cf-worker" };

export default defineConfig({
  worker: {
    name: "langrad-answers",
    compatibilityDate: "2026-12-01",
    entrypoint,
    // Only for the machines that build ordered models (apps/builder): programs do
    // not get past the bot check of langrad.com. Everything else is refused there.
    workersDev: true,
    previewUrls: false,
    observability: { enabled: true },
    triggers: [
      triggers.fetch({ pattern: "langrad.com/api/*", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/api/*", zone: "langrad.com" }),
      triggers.scheduled({ schedule: "* * * * *" }),
    ],
    env: { AI: bindings.ai() },
    exports: { Budget: exports.durableObject({ storage: "sqlite" }), Orders: exports.durableObject({ storage: "sqlite" }), Files: exports.durableObject({ storage: "sqlite" }), Away: exports.durableObject({ storage: "sqlite" }) },
  },
});

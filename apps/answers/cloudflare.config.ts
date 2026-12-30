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
    workersDev: false,
    previewUrls: false,
    triggers: [
      triggers.fetch({ pattern: "langrad.com/api/*", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/api/*", zone: "langrad.com" }),
    ],
    env: { AI: bindings.ai() },
    exports: { Budget: exports.durableObject({ storage: "sqlite" }), Orders: exports.durableObject({ storage: "sqlite" }) },
  },
});

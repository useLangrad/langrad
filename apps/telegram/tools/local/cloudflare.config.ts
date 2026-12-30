// Only for a run on this computer: the same Worker, but Telegram and the chain
// are pretended ones at localhost (tools/local/run.mjs). Never sent anywhere.
import { defineConfig, exports, triggers } from "cf/config";
import * as entrypoint from "./index.js" with { type: "cf-worker" };

export default defineConfig({
  worker: {
    name: "langrad-telegram-local",
    compatibilityDate: "2026-12-01",
    entrypoint,
    triggers: [triggers.scheduled({ schedule: "* * * * *" })],
    exports: { Chat: exports.durableObject({ storage: "sqlite" }), Shared: exports.durableObject({ storage: "sqlite" }) },
  },
});

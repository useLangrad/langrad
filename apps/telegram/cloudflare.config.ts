// The Telegram bot of Langrad: checks a token on Robinhood Chain and looks up
// the answers that the admins of a group saved. It is a Worker of its own, so
// that a failure here touches neither the website nor the answers.
//
// It needs two secrets, which only the owner puts in. They are never written
// into this folder:
//   TELEGRAM_TOKEN           the token that @BotFather gives for the bot
//   TELEGRAM_WEBHOOK_SECRET  a long random text; Telegram sends it with every update
// The name of the bot is no secret: it stands in src/settings.js.
//
// Telegram cannot pass the bot check of langrad.com, so it writes to the
// address at workers.dev, at the path /hook.
// Send it from this folder with: npm ci && cf deploy
import { bindings, defineConfig, exports, triggers } from "cf/config";
import * as entrypoint from "./src/index.js" with { type: "cf-worker" };

export default defineConfig({
  worker: {
    name: "langrad-telegram",
    compatibilityDate: "2026-12-01",
    entrypoint,
    workersDev: true,
    previewUrls: false,
    observability: { enabled: true },
    // Once a minute the watched addresses are looked at.
    triggers: [triggers.scheduled({ schedule: "* * * * *" })],
    env: { TELEGRAM_TOKEN: bindings.secret(), TELEGRAM_WEBHOOK_SECRET: bindings.secret() },
    exports: { Chat: exports.durableObject({ storage: "sqlite" }), Shared: exports.durableObject({ storage: "sqlite" }) },
  },
});

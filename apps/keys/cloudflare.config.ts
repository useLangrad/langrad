// The API of the New Year offer: one key for each wallet that holds GRAD, for
// text, image and video models through the AI Gateway of Vercel.
// Programs call api.langrad.com; the pages of langrad.com reach it at /api/open/.
// Send it from this folder with: npm ci && cf deploy
// Its secret GATEWAY is the key of the gateway: cf secret put GATEWAY
//
// THE MONEY: every figure below is a limit in dollars on what the offer can
// spend on the gateway. With KEY_DOLLARS at 0 no key can make a call.
import { bindings, defineConfig, exports, triggers } from "cf/config";
import * as entrypoint from "./src/index.js" with { type: "cf-worker" };

export default defineConfig({
  worker: {
    name: "langrad-keys",
    compatibilityDate: "2026-12-01",
    entrypoint,
    workersDev: false,
    previewUrls: false,
    observability: { enabled: true },
    domains: ["api.langrad.com"],
    triggers: [
      triggers.fetch({ pattern: "langrad.com/api/open/*", zone: "langrad.com" }),
      triggers.fetch({ pattern: "www.langrad.com/api/open/*", zone: "langrad.com" }),
    ],
    env: {
      GATEWAY: bindings.secret(),
      OFFER_START: bindings.text("2027-01-01T05:45:00Z"),      // when the 48 hours begin, as 2027-01-01T18:00:00Z. Empty: no new keys.
      OFFER_HOURS: bindings.text("48"),
      HOLD_GRAD: bindings.text("50000"),       // GRAD a wallet must hold to get a key; 0 means any wallet
      KEY_DAYS: bindings.text("30"),
      KEY_DOLLARS: bindings.text("5"),     // what one key may spend in its month
      DAY_DOLLARS: bindings.text("100"),     // what all keys together may spend in one day
      ALL_DOLLARS: bindings.text("500"),     // what the whole offer may spend
      CALL_DOLLARS: bindings.text("2"),    // the most one call may cost
      MINUTE_CALLS: bindings.text("20"),   // calls of one key in a minute
      MOST_KEYS: bindings.text("200"),       // how many wallets may get a key
    },
    exports: { Keys: exports.durableObject({ storage: "sqlite" }) },
  },
});

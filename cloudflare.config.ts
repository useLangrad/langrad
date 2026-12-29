// The website in `site`, live on langrad.com. Send it with: cf deploy site
// The answers of its page `try` come from apps/answers, which is sent on its own.
export default {
  worker: {
    name: "langrad-site",
    compatibilityDate: "2026-12-01",
    domains: ["langrad.com", "www.langrad.com"],
    workersDev: false,
    previewUrls: false,
  },
};

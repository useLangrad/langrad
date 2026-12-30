// The website in `site`, live on langrad.com. It is sent from the branch main and
// from no other, or a deploy takes away what somebody else put live:
//   git fetch && git switch --detach origin/main && cf deploy site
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

// The files of the model that langrad.com/try runs on the visitor's device.
// Make them with tools/web-model.py in FOLDER/models/, then, from this folder:
// cf deploy FOLDER
export default {
  worker: {
    name: "langrad-models",
    compatibilityDate: "2026-12-01",
    // A second way to the same files. Some networks reach langrad.com only over a
    // far and unsteady route; the page changes to a way that moves.
    workersDev: true,
    previewUrls: false,
    triggers: [
      { type: "fetch", pattern: "langrad.com/models/*", zone: "langrad.com" },
      { type: "fetch", pattern: "www.langrad.com/models/*", zone: "langrad.com" },
    ],
  },
};

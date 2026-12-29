import test from "node:test";
import assert from "node:assert/strict";
import { spoken } from "../../../site/try/spoken.js";

const ALL = [
  ["*winking* Hey, beautiful! *Lean in close, whisper* You look good. *Offer your hand.* Are you up for it? 😘", "Hey, beautiful! You look good. Are you up for it? 😘"],
  ["*smiling: You’re so adorable! Shall we dance? *My hand brushes yours* I’d love to!", "smiling: You’re so adorable! Shall we dance? I’d love to!"],
  ["This is **very** good.\n* one\n* two", "This is very good.\n- one\n- two"],
  ["*smiles and nods*", "smiles and nods"],
  ["Come here *", "Come here"],
  ["No stars here.", "No stars here."],
];
test("actions between stars are left out", () => {
  for (const [from, to] of ALL) assert.equal(spoken(from, true), to);
});
test("no star is ever shown while the answer is written", () => {
  for (const [from] of ALL) for (let i = 0; i <= from.length; i++) assert.ok(!spoken(from.slice(0, i), false).includes("*"));
  assert.equal(spoken("Hey! *Lean in clo", false), "Hey!");
});

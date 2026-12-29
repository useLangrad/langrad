import test from "node:test";
import assert from "node:assert/strict";
import { unlooped } from "../../../site/try/loop.js";

test("a loop at the end of an answer is cut off", () => {
  assert.equal(unlooped("Ready to seize this night? " + "😊😊🔄".repeat(9)), "Ready to seize this night? 😊😊");
  assert.equal(unlooped("Hello there. " + "Posted by a user ".repeat(6)), "Hello there. Posted by a user");
  assert.equal(unlooped("A joke. " + "–".repeat(140)), "A joke. ––");
});
test("an ordinary answer is left alone", () => {
  for (const t of ["Hi 😊💕🔥 how are you?", "Love it! 😂😂😂😂😂", "ha ha ha ha ha ha", "| a | b |\n|---|---|\n" + "-".repeat(60), "no no no no no no no, never", ""]) assert.equal(unlooped(t), null, t);
});

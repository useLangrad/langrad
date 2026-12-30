// The check of the website for recovery phrases: it must find a phrase however
// it is written, and it must leave ordinary writing alone.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { addressIn, phraseIn } from "../../../site/try/address.js";
import words from "../../../site/try/words.js";
import { addressIn as ofChain } from "../../../site/try/chain.js";

const LIST = words.split(" ");
// Phrases every wallet's documentation uses as examples. They guard no money.
const TWELVE = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
const OTHER = "legal winner thank year wave sausage worth useful legal winner thank yellow";
const LONG = "letter advice cage absurd amount doctor acoustic avoid letter advice cage absurd amount doctor acoustic avoid letter always";

test("the list is the one of BIP-39", () => {
  assert.equal(LIST.length, 2048);
  assert.equal(createHash("sha256").update(LIST.join("\n") + "\n").digest("hex"), "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda");
});

test("a recovery phrase is found however it is written", async () => {
  const numbered = TWELVE.split(" ").map((w, i) => `${i + 1}. ${w}`).join("\n");
  for (const text of [
    TWELVE, OTHER, LONG, TWELVE.toUpperCase(), OTHER.replaceAll(" ", ", "), OTHER.replaceAll(" ", "\n"), numbered,
    `  ${OTHER}  `, `my wallet says ${OTHER} what do I do with it?`, `Is this safe: "${TWELVE}"`, OTHER.replaceAll(" ", " - "),
    `${LONG} ${LONG.split(" ").slice(0, 6).join(" ")}`,
  ]) assert.equal(await phraseIn(text), true, text);
});

test("ordinary writing is not taken for a phrase", async () => {
  for (const text of [
    "", "hello", "Explain what an AI model is", "Write a polite reply to a late client", "What is the ETH price now?",
    "Who holds this token? 0xFEFC6652B039FE99046Fc07EF1B7B6DE9B99E883",
    "Write a short poem about the sea, with twelve lines, each line about another colour of the water at night",
    "Please help me write an email to my landlord about the broken heating, the cold water and the noise from the street",
    "what can you tell about this token name symbol supply holders price market value pool creator wallets",
    "list twelve animals: cat dog horse zebra tiger wolf rabbit eagle whale snake monkey turtle lion sheep",
    "apple banana cherry grape lemon mango melon olive orange peach pear plum",
    "abandon ability able about above absent absorb abstract absurd abuse access", // eleven of the list
    TWELVE.replace(/about$/, "abandon"), // twelve of the list, and no wallet would accept them
    TWELVE.split(" ").slice(0, 11).join(" ") + " the about",
    "Can you explain how a recovery phrase of twelve words works, and why nobody should ever type it into a website?",
    "Reverse a string in Rust and explain every line of the code so that a beginner can follow what happens there",
    "मुझे एक कविता लिखो", "Écris un poème sur la mer et le vent du soir qui passe doucement sur les vagues bleues",
    "the quick brown fox jumps over the lazy dog ".repeat(40),
  ]) assert.equal(await phraseIn(text), false, text);
});

test("a key is still a key, and an address an address", () => {
  assert.equal(addressIn("ab".repeat(32)).secret, true);
  assert.equal(addressIn("what is 0xFEFC6652B039FE99046Fc07EF1B7B6DE9B99E883?").address, "0xfefc6652b039fe99046fc07ef1b7b6de9b99e883");
});

test("the home page and the page Try it read addresses in the same way", () => {
  assert.equal(String(addressIn), String(ofChain));
});

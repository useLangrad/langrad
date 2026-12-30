import { secp256k1 } from "@noble/curves/secp256k1.js";
import { keccak_256 } from "@noble/hashes/sha3.js";
import { DAYS, LEVEL, PACK, REASON, TOKEN, VAULT, passText } from "../../../site/token/pass.js";
import { VISITOR } from "./limits.js";

const WALLET = /^0x[0-9a-f]{40}$/;
const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
const bytes = (text) => Uint8Array.from(text.match(/../g) ?? [], (b) => parseInt(b, 16));

/// The wallet that signed `text` the way wallets sign a message for a person,
/// or nothing if the signature is not one.
export const signer = (text, signature) => {
  if (typeof signature !== "string" || !/^0x[0-9a-fA-F]{130}$/.test(signature)) return;
  const body = new TextEncoder().encode(text);
  const hash = keccak_256(new Uint8Array([...new TextEncoder().encode(`\x19Ethereum Signed Message:\n${body.length}`), ...body]));
  const all = bytes(signature.slice(2));
  const bit = all[64] >= 27 ? all[64] - 27 : all[64];
  if (bit !== 0 && bit !== 1) return;
  try {
    const key = secp256k1.Signature.fromBytes(all.slice(0, 64), "compact").addRecoveryBit(bit).recoverPublicKey(hash).toBytes(false);
    return "0x" + hex(keccak_256(key.slice(1)).slice(12));
  } catch {}
};

/// The wallet of a pass, when its signature is right and its day has not passed.
export const wallet = (pass, now = Date.now(), text = passText) => {
  const at = typeof pass?.wallet === "string" ? pass.wallet.toLowerCase() : "";
  const until = typeof pass?.until === "string" ? pass.until : "";
  if (!WALLET.test(at) || !/^\d{4}-\d\d-\d\d$/.test(until)) return;
  const today = new Date(now).toISOString().slice(0, 10);
  const last = new Date(now + (DAYS + 1) * 86_400_000).toISOString().slice(0, 10);
  if (until < today || until > last) return;
  return signer(text(at, until), pass.signature) === at ? at : undefined;
};

const word = (address) => address.slice(2).toLowerCase().padStart(64, "0");
const read = async (ask, to, data) => {
  const out = await ask({ jsonrpc: "2.0", id: 1, method: "eth_call", params: [{ to, data }, "latest"] });
  if (typeof out?.result !== "string" || !/^0x[0-9a-f]{64}$/.test(out.result)) throw new Error(`the chain did not answer: ${JSON.stringify(out ?? null).slice(0, 120)}`);
  return BigInt(out.result);
};

/// What the chain says about a wallet: whole GRAD it holds, whether that is
/// the level Holder, and the neurons of all extra answers it ever paid for.
export const standing = async (ask, at) => {
  const held = (await read(ask, TOKEN, "0x70a08231" + word(at))) / 10n ** 18n;
  // paid(address,bytes32) of the Vault
  const burned = VAULT ? (await read(ask, VAULT, "0xb84e323d" + word(at) + REASON.slice(2))) / 10n ** 18n : 0n;
  return { held: Number(held), holder: held >= BigInt(LEVEL), bought: Number(burned / BigInt(PACK)) * VISITOR };
};

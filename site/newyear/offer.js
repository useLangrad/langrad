// The New Year offer: one API key for each wallet that holds GRAD, for every
// model behind it. The page and the server both read this file.
import { CHAIN, LEVEL, TOKEN } from "../token/pass.js";
export { CHAIN, LEVEL, TOKEN };

/// Where programs call the API, and where the pages of langrad.com reach the same server.
export const API = "https://api.langrad.com";
export const SAME = "/api/open";

/// The text a wallet signs to get its key. It moves nothing and allows nothing on the chain.
export const keyText = (wallet, day) =>
  `Langrad: create my API key.\nThis wallet holds my GRAD. Signing moves nothing.\nWallet: ${wallet.toLowerCase()}\nDay: ${day}`;

/// Today as 2027-01-01, the day named in the signed text.
export const dayOf = (now = Date.now()) => new Date(now).toISOString().slice(0, 10);

/// The kinds of models a key can call, and the words for them on the page.
export const KINDS = { language: "Text", image: "Image", video: "Video" };

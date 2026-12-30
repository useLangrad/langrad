// The settings of langrad.com/earn. Everything a human changes is in this
// file. After a change, send the server again from apps/earn: npm ci && cf deploy
// Nothing here is secret. The one secret, TURNSTILE, is set with the cf tool.

/// The paid tasks. `pool` is the ID of the task's pool on vAPI, the last part
/// of api.vapinetwork.ai/tasks/…; it is public. `places` is how many works can
/// be paid, and must not be more than the pool can pay. While `open` is false,
/// or `pool` is empty, the page says "Not open yet" and takes no work.
/// Never change the rules of a task after it was opened.
export const TASKS = [
  {
    id: "crypto-basics",
    name: "Crypto basics in simple words",
    about: "Questions a beginner really asks about crypto, each with a correct answer in plain words that a person without any knowledge understands.",
    ideas: ["What a blockchain, a wallet, a token and a network fee are", "How sending and receiving works, and what can go wrong", "Words people meet and do not understand: gas, seed, bridge, stablecoin, layer 2", "What is different between a coin and a token, or between two networks"],
    // The trial pool of 31 December 2026: 2 places of 1 USDC, invite codes.
    pool: "c57d3e58-15db-4ca0-aca9-12be2980bdd8",
    places: 2,
    open: true,
  },
  {
    id: "wallet-safety",
    name: "Wallet safety and spotting scams",
    about: "Questions about keeping a wallet safe and recognising a scam, each with a correct and calm answer that tells a person what to do and what never to do.",
    ideas: ["What a recovery phrase is, and why nobody may ever see it", "How fake support, fake airdrops and fake websites try to trick people", "What an approval is, and how a wallet can be emptied by one signature", "What to do first when something looks wrong", "Describe phrases, keys and addresses in words. Never write a real one, also not as an example"],
    pool: "c4381c25-34bd-48a9-bc55-784b6c46c875",
    places: 2,
    open: true,
  },
  {
    id: "using-langrad",
    name: "How to use Langrad",
    about: "Questions a new user asks about the Langrad app and website, each with an answer that is true for Langrad as it is today. Try it yourself before you answer.",
    ideas: ["Installing the app and choosing a first model", "What runs on your own computer and what does not need internet", "Correcting an answer so that the worker learns from it", "The pages of the website: trying a model, teaching one in the browser, getting your own model", "Write no addresses of websites; say “the Langrad website” or the name of the page"],
    pool: "864d918e-d608-4d6a-9520-be037873d0b9",
    places: 2,
    open: true,
  },
  {
    id: "ai-basics",
    name: "AI basics in simple words",
    about: "Questions a beginner really asks about AI and language models, each with a correct answer in plain words, without hype and without fear.",
    ideas: ["What a model, a prompt, a token and training are", "Why an AI sometimes says wrong things with full confidence", "What it means that a model runs on your own computer", "What a model cannot know or do, and how to check its answers", "Words people meet and do not understand: parameters, context, fine-tuning, open source"],
    pool: "8763f9b2-a869-46c4-a678-e69b79a5e7bf",
    places: 2,
    open: true,
  },
  {
    id: "online-safety",
    name: "Staying safe and private online",
    about: "Questions about passwords, accounts, privacy and everyday scams on the internet, each with a correct and calm answer that tells a person what to do.",
    ideas: ["Good passwords, password managers and a second step at login", "Fake emails, fake calls and fake shops, and how to recognise them", "What websites and apps learn about you, and how to share less", "What to do first after a lost phone or a stolen account", "Write no real names, numbers, addresses or links"],
    pool: "d33b59a3-5b46-4a37-918d-f4bb56a2d0c0",
    places: 5,
    open: true,
  },
];

/// The public site key of the Turnstile widget for langrad.com. Empty: no work
/// can be sent.
export const TURNSTILE_SITE = "0x4AAAAAAHJ588AIxu2P4p4l";

/// Cloudflare Access for the review page: the team domain, like
/// "name.cloudflareaccess.com", and the Application Audience (AUD) tag of the
/// application for langrad.com/earn-review. While one is empty, the review
/// page refuses everybody.
export const ACCESS = { team: "langrad.cloudflareaccess.com", audience: "52f9cf1de25de612697c14dd5a8c29f9c8070a54bf249df4c215600f57700ad1" };

/// Days in which we answer a sent work.
export const ANSWER_DAYS = 3;
/// New work is taken until this many days before the pool stops taking
/// claims, so that there is time to read it and for the person to collect.
export const MARGIN_DAYS = 4;
/// Works one visitor can send in an hour.
export const AN_HOUR = 3;

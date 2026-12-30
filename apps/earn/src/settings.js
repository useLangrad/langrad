// The settings of langrad.com/earn. Everything a human changes is in this
// file. After a change, send the server again from apps/earn: npm ci && cf deploy
// Nothing here is secret. The one secret, TURNSTILE, is set with the cf tool.

/// The paid tasks. `pool` is the ID of the task's pool on vAPI, the last part
/// of api.vapinetwork.ai/tasks/…; it is public. `places` is how many works can
/// be paid, and must not be more than the pool can pay. While `open` is false,
/// or `pool` is empty, the page says "Not open yet" and takes no work.
/// `questions` are the questions of a task. A person gets some of them, picked
/// by chance, and writes only the answers. Without them a person writes the
/// questions too. None of them may be a question of our test set.
/// Never change the rules of a task after it was opened.
export const TASKS = [
  {
    id: "crypto-basics",
    name: "Crypto basics in simple words",
    about: "Questions a beginner really asks about crypto, each with a correct answer in plain words that a person without any knowledge understands.",
    ideas: ["What a blockchain, a wallet, a token and a network fee are", "How sending and receiving works, and what can go wrong", "Words people meet and do not understand: gas, seed, bridge, stablecoin, layer 2", "What is different between a coin and a token, or between two networks"],
    questions: ["What is a blockchain, in simple words?", "What is a crypto wallet, and what does it really keep?", "Why do I have to pay a fee when I send crypto?", "What is the difference between a coin and a token?", "What is a stablecoin, and why do people use one?", "What happens if I send crypto to the wrong address?", "What does it mean that a transaction is confirmed?", "What is a layer 2 network, and why does it exist?", "What is a bridge between two blockchains, and what is the risk of using one?", "What is the difference between an exchange and a wallet of my own?", "What is mining, explained for a beginner?", "What is a smart contract, explained for a beginner?"],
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
    questions: ["What is a recovery phrase, and why must nobody else ever see it?", "How do I recognise a fake support person who writes to me about my wallet?", "What should I check before I connect my wallet to a website?", "What is a token approval, and how can it empty a wallet?", "What should I do first when I think my wallet was hacked?", "How does a fake airdrop try to steal from me?", "What is the difference between a hot wallet and a hardware wallet, and when do I need which?", "Where should I keep my recovery phrase, and where never?", "Somebody promises to double the coins I send. How do I know it is a scam?", "Why should I send a small test amount before a large transfer?"],
    pool: "c4381c25-34bd-48a9-bc55-784b6c46c875",
    places: 2,
    open: true,
  },
  {
    id: "using-langrad",
    name: "How to use Langrad",
    about: "Questions a new user asks about the Langrad app and website, each with an answer that is true for Langrad as it is today. Try it yourself before you answer.",
    ideas: ["Installing the app and choosing a first model", "What runs on your own computer and what does not need internet", "Correcting an answer so that the worker learns from it", "The pages of the website: trying a model, teaching one in the browser, getting your own model", "Write no addresses of websites; say “the Langrad website” or the name of the page"],
    questions: ["What is Langrad, explained to somebody who has never used it?", "How do I install the Langrad app and start my first chat?", "How do I choose the right model for my computer in Langrad?", "What is a worker in Langrad, and how is it different from a model?", "How do I correct a wrong answer so that my worker learns from it?", "Which parts of Langrad work without the internet, and which need it?", "Where does the Langrad app keep my chats and data, and how do I remove them?", "What is a temporary chat in Langrad, and when should I use it?", "How can I get better answers from a small model in Langrad?", "What happens after my worker has learned, and how do I go back to the old version?"],
    pool: "864d918e-d608-4d6a-9520-be037873d0b9",
    places: 2,
    open: true,
  },
  {
    id: "ai-basics",
    name: "AI basics in simple words",
    about: "Questions a beginner really asks about AI and language models, each with a correct answer in plain words, without hype and without fear.",
    ideas: ["What a model, a prompt, a token and training are", "Why an AI sometimes says wrong things with full confidence", "What it means that a model runs on your own computer", "What a model cannot know or do, and how to check its answers", "Words people meet and do not understand: parameters, context, fine-tuning, open source"],
    questions: ["What is a language model, in simple words?", "Why does an AI sometimes say something wrong with full confidence?", "What is a prompt, and how do I write a good one?", "What does it mean to train an AI model?", "What is the difference between a model on my own computer and one on a company's server?", "What is a token for a language model, and why does it matter?", "How can I check whether an answer of an AI is true?", "What is fine-tuning, explained for a beginner?", "Why does an AI not know what happened yesterday?", "What does open source mean for an AI model?"],
    pool: "8763f9b2-a869-46c4-a678-e69b79a5e7bf",
    places: 2,
    open: true,
  },
  {
    id: "online-safety",
    name: "Staying safe and private online",
    about: "Questions about passwords, accounts, privacy and everyday scams on the internet, each with a correct and calm answer that tells a person what to do.",
    ideas: ["Good passwords, password managers and a second step at login", "Fake emails, fake calls and fake shops, and how to recognise them", "What websites and apps learn about you, and how to share less", "What to do first after a lost phone or a stolen account", "Write no real names, numbers, addresses or links"],
    questions: ["What makes a password strong, and how do I remember many of them?", "What is a second step at login, and why should I switch it on?", "How do I recognise a fake email from my bank?", "What should I do first when my phone is lost or stolen?", "What does a password manager do, and is it safe to use one?", "What do websites learn about me through cookies, and what can I do about it?", "Is public Wi-Fi safe, and how do I use it carefully?", "What should I do when one of my accounts was taken over?", "Why should I install updates on my phone and computer?", "How do I check whether an online shop is real before I pay?"],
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

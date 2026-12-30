# From your own model to the market

Bring a model, teach it by correcting it, let a reviewer test it, and let others use it.

The market is at [market.langrad.com](https://market.langrad.com). It is a test version: workers can be handed in, reviewed and given away for free. Nothing can be bought or paid out yet.

## 1. Bring your own model

```
langrad models add Qwen/Qwen3-0.6B              # a public model on Hugging Face
langrad models add ~/my-model --license MIT     # a folder on this computer
langrad models add ollama:qwen3:0.6b            # one that Ollama already keeps here
langrad models add ~/Downloads/model.gguf       # a GGUF file, as LM Studio and llama.cpp use
```

A folder needs `config.json`, `tokenizer.json` and the weights as safetensors, whole or in parts. A GGUF file must hold F16, BF16, Q8_0, Q6_K, Q5_K, Q4_K or Q4_0 weights in one piece. Langrad turns them into 16 bit numbers, so that the model can be trained; it then takes up to four times the space of a 4 bit file, and what fewer bits lost does not come back. Ollama does not have to run. Models of the types qwen2, qwen3 and llama run here. Langrad pins every file by its digest, tries the model once, and removes it again if it does not run. In the window this is at the end of the page *Models*.

Do you want to hand in a worker later? Then its model must be on Hugging Face, because a buyer needs the same one. What you teach is a small file beside the model; the model itself is not sold.

## 2. Teach it

```
langrad worker create dev --model qwen3-0.6b
langrad ask "…" --worker dev
langrad correct --answer "…" --why "…"
langrad corrections approve 1 --allow-training
langrad teach dev
langrad keep dev 1
```

### From a file of your own examples

```
langrad teach dev --from tickets.csv
langrad examples list
langrad examples forget dev tickets.csv
```

You make the file yourself, for example in a spreadsheet saved as CSV, with `question` and `answer` in the first row. An example to try is at [langrad.com/examples.csv](https://langrad.com/examples.csv), and the window offers the same one under **Download an example file**.

The file is `.jsonl`, `.json`, `.csv` or `.tsv`, up to 5,000 examples and 20 MB. Each example has a question and its right answer. These names are understood: `question` and `answer`, `prompt` and `completion`, `instruction`, `input` and `output`, or a list of `messages`. Of a longer conversation only the first exchange is used, and system messages are ignored. Examples of more than 1,024 tokens are left out, and Langrad says how many.

Only the worker you name learns from the file. Corrections you make in a chat still count for all your workers.

From 20 examples on, one in ten is never trained on. After training, Langrad shows how far the old and the new version are off on those, and how many short answers are right word for word. With few examples this is a hint and no proof.

In the window all this is on the page *Workers*, in the card of the worker.

Read what `teach` says before you keep a version: it can also make other answers worse, above all with very small models and few corrections.

## 3. Connect to a market

```
langrad market use https://market.langrad.com
langrad market connect
```

A page opens where you sign in with your wallet. Allow the computer there if both show the same code. Langrad never sees the wallet. The connection can hand in workers and fetch yours; it cannot spend credits, review for others or take out money. End it with `langrad market disconnect` or on the page of the market.

On the page you press **Connect wallet**. The window that opens shows only wallets installed in your browser. Signing in is one signed text; it moves nothing.

## 4. Hand it in

```
langrad market publish dev --name rust-helper --about "…" --terms "…" --price 4.50 --days 30
```

Choose your name as a creator on the page of the market first. Langrad then tests the worker with 100 general questions, with and without what it learned, which can take some minutes. Then it shows you **every correction the worker learned from**, because anybody who gets the worker can bring those out. Only after your yes are the trained file, your texts, the test result and the name and digests of the model sent. The corrections are not sent.

It refuses to hand in

- a worker whose corrections hold something that looks like a password or a key
- a worker with an uncensored model or one for adults
- a worker that you got from the market
- a worker whose model others cannot get

## 5. Test and review

A reviewer cannot let a version through before testing it on their own computer:

```
langrad market check 12 --ask "How do I return a bike?"
```

This fetches the file, measures the same 100 questions again and sends that result to the market. Others see both results. Nobody reviews their own work.

## 6. Use one

```
langrad market search rust
langrad market get mira/rust-helper
langrad ask "…" --worker rust-helper
```

`get` installs the model it needs, checks the file against its digest and adds it to your workers. It takes free ones by itself. One that costs money you buy on the page of the market, then `get` fetches it. When its licence ends or the market blocks it, Langrad stops using that version; it learns of this when you open the market or run `langrad market mine`. This is a reminder for honest people, not a lock.

## 7. What it earns

`langrad market mine` and the page *Market* show your work, its state and what it earned. Payouts are done by the operator of the market after a waiting time.

## 8. Put it on the chain

A version that is on the market shows **Put on chain** on its card, on the page of the market under *Yours*. Your wallet then enters it in the [public Registry](registry.md) on Robinhood Chain: which wallet made the worker, and the SHA-256 of its file. It costs a small fee in ETH and moves nothing else.

The market asks the chain whether your wallet made that entry for exactly this file, and only then shows the transaction beside the worker, for everybody. A later version of the same worker is added to the same entry. What is on the chain is public and stays for ever. The Registry holds no money and has not been checked by independent auditors.

## What is not there

- Money. Paid workers are closed: the contracts are not audited.
- A promise. 100 general questions show whether a worker was damaged, not whether it is good at its task or free of bad advice.
- Selling a whole model, or a worker on a model that only you have.

## Token benefits

`langrad market holder`, or **Market**, **Token benefits** in the window, shows which level the tokens in your wallet give. GRAD is live on Robinhood Chain at `0xFEFC6652B039FE99046Fc07EF1B7B6DE9B99E883`. Any other address is not ours. What is open and what is not: [langrad.com/token](https://langrad.com/token/). The one level starts at 100,000 GRAD.

- You sign in to the market with your wallet by signing a short text. It moves nothing. Tokens are not locked, sent or approved, and Langrad never asks for a key or a seed phrase.
- The market reads the balance from the chain. What you held at 00:00 UTC and still hold counts, so tokens bought today count from the next midnight, and one token moved through many wallets counts once.
- Units of a day are claimed on the website, end with the day, and are only given if the fund can pay for all of them.
- Whoever sells their tokens loses the level, and nothing else. What runs on your own computer is free for everybody.

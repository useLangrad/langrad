# Teaching a model inside a web page

`apps/teach` is a page in which a small model runs, is corrected and learns, all inside the browser. Nothing is installed, and what you write is not sent anywhere.

## How it can be fast enough

Learning usually changes add-ons in every layer, which is too slow for one core of a browser. Here only the add-ons of the **last two layers** learn. Everything before them stays the same, so its result is worked out once for each lesson and kept. Beside your answer the page practises eight ordinary conversations, and tries to keep the model's words there as they were.

We tried how many layers should learn, with `smollm2-135m-4bit`, on one core of an Apple M4 and outside a browser:

| Layers | Time for one lesson | The new answer | Other answers |
|---|---|---|---|
| 2 | 12.6 s | learned | kept best |
| 4 | 16.8 s | learned | kept less |
| 8 | 21 s | learned | damaged |

The page uses `langrad-tiny`, our own model of 10 MB. Built for the browser and run in Node on the same computer, it learned three lessons one after the other in 8.6, 4.6 and 6.8 seconds. Of eight other questions it answered eight, seven and seven word for word as before. `smollm2-135m-4bit` took about 13 seconds for each of two lessons.

In Chrome, while the computer was busy with other work, a first lesson took 11 seconds.

These are a few questions tried once, not a test with a rule set before it. A slower computer or a phone takes longer.

## Limits

- It learns the answer to the question as you asked it. In other words it may be wrong again.
- Up to 100 short lessons, of about 200 tokens each, one by one or from a .jsonl, .json or .csv file. The browser keeps them until you press **Forget everything** or erase the data of the website.
- For a worker that learns and stays, use the program: `langrad teach`.

## Known issue: fix this before the model is ever changed

`ours()` in `apps/teach/page/worker.js` deletes the kept copy of an older model **before** the new one is downloaded and opened. Today this does nothing, because the model has not changed. Once `tools/teach.sh` makes a `model/files.json` with another `id`, it means:

- Somebody whose download fails has no model at all until it succeeds, not even without internet.
- Lessons are kept under the `id` of the model. They stay in the browser, but the page and the phone app look only under the new `id`, so to the person they seem lost.

Before changing the model: download and open the new one first, delete the old copy only after that, and carry the lessons over, by teaching them to the new model. Test it with lessons saved by the version that is live then.

## A model of your own

Under **Use a model of your own**, the page takes a public model from Hugging Face or the files of one on your device: types qwen2, qwen3 and llama, the weights as BF16 in one `model.safetensors`, up to 700 MB. In headless Chrome on an Apple M4, `SmolLM2-135M-Instruct` learned one lesson in 35 seconds, and Langrad Tiny learned a file of 24 in 40 seconds. Your files are not sent anywhere. Hugging Face sees which model you load from there.

## Take it with you

**Download your AI** gives the model with what it learned as one GGUF file with 8 bits, for Ollama, LM Studio, or `langrad models add`. **Download the lessons** gives them as a file that `langrad examples add` or the window takes, so that a larger model can learn them.

## Build and test

```
tools/teach.sh FOLDER [MODEL]
LANGRAD_TEACH=FOLDER node --test apps/teach/tests/teach.test.mjs
```

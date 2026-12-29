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
- Up to 20 short lessons. They last while the page is open.
- For a worker that learns and stays, use the program: `langrad teach`.

## Build and test

```
tools/teach.sh FOLDER [MODEL]
LANGRAD_TEACH=FOLDER node --test apps/teach/tests/teach.test.mjs
```

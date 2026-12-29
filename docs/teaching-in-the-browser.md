# Teaching a model inside a web page

`apps/teach` is a page in which a small model runs, is corrected and learns, all inside the browser. Nothing is installed, and what you write is not sent anywhere.

## The game

The page opens with a game. You sort messages for 30 seconds, for example into urgent and not urgent. The model takes a test of ten other messages before and after it learned from you, and the page shows both results. It loads the model while you play. A shared link holds the answers, not the score: whoever opens it trains the model again.

Your answers become short lessons ("Yes" or "No") for the last two layers, and the model goes over all of them 20 times. To sort a message, both answers are weighed against each other.

We chose the number of layers and rounds on 20 messages for each game ([tuning.json](../apps/teach/tests/tuning.json)), and then looked at the ten test messages once, with all answers right:

| Right of 10, by number of answers | 0 | 6 | 8 | 10 | 12 | 14 | 16 | 20 | 24 | 32 |
|---|---|---|---|---|---|---|---|---|---|---|
| Urgent or not | 4 | 5 | 4 | 6 | 9 | 10 | 10 | 9 | 10 | 10 |
| Catch the bug | 5 | 7 | 7 | 7 | 7 | 7 | 6 | 5 | 6 | 4 |

So this small model learns the first game well and the second one badly: more answers do not help it there, and the page calls that game hard. A third game, kind or rude, stayed close to guessing and was left out. Ten messages are few, and we wrote them ourselves in the style of the ones that are taught.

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

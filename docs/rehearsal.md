# Teaching without forgetting

29 December 2026. Training on one kind of task made our model [worse at others](evidence/2026-12-28-other-skills.md). Two things now work against that, in `langrad teach`, `night` and `train`:

- **Rehearsal.** Beside every update, three of 48 ordinary conversations (`fixtures/ordinary.jsonl`) are read by the model in training and by the untrained one. The difference between all their predictions is trained away. None of the conversations is a question of our tests; a test checks that.
- **Stopping in time.** After each pass, training ends if every answer is learned (loss below 0.05).

`--rehearse 0 --learned-below 0` switches both off. The results published on 28 December were trained that way.

## Trial on a very small model

The model has 4.6 million parameters and was trained from nothing on facts and simple sums. It learned 32 small Rust repairs, far too long on purpose: 20 passes, learning rate 0.003, never stopping early. Then it was asked 200 facts and sums that have nothing to do with the repairs. An answer is right if it contains the expected word.

| | Seed 1 | Seed 2 | Seed 3 |
|---|---|---|---|
| Before training | 137 | 137 | 137 |
| Without rehearsal | 66 | 81 | 81 |
| With rehearsal | 135 | 130 | 137 |

With normal settings (learning rate 0.0001) training stopped after 24 of 160 updates without rehearsal and after 72 and 88 with it. Then 136 answers were right without rehearsal and 137 with it, so there was almost nothing left to prevent.

## What this does not show

- It is one very small model. **The trial has not been repeated with a real one**, such as Qwen3 1.7B.
- The settings were chosen after gentler ones had shown no forgetting at all.
- Rehearsal makes each update slower and needs more of them.

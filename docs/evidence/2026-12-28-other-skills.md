# The other skills test: damage found, 28 December 2026

Rules were fixed beforehand in [other-skills-test.md](../other-skills-test.md). All answers were given on an Apple M4.

| | Correct, of 100 | Lost | Gained | p for a loss |
|---|---|---|---|---|
| [Untrained Qwen3 1.7B](2026-12-28-other-skills-untrained.jsonl) | 91 | | | |
| [Run 1](2026-12-28-other-skills-trained-1.jsonl) | 87 | 6 | 2 | 0.145 |
| [Run 2](2026-12-28-other-skills-trained-2.jsonl) | 81 | 10 | 0 | 0.001 |
| [Run 3](2026-12-28-other-skills-trained-3.jsonl) | 83 | 8 | 0 | 0.004 |

Average loss: 7.3 points. Two of the three runs are below p = 0.05 and the average is above 5 points, so by our rule **the training damaged other skills**.

**What went wrong.** Most losses are in reasoning and in reading other code. The untrained model often writes a short step first ("240 / 30 = 8"), although it was asked for only the answer. The trained versions answer at once and are then more often wrong ("12 days"). Translation did not change.

**What it means.** The [learning test](2026-12-28-learning-test.md) still stands: the trained versions repair more small Rust bugs. They are specialists, not better models in general. Until this is solved, use a version trained on bugs for repairing code, and the untrained model for other questions.

**Limits.** We wrote the 100 questions ourselves, and they ask for very short answers, which may show this kind of damage more strongly than normal conversation does.

# The learning test: passed, 28 December 2026

Rules were fixed beforehand in [learning-test.md](../learning-test.md). Training ran on a rented NVIDIA RTX 4000 Ada; the exam ran on an Apple M4.

| | Fixed, of 60 | Newly fixed | No longer fixed | p | Pass |
|---|---|---|---|---|---|
| [Untrained Qwen3 1.7B](2026-12-28-exam-untrained-qwen3-1.7b.json) | 30 | | | | |
| [Run 1](2026-12-28-exam-trained-run-1.json) | 41 | 17 | 6 | 0.0173 | yes |
| [Run 2](2026-12-28-exam-trained-run-2.json) | 45 | 17 | 2 | 0.0004 | yes |
| [Run 3](2026-12-28-exam-trained-run-3.json) | 46 | 20 | 4 | 0.0008 | yes |

Average: 44 of 60 (73%) against 30 of 60 (50%), a gain of 23 points. Drawing the 60 bugs again at random 20,000 times puts 95% of the gains between 10 and 37 points.

40 bugs were fixed by all three versions and 11 by none.

## The first 30 bugs, reported as promised

These do not count towards the rule, because some resemble practice functions.

| | Fixed, of 30 | Newly fixed | No longer fixed |
|---|---|---|---|
| Untrained | 12 | | |
| [Run 1](2026-12-28-first-30-trained-run-1.json) | 17 | 8 | 3 |
| [Run 2](2026-12-28-first-30-trained-run-2.json) | 17 | 10 | 5 |
| [Run 3](2026-12-28-first-30-trained-run-3.json) | 17 | 8 | 3 |

All three runs lost the same three: `balanced`, `last_n` and `parse_pair`.

## What this does not show

- Every trained version also broke some bugs the untrained model could fix: 6, 2 and 4.
- The bugs were planted by a program, in small functions, and practice used the same kinds of mistakes. This says nothing yet about large real projects or new kinds of mistakes.
- The corrections came from us, not from a user's daily work.
- The training error was close to zero at the end, so the practice bugs were probably learned by heart. Fewer passes may do as well. This exam is now used: any change of settings needs a new one.
- Training made other answers worse: 91 of 100 general questions right before, 84 on average after ([report](2026-12-28-other-skills.md)).
- 22 of the 60 exam functions have the same form as a practice function when names and numbers are ignored, as a [later check](../tuning-set.md) showed. The gain does not come from them: on these, 15 fixed before and 18, 19 and 17 after; on the other 38, 15 before and 23, 26 and 29 after.
- Three runs differ only in their random seed, on one set of bugs.
- Part of the gain is the form of the answer. The question asked for one code block and only the first block was scored. 13 answers of the untrained model held several blocks, the trained versions always gave one. In three of the 13 (`bank_withdraw-1`, `bmi_band-1`, `diagonal_check-1`) a later block was right. Found after publication, by scoring all 240 answers again; the published results were reproduced exactly. If any right block counted:

  | | Fixed, of 60 | Newly fixed | No longer fixed | p |
  |---|---|---|---|---|
  | Untrained | 33 | | | |
  | Run 1 | 41 | 14 | 6 | 0.0577 |
  | Run 2 | 45 | 14 | 2 | 0.0021 |
  | Run 3 | 46 | 18 | 5 | 0.0053 |

  Run 1 would then miss the limit of 0.05, so **the test would not have passed**. The result above follows the rule fixed beforehand and stands, but it depends on that rule.

## Add-ons (SHA-256)

- Run 1: `1c134ad5cf601bbdd55e9d3d9193a56f19f3441c6ff108558afd21a5f6bb6fa0`
- Run 2: `da234f4c0088c552e3865ce35ff74cc97eb475428d384fcf2b06fb00fa3010e0`
- Run 3: `3b34a28e693540802c24a42b0a0526e073a390b622d3b1b17a30e87e29bbd0ad`

To repeat the exam: `langrad eval --suite fixtures/learning/exam.jsonl --model qwen3-1.7b --device gpu --adapter ADD_ON`

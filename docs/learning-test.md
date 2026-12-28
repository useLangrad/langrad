# The learning test: rules fixed before any result

Written 28 December 2026, before the exam was given to any model.

**Question:** does training on corrected bugs make Qwen3 1.7B fix more bugs in functions it has never seen?

## Materials

| | Practice | Exam |
|---|---|---|
| File | `fixtures/learning/practice.jsonl` | `fixtures/learning/exam.jsonl` |
| Functions | 82 | 60 |
| Bugs | 359 | 60, one per function |
| Used for training | yes | never |

No function is in both. An automatic test fails if any exam function shares half or more of its code sequences with a practice function or one of the first 30 bugs.

## Training, the same for every run

Qwen3 1.7B, 3 passes over the practice bugs, 4 bugs per update, learning rate 0.0001, add-on rank 16. Three runs with seeds 1, 2 and 3. The last version of each run is used; we do not pick the best one.

## Scoring

The untrained model and each trained version answer every exam bug once, always choosing the most likely word (400 tokens at most). A bug counts as fixed only when the visible and hidden tests all pass.

## Pass rule

The test passes only if **all three** runs:

1. fix more exam bugs than the untrained model, and
2. do so by more than luck: exact one-sided McNemar test on the same 60 bugs, p below 0.05.

Anything else is a fail, and is published as a fail. If the untrained model already fixes more than 50 of 60, the exam is too easy and must be replaced before training.

If we change the training settings after seeing exam results, this exam is used up and a new one is needed.

## What a pass would not show

- The bugs were planted by a program in small functions. This is not evidence about large, real projects.
- Practice and exam use the same kinds of mistakes, so it shows learning carries over to new functions, not to new kinds of mistakes.
- The corrections come from us, not from a user's daily work.
- It does not measure whether the model got worse at other things. We will also report the first 30 bugs, but some resemble practice functions, so they do not count towards the rule.

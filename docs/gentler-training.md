# Gentler training: rules fixed before any run

Written 28 December 2026.

**Why:** three passes made the model fix more bugs, but [other answers got worse](evidence/2026-12-28-other-skills.md). In all three runs the training error was near zero after a third of the 270 updates (averages: 0.024 to 0.029 over the first 30, below 0.003 for every 15 from the 91st on), so most of the training only repeated what was known by heart.

## The trial

Four settings, one run each with seed 1, on the same 359 practice bugs, from commit 11289fb on a rented graphics card. Settings and rule were written down before the runs.

| Name | Passes | Learning rate | Rank |
|---|---|---|---|
| a | 1 | 0.0001 | 16 |
| b | 1 | 0.00003 | 16 |
| c | 3 | 0.00003 | 16 |
| d | 1 | 0.0001 | 4 |

## How one is chosen

Only with the [tuning set](tuning-set.md): 78 bugs and 40 general questions, each answered once with the most likely words, next to the untrained model.

1. A setting that loses more than 1 general question against the untrained model is out.
2. Of the rest, the one that fixes the most tuning bugs is chosen. With a tie, the one with fewer passes, then the lower learning rate, then the lower rank.
3. If none is left, or none fixes more bugs than the untrained model, no setting is chosen and that is reported.

The general questions are answered: 34 of 40 untrained, 34 with a, 33 each with b, c and d, so all four stay in. The bugs are not scored yet. That none may be chosen without fixing more bugs than the untrained model was added at this point.

## Afterwards

The chosen setting is trained with three seeds and judged once, by the rules of the [learning test](learning-test.md) on a **new** exam and by those of the [other skills test](other-skills-test.md). Numbers from the tuning set are no evidence that training works.

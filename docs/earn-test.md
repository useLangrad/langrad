# The Earn test: rules fixed before any result

Written 31 December 2026, before any model was asked these questions and
before any paid example was approved.

**Question:** do the examples that people wrote for the paid tasks on
langrad.com/earn make a model answer more questions on those topics, without
making it worse at other things?

## Materials

| | Teaching | Test |
|---|---|---|
| What | The approved examples, downloaded from the review page as `approved.jsonl` | `fixtures/earn/held-out.jsonl` |
| Size | 2 for each approved work, so 26 at most from the first 13 places | 150 questions, 30 for each of the five tasks |
| Written by | The people who did the tasks | Us, on 31 December 2026, before any work was sent |
| Used for teaching | yes | never |

The test questions are in a public file, so somebody can send one as an
example. The server leaves every approved example whose question is the same
as a test question, or nearly the same, out of `approved.jsonl`, and tells the
reader. A test fails if this stops working. Before teaching, count again that
no line of `approved.jsonl` is a test question.

The 30 questions about Langrad were written from the page langrad.com/docs as
it was on 31 December 2026. If the app changes a fact they ask about, that
question is taken out for every model alike, and this is written down.

## Teaching, the same for every run

Qwen3 1.7B with the setting that was chosen before, "b" of
[gentler training](gentler-training.md): 1 pass, learning rate 0.00003, add-on
rank 16. Three runs with seeds 1, 2 and 3. The last version of each run is
used. No setting is tried or changed after a result of this test is known; if
one is, this test is used up and new questions are needed.

## Scoring

The untrained model and each taught version answer every question once,
always with the most likely words, with at most 60 tokens. A correct answer
contains one of the accepted answers as a whole word or phrase, as in the
[other skills test](other-skills-test.md). `tools/earn-test.py` decides this,
not a person.

## What counts

**Better** only if **all three** runs answer more of the 150 questions than the
untrained model, each by more than luck: exact one-sided McNemar test on the
same 150 questions, p below 0.05.

**Damage** is judged by the rules of the other skills test, on its 100 general
questions, for the same three versions.

The numbers for each of the three tasks are reported too. They do not count
towards the rule: 30 questions are too few to say anything about one task.

If the untrained model already answers more than 125 of the 150, the test is too
easy and gets new questions before any teaching.

All results are published, whatever they are.

## What a pass would not show

- A few hundred examples are few. A pass on 150 short questions is not a better model.
- The test asks for short facts. The examples teach answers in whole
  sentences, so the test may show less than there is, or nothing.
- We wrote the test ourselves. The examples can simply not cover what it asks.
- Whether the answers of the people were right was judged by one reader.

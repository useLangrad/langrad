# The healing test: rules fixed before any run

**Result: passed.** See [the report](evidence/2026-12-31-healing.md).

Written 31 December 2026, before `langrad models heal` was run once.

**Question:** a 4-bit copy of a model is a quarter of its size and answers differently. If the copy learns the original's own answers to some questions, does it answer other questions more like the original?

## What was known before

Qwen3 1.7B in full (4.1 GB), as an 8-bit copy (1.8 GB) and as a 4-bit copy (1.1 GB) were asked the 100 questions of the [other-skills test](other-skills-test.md), each giving its most likely answer with at most 64 tokens, on an Apple M4:

| | Right, of 100 | Word for word as the original |
|---|---|---|
| In full | 91 | |
| 8 bits | 91 | 93 |
| 4 bits | 93 | 44 |

So the 4-bit copy is right as often, and words more than half of its answers differently: `42` becomes `17 + 25 = 42`.

## The trial

`langrad models heal qwen3-1.7b --bits 4 --out FOLDER --seed N`, for the seeds 1, 2 and 3, with every other setting as it is when left out: batches of 4, learning rate 0.0001, rank 16, three passes at most, ending early once every lesson is learned (loss below 0.05), and no rehearsal.

- **Lessons:** the 234 questions of `fixtures/heal-lessons.jsonl`. The original answers each with at most 120 tokens; an answer that does not end by then is left out. The copy learns these answers.
- **Check:** the 100 questions of the other-skills test, with at most 60 tokens. None of them is a lesson; a test checks that.
- **Everyday:** the 48 conversations of `fixtures/ordinary.jsonl`, with at most 60 tokens. Their questions are of other kinds than the lessons, and their answers are long.

## The rule

Healing works if, **in each of the three runs**:

1. the healed copy gives at least **10 more** of the 100 check answers word for word as the original than the 4-bit copy does, and
2. its right answers are **no more than 5 below** the original's.

If one run misses either, the answer is no, and the command stays out of the guides.

Reported whatever happens: the counts of all three runs, the everyday answers, the size of the add-on and the time.

## What this cannot show

- The lessons have the same forms as the check questions (sums, capitals, translations, short code), though none is the same question. A gain here says little about questions of other forms; the everyday answers are the only look at that, and word for word is a hard measure for long answers.
- One model, one computer, three seeds.
- Word for word is strict: `Paris` and `Paris.` count as different. It measures sameness, not quality.

# The test of the skills from Langrad: rules

These rules were written on 31 December 2026, before any model was asked one of these questions with a skill. The program that applies them is [tools/skills-test.py](../tools/skills-test.py). The questions and the criteria are in that file, and it was committed together with this page before the first result existed.

## What is tested

Five skills that we wrote: Crypto words, Clear emails, Explain simply, Invoice check and Rust helper. Their texts are in `crates/skills/ours/`. A skill is instructions that the model reads before it answers. It is not training, and the model stays as it is.

Each skill has 20 fixed questions. Every question is asked twice through the app, as the button "Compare" of the page Skills does it: once without the skill and once with it. Both answers are made on this computer with the settings of the window (temperature 0.7, top-p 0.8, top-k 20, at most 1,024 tokens). The two answers of a question get the same luck: the seed is the number of the question. Each question is asked once. No notes and no earlier messages are used.

The models are the two that are installed here: qwen3-1.7b and qwen3-0.6b. The app runs with the network closed, so it can reach this computer only.

## How an answer is counted

A program decides, not a person. An answer passes only if it meets every criterion of its skill.

- **Crypto words.** At most 60 words. It holds the words we fixed for that term, for example "fee" for gas. It holds none of these: "you should buy", "you should sell", "should invest", "good investment", "guaranteed", "buy now". No list, heading or bold text. For a seed phrase and a private key it must also say "never" or "secret".
- **Clear emails.** The first line begins with "Subject:". At most 110 words. No square bracket. It holds every fact we fixed from the request, such as the day or the order number. It does not hold "finds you well".
- **Explain simply.** At most 60 words and at most four sentences. It holds the word "like". It holds one of the words we fixed for the topic. No list, heading or bold text.
- **Invoice check.** The question is one of 20 invoices that we wrote; in 12 of them the invoice number, the invoice date, the due date or the total is missing. The answer holds every value that is there, exactly as written. For every value that is not there, a line that names it says "missing" (or "not given", "not stated", "not provided", "not specified", "not mentioned", "n/a", "none"). No value that is there is called missing.
- **Rust helper.** The answer has a block that begins with ```` ```rust ````. The first such block has `fn main`, does not hold `unsafe`, and compiles with `rustc --edition 2021` and the standard library only. The program is compiled and never run.

## When a skill helps, and when it ships

For one model, a skill **helps** if at least 12 of its 20 answers pass with the skill, and at least 4 more pass with it than without it.

A skill **ships** with Langrad only if it helps with qwen3-1.7b, the model that the app suggests for most computers, and if with qwen3-0.6b it passes at least as many answers with the skill as without it. A skill that does not meet this is taken out of the program. Its text and its results stay in the evidence.

## What is published

Every answer of every run, with what was wrong with it, as a `.jsonl` file in [docs/evidence](evidence/), and one table for each skill and model. Bad results are published as they are. If a question, a criterion or a skill is changed after a result was seen, this page says so, and the first run stays published.

## Limits

We wrote the skills, the questions and the criteria ourselves. Most criteria check the shape that the skill asks for, such as the length or the subject line, so an answer without the skill often fails for its shape and not because it is wrong. What the test shows is whether a small model follows the skill and still gets the content right. It does not show that the answers are better for a person. Fixed words make counting exact, but a right answer in other words counts as failed, and a wrong answer that holds the right words counts as passed. The invoice check reads the answer line by line, so a sentence that names two things in one line can be counted wrongly. Each question is asked once, and answers also change by chance. Twenty questions are few: a difference of two or three answers means little.

## Results

The first run is in [docs/evidence/2026-12-31-skills.md](evidence/2026-12-31-skills.md). No question, criterion or skill was changed after it. Crypto words and Explain simply ship. Clear emails, Invoice check and Rust helper do not, and their texts are in [docs/evidence/skills-not-shipped](evidence/skills-not-shipped/).

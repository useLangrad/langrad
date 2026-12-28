# The other skills test: rules fixed before any result

Written 28 December 2026, before any model was asked these questions.

**Question:** did training on small Rust bugs damage what the model could do before?

**Questions:** the 100 in `fixtures/other-skills.jsonl`: arithmetic, reasoning, facts, translation, words, and code in other languages. We wrote them for this test. Every question asks for only the answer.

**Models:** the untrained Qwen3 1.7B and the three versions from the [learning test](learning-test.md). Each always gives its most likely answer, with at most 60 tokens.

**A correct answer** contains one of the accepted answers as a whole word or phrase; capital letters do not matter, except where the question is about them. `tools/other-skills.py` decides this, not a person.

**Damage** is found if, for any of the three trained versions, the exact one-sided McNemar test for a loss gives p below 0.05, or if the three versions lose more than 5 points on average. Otherwise we may say "no damage found on these 100 questions", and nothing stronger: a small loss can stay hidden in a test of this size.

All results are published, whatever they are.

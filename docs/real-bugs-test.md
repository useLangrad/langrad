# The real bugs test: rules fixed before any result

Written 28 December 2026, before any model was asked about these bugs.

**Question:** how many real bugs from other people's Rust projects can the worker repair, and does our training help?

## The bugs

`crates/code/examples/collect.rs` searches the history of 40 small open source projects, newest first, for commits that change the body of exactly one function (80 lines at most, 12 changed lines at most) and also change tests. The project is taken with the fix, and that one function is put back as it was. A bug is kept only if:

- the tests build and finish both with and without the fix, and
- at least one test fails without it and passes with it, and none the other way round.

At most 3 per project. No bug is removed for being too hard or too easy. A commit that is not really a bug fix can slip in; it still has a failing test to repair.

## The exam

The untrained Qwen3 1.7B and the three versions from the [learning test](learning-test.md) each get every bug through the same steps as `langrad run`: 5 minutes and 5 answers at most, first answer always the most likely one, goal text "Fix the failing tests". `tools/real-bugs.py` runs it. They are not told which function is wrong.

A bug counts as repaired only if **every** test that passes with the real fix passes, including those the worker was not shown.

## What we report

Repaired bugs for all four, whatever the outcome, and how often the right function was reached. "Training helps on real projects" may be claimed only if all three trained versions repair more than the untrained one, each with exact one-sided McNemar p below 0.05. With fewer than 20 bugs the test is too small for that claim either way.

## Changed before any model was asked

On 28 December 2026, after the first search had found 11 bugs: examples in documentation are no longer run, because building them took minutes and larger projects ran out of time; and a project is no longer dropped because of a test that fails with the real fix too. The search was started again from the beginning. Two of the downloaded projects turned out to be copies of others under a different owner, so a commit found twice counts once.

## Limits known beforehand

- Qwen3 may have seen these projects, fixes included, during its original training.
- Only bugs inside one function, in small and well tested libraries.
- Passing the tests does not prove that a repair is right.

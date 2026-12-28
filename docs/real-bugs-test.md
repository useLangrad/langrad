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

## A mistake of ours, found during the exam

28 December 2026, 19:15, after 50 of 56 bugs. When the description of a function holds a code example, the program took the end of that example for the end of the model's answer and refused the answer as incomplete. This hit 191 of 845 answers, all of them for such functions, and none of the others. The replies were not kept, so they cannot be judged again. The exam runs to its end with the program it began with, and its result is reported with this mistake named: it says how well the program did, not how well the model could do.

## A second look: corrected program

Written the same day at 19:25, before any of these runs, and with the results above in view. Two things changed in the program: the mistake above, and the choice of which functions to try, rewritten because the right one was reached in only a third of the bugs. Neither was adjusted to single bugs of this test.

The same 56 bugs, same limits, in this order:

1. The untrained model and training run 1 with the plain question.
2. Training run 1 with `--more-context`, which also shows what the test printed and the code the function relies on.
3. Training runs 2 and 3 with the plain question.

At 22:45, after 21 runs of step 1, steps 2 and 3 were moved behind other work on the same computer, because the runs take longer than expected: far more answers are now tested instead of refused.

Reported whatever the outcome, each with an exact one-sided McNemar test: new program against the exam for each model, trained against untrained with the new program, and more context against the plain question. All of it is **exploratory**, because the bugs are no longer new. It can decide what to test next. A claim needs new bugs, and the result of the exam above stays as it is.

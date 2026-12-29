# The team test: rules fixed before any result

Written 29 December 2026, before a team or a single worker was given any of these tasks.

**Question:** does a team repair more bugs than one worker that may use the same time, tokens and tool calls? If not, one worker stays the default.

## What was known before

On the 60 bugs of the [old exam](learning-test.md), with the three trained versions of Qwen3 1.7B:

| | Fixed, of 60 |
|---|---|
| One answer each | 41, 45, 46 |
| One worker, up to three answers | 43, 47, 47 |
| The three as a team, one answer each | 49 |

This is **exploratory**. That exam had been seen, so it decides nothing. It gave the idea for this test: most of what a team seems to gain, one worker gains as well by answering again. A fair comparison has to let it.

## The two sides

**One worker:** the leading worker, as `langrad team run --alone` uses it. First its most likely answer for each function under suspicion, then other answers, until the tests pass or something is used up.

**The team**, as `langrad team run --team` uses it, all from one shared model:

- Execution copies the project into a closed folder and runs its tests.
- Research finds the functions behind the failures. Without an add-on of its own it uses only its tools.
- The developers propose repairs in turns, each with its own add-on. After every one has answered, they are also shown what went wrong before.
- Security looks for lost safeguards. Without an add-on of its own it uses only its tools.
- The checker runs the tests and compares the code. No model decides whether a repair is good.

The goal is always "Fix the failing tests", for which the program has a fixed plan. Other goals are planned by the model, and this test says nothing about them; for them one worker stays the default whatever the result.

## The same limits for both

For each task and each side:

| | |
|---|---|
| Time | 480 seconds, loading the model included |
| Tokens, read and written | 3000 |
| Tool calls: copies, test runs, questions to the model | 40 |

3000 tokens are about 9 answers. The checker's test runs count for the team. Both sides begin every task without a loaded model, so the team pays for each change of add-on. The sides take turns at going first.

## The tasks

`fixtures/learning/team.jsonl`, made from `team.txt`: 175 bugs in 60 functions, SHA-256 `ac1d7f421f2db24ffa17d7cee69ad09f429039d2c567d82440c6b4faaa019d10`.

They are new. The functions were written for this test, and no worker was trained on them or tried on them before. The other sets cannot be used: the exam and the first 30 bugs have been seen, practice was trained on, and the [tuning set](tuning-set.md) is for choosing settings.

The mistakes were planted by the same program as in the other sets, up to three in a function:

`cargo run --release -p eval --example build_suite -- fixtures/learning/team.txt 3 fixtures/learning/team.jsonl`

No function shares half or more of its code sequences with one of practice, exam, tuning set or the first 30 bugs, also when names, types and numbers count as equal. Two of the 60, `calculator` and `duration_text`, are alike in form.

Each task becomes a small project with the mistake and **one** failing test. A task counts as repaired only if the hidden tests pass too.

## The rule

The team passes only if

1. every task was done by both sides,
2. it repairs at least 3 points more of all tasks than one worker, and
3. the lower end of the 95% interval of this gain is above 0.

The interval comes from drawing the 60 functions again at random 20,000 times, each with all its tasks and both results. Bugs in one function are not independent, so they are drawn together.

Everything else is a fail, and is published as a fail. An error, a crash of one side, a time-out, no answer, and using more than allowed all count as not repaired and stay in the total.

## One try

- A result counts only for exactly these worker versions, this way of working and these limits. The program checks this each time and counts again from the results of the single tasks.
- The comparison is made once for a crew. A finished one is not repeated. A stopped one continues with the next task; a task stopped in the middle is begun again by both sides, and the file says how often.
- The leading worker must be the one that would otherwise be used alone, chosen before the test.
- If the team fails and is changed afterwards, or if several crews are tried and one is picked, these tasks have been seen. The next decision then needs new ones.

## Running it

`langrad team compare WORKER --with SECOND --with THIRD --tasks fixtures/learning/team.jsonl --device gpu`

Nothing else should use the graphics card meanwhile. To stop: Ctrl-C or `langrad stop`. The same command continues.

## What a pass would not show

- The bugs are planted, small, and inside one function. It says nothing about large projects, where finding the place is the harder part.
- The gain may come from having several add-ons and not from having roles. The test does not tell these apart.
- A leading worker that is weaker than the others makes a team look better. The scores of all of them on the old exam belong next to the result.
- It can miss a real gain. By simulation, with changes both ways as on the old exam, a true gain of 5 points passes in 35 to 50 of 100 tests and one of 8 points in about 70. A fail does not prove that the team is no better.

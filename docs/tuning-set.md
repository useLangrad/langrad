# The tuning set: for choosing settings, and nothing else

Written 28 December 2026, before any model was asked these questions.

**Why:** [training made other answers worse](evidence/2026-12-28-other-skills.md), so gentler training has to be tried. Trying settings means comparing results many times. An exam used for that is no longer an exam: the best setting may simply be the one that suits its questions.

## The rule

- Settings (passes, learning rate, rank, choice of version and so on) are chosen **only** with the tuning set.
- The tuning set is never trained on.
- The exam and the 100 general questions are used once, after the settings are fixed and written down. They never decide a setting.
- A result on the tuning set is not evidence that training works. Whenever it is reported, it is called a tuning result.

The present exam has been used for a published result. By [its own rules](learning-test.md), changed settings need a new exam.

## What is in it

| | File | Size |
|---|---|---|
| Bugs | `fixtures/learning/tuning.jsonl`, made from `tuning.txt` | 78 bugs in 41 functions |
| General questions | `fixtures/other-skills-tuning.jsonl` | 40 |

37 functions have two bugs and 4 have one; every task has a single mistake. Two bugs in one function are not independent, so count functions as well as bugs.

## How it was made

**Bugs.** We wrote the functions and their checks by hand, on subjects found in neither practice nor exam. The program that made the other sets planted the mistakes:

`cargo run --release -p eval --example build_suite -- fixtures/learning/tuning.txt 2 fixtures/learning/tuning.jsonl`

It keeps a mistake only if the right version passes all checks and the wrong one compiles and fails. A test runs every task again in the sandbox.

**General questions.** The same six kinds as in the [other skills test](other-skills-test.md), scored the same way. `tools/check-tuning-questions.py` works out 29 of the 40 answers again by calculation, by running the code, or from the language data in Node. The other 11 were checked by hand: the facts and word forms in a dictionary, the rest by reading.

## How overlap is checked

Automatic tests fail if any of these is broken:

1. **Copies.** No tuning function shares half or more of its code sequences with a practice function, an exam function or one of the first 30 bugs. This is the check the exam already had.
2. **Groups.** The same comparison, but all names, types and numbers count as equal, so a renamed copy is still a copy. Functions that share half or more are in one group, also through others in between. No group may be in two sets.
3. **Questions.** No answer is accepted in both sets of questions, and no two questions share half or more of their rare words (those in at most two of the 140 questions).

## Practice and exam already share groups

The tuning set shares no group with either. Practice and exam share 11 groups, with 22 of the 60 exam functions in them:

| Exam | Practice functions in the same group |
|---|---|
| `retry_delay` | `factorial` |
| `triangular` | `fibonacci` |
| `bmi_band`, `score_winner` | `triangle_kind`, `age_group`, `battery_state` |
| `unique_count`, `take_while_sum`, `column_sum`, `consecutive_days`, `diagonal_check` | `count_positive`, `count_char`, `dot_product`, `perfect_square`, `partition_point`, `sum_until_negative`, `matrix_trace` |
| `luhn` | `zigzag_sum` |
| `cumulative_max` | `replace_negatives` |
| `windows_max`, `sum_strings` | `every_nth`, `interleave`, `remove_at`, `insert_sorted` |
| `moving_average` | `truncate_list` |
| `spiral_ring`, `quadrant`, `stock_reorder` | `shipping_cost`, `discount`, `login_allowed`, `sign`, `ticket_price`, `wrap_index`, `seats_left`, `last_digit_match`, `speed_fine` |
| `knight_move`, `version_newer`, `steps_grid` | `minutes_between`, `distance_squared`, `rectangle_fits` |
| `digital_root`, `harshad` | `power` |

Published results depend on both files, so they stay unchanged. The test lists these groups and fails if another one appears. Most are alike only in form, such as a loop that counts. The closest is `bmi_band`: the same chain of limits as `age_group` and `battery_state`.

The published gain does not come from these groups. On the 22 exam functions in them the untrained model fixed 15 bugs and the three trained versions 18, 19 and 17. On the other 38 it fixed 15, and they fixed 23, 26 and 29.

## What is weak about it

- It is small. A difference of a few bugs or questions between two settings may be luck.
- The functions are less common than those of the exam, because simple ones soon look like a practice function: we had to replace or rewrite 12 of our first 46 for that reason. Expect different scores; compare settings with each other, not with the exam.
- The mistakes are of the same kinds as in practice and exam. It says nothing about new kinds.
- Some mistakes are easy to see, such as a number changed by one.
- The groups compare form, not meaning. The same idea written in another way is not noticed by the program.
- With 40 general questions, one answer is 2.5 points. Small damage can stay hidden.

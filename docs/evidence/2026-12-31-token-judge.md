# Limits learned from keep and pass calls: a trial with pretended users

31 December 2026. Code: `crates/tokens/src/judge.rs`. Run it again: `cargo test -p tokens pretended_users -- --nocapture`. It gives the same numbers every time.

## The question

`langrad token learn` moves the seven limits of [the token rules](../tokens.md) to fit the user's keep and pass calls. Do the learned limits agree with the user more often than the starting limits, on tokens the user never called?

## The rule, written before the numbers below were read

Passed if, with 24 calls and with 48 calls, the user ends with limits that agree with them on more of 400 new tokens than the starting limits do, summed over 20 users. This holds for careful users and for users who make every tenth call against their own limits. 12 calls are reported and not judged.

"Ends with" means: the learned limits where the program offered them, and the starting limits where it did not, as it would be for a user who accepts every offer.

One thing was changed after a first run, and we say so: the first pretended tokens had all numbers spread evenly, so nearly every token broke some limit, and starting and learned limits both agreed with the users on 98% of them. That tested nothing. The tokens below have mostly small numbers and a few large ones, and the users keep 45% of them. The rule above was not changed.

## What was pretended

- **20 users.** Each has limits of their own: largest holder between 6 and 14%, ten largest 25 to 45%, first buyers 15 to 35%, holders at least 30 to 130. The other three limits are the starting ones.
- **Tokens** with invented numbers, not read from a chain.
- A careful user keeps a token exactly when it breaks none of their limits. A careless user makes every tenth call the other way.
- Everybody starts from Langrad's starting limits.

## Result: passed

| Calls against own limits | Calls | Starting limits agree | Limits after the lesson agree | Offered new limits | Users worse off than before |
|---|---|---|---|---|---|
| none | 12 | 76.7% | 84.1% | 11 of 20 | 0 |
| none | 24 | 77.2% | **91.4%** | 20 of 20 | 0 |
| none | 48 | 77.1% | **95.2%** | 20 of 20 | 0 |
| every tenth | 12 | 76.7% | 80.4% | 11 of 20 | 3 |
| every tenth | 24 | 77.2% | **86.2%** | 15 of 20 | 1 |
| every tenth | 48 | 77.1% | **88.8%** | 19 of 20 | 0 |

## What this does not show

- **No real person and no real token took part.** The users here decide by limits of exactly the kind the program learns, which is the easiest case for it. A person who decides by the name, the picture or the price will be matched worse, and we do not know how much.
- **The test before an offer does not always protect.** With careless calls, 3 of 20 users after 12 calls and 1 of 20 after 24 calls ended with limits that agreed with them less than the starting limits. `langrad token learn --undo` goes back.
- **It says nothing about money.** Agreeing with a user is not the same as the token doing well. Nothing here was compared with how tokens did later.
- With 12 calls, 9 of 20 users were offered nothing, because the learned limits did no better on the calls they had not seen.

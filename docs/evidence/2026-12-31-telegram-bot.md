# The Telegram bot (Part C): what was tested, and how

31 December 2026, branch `telegram-bot`. Everything here was run on the developer's computer. The bot that is live was not touched, nothing was deployed, and Telegram was never called: in every test Telegram is a pretended one. The chain is a pretended one too, except in the comparison of the token check, which reads the real public service of Robinhood Chain.

## The six lines of "Finished when"

| Line | Result | How it was tested |
|---|---|---|
| `/check` gives the same numbers as our existing check for 10 tokens at the same block | passed for the 10 tokens that can be added up (29 to 280 transfers each); 2 more are refused by both checks with the same words. Not tested on a token with thousands of transfers | `node apps/telegram/tools/compare.mjs 150016550`: the program (`langrad token check --block N --json`, built from this branch) and the bot's check against the real chain service, every field side by side: [the table](2026-12-31-telegram-check-table.md). 830 fields, 0 different |
| A test transfer creates exactly one alert, also after a restart | passed, with pretended Telegram and chain | `npm test` (tests/watch.test.mjs), and a run in Cloudflare's real runtime on this computer (`node tools/local/run.mjs`, output below). Not tested against real Telegram or the real chain |
| A person who is not an admin cannot teach, forget or watch in a group | passed | `npm test`: "somebody who is not an admin cannot teach, forget, watch or unwatch in a group". After each try the whole storage is compared with before |
| Hostile token names, very long messages, repeated updates and a wrong secret are all handled in tests | passed | `npm test` (tests/bot.test.mjs), and for names inside alerts tests/watch.test.mjs |
| `/delete` leaves nothing behind (storage before and after) | passed | `node tools/delete-proof.mjs` (output below) and `npm test` |
| It ran for 24 hours in one private test group | **not tested** | It needs the owner's group. What he does and what is recorded is at the end of this page |

## How one transfer becomes exactly one alert

It follows `crates/chain`.

- Once a minute everything after the last **final** block is read again, for all watched addresses together. The last final block that was read is stored (`scan`), so a restart continues there.
- An event is stored under a key made of the watched address, the transaction, what happened, the token, the other address, the amount and a count: not the block, because a transaction can move to another block and is still the same one. Reading it again changes nothing.
- An alert is one stored row: that key, the chat, and whether it tells the event or takes it back. It is written in the same step as the event, before anything is sent.
- Before Telegram is asked, the row is marked "sending", in one step with choosing it. A second run at the same moment cannot choose it again.
- When Telegram says yes, the row becomes "sent". When Telegram says no (it answered with an error, or said "too many requests"), it is sure that nothing arrived, and the row waits for the next minute, three times at most.
- **When there is no answer at all** (the connection broke, or the Worker stopped between asking and hearing), nobody can know whether the message arrived. Then the row stays "sending" and is **not sent again**. So in that one case the bot errs on the side of a **missed alert, never a double one**. This is the owner's decision to keep or to turn round.
- An event in a block that is not final is told with "Not final yet". If its block is final and the event is not in the chain, everybody who was told gets one "Taken back" message. Who was not told yet is never told.
- A transfer of nothing (a common trick to put a strange address into a history) is not told. One message lists 5 events of a chat and counts the rest. A second permission for the same spender is not told again, unless it is for everything. Nothing is a link.

## The comparison of the token check, and what it found

[The table](2026-12-31-telegram-check-table.md) holds every field of 12 real tokens at block 150,016,550: GRAD, the two tokens that `site/try/chain.js` names (PONS and WETH), and the 9 launches of the two days before that moved the most. In the last run all fields are the same.

The first run was not clean. It found two real differences, which are fixed in the bot's check, each with a test:

1. For a token whose only holders are the pool or the launchpad, the program writes the sum of the ten largest holders as `-0.0%`, because Rust adds up from minus zero. The bot's check wrote `0.0%`. It now gives the same `-0.0%` in its data, and the message in Telegram shows it as `0.0%`. **The `-0.0%` is a small mistake of the program itself** (crates/tokens/src/rules.rs), which I did not change, because it is not part of this work.
2. A token with too many transfers was refused with "200,000" in the bot and "200000" in the program. Now both say the same.

Also seen: from this computer one check takes 8 to 10 seconds even for a small token, in the program and in the bot alike, because both read the whole chain in stretches of 10 million blocks. PONS and WETH need a minute or more before they are refused. In Telegram the bot gives up after 20 seconds and says so.

## The watching, once against the real chain

The watch code was run once on this computer against the real public chain service, reading only, with two busy addresses (the pool of Pons and the GRAD contract) and no Telegram. The service took every question: the final block lay about 8,900 blocks behind the newest (about 16 minutes), the two searches for all addresses together were answered, and 384 real transfers of 300 blocks were read and worded correctly, with "Not final yet". This shows that the questions fit the real service. It is not the 24-hour run.

## The tests

`cd apps/telegram && npm test`

```
> test
> node --test tests/*.test.mjs

✔ without the right secret nothing is read (29.705584ms)
✔ an update is handled once, and nonsense is answered without harm (6.033625ms)
✔ start, help and privacy say what is true (2.786458ms)
✔ a command for another bot, or an unknown one in a group, gets no answer (2.804666ms)
✔ a token is checked: numbers of the chain, block, time, and the last line (38.172125ms)
✔ what could not be read is called not known, never a number (2.326084ms)
✔ token names written by strangers come out harmless (13.032583ms)
✔ only admins save and erase answers, and everybody can ask (9.807208ms)
✔ one group never sees what another one saved (1.3375ms)
✔ limits: lessons, their length, questions in an hour, checks of a person (11.242792ms)
✔ a very long message is cut into parts that fit, and a very long one coming in does no harm (4.109667ms)
✔ delete leaves nothing behind (3.094459ms)
✔ a pasted private key or recovery phrase is not saved, logged, sent on or repeated (8.391167ms)
✔ sending keeps Telegram's limits and waits as long as Telegram says (1.407292ms)
✔ a question is looked up by its words, and a weak likeness is no answer (0.11325ms)
✔ adds up a token (2.968791ms)
✔ a token that is still sold by the launchpad (0.757209ms)
✔ an older block gives the older picture (0.518708ms)
✔ what breaks a limit is named (0.3765ms)
✔ strange contracts (0.81725ms)
✔ numbers are rounded as the Rust check rounds them (0.111542ms)
✔ tickers keep plain letters only, and names come out as their bytes say (0.554583ms)
✔ a busy chain service is asked again, and a refusal is not (21.050542ms)
✔ watch, list and unwatch, with the limit of a person (50.189417ms)
✔ somebody who is not an admin cannot teach, forget, watch or unwatch in a group (5.74325ms)
✔ a transfer makes exactly one alert: after more looks, a restart and its block becoming final (23.544041ms)
✔ the clock stood still, or the chain service failed: nothing is missed and nothing comes twice (2.673792ms)
✔ a block that is replaced: an event that moves is told once, one that is gone is taken back once (6.061375ms)
✔ when Telegram fails in the middle: a sure refusal is tried again, an unsure end is not (7.807833ms)
✔ many chats watch one wallet: each is told once, at Telegram's pace, and the chain is asked no more often (20.005792ms)
✔ tricks with tokens: nothing for a transfer of nothing, many at once are counted, names are cleaned, nothing is a link (1.752625ms)
✔ permissions and contracts (1.795375ms)
✔ delete also takes the chat out of what all chats share (3.434125ms)
ℹ tests 33
ℹ suites 0
ℹ pass 33
ℹ fail 0
ℹ cancelled 0
ℹ skipped 0
ℹ todo 0
ℹ duration_ms 202.668
```

`apps/answers`, to show that nothing else broke: `npm test` there gives 80 tests, 80 pass. `npx cf build` in `apps/telegram` builds the Worker.

## One transfer, one alert, in the real runtime

`node apps/telegram/tools/local/run.mjs` starts the Worker in Cloudflare's own runtime on this computer (`cf dev`), with its real Durable Objects and its real clock handler. Only the addresses of Telegram and of the chain are pretended ones at 127.0.0.1. "clock" is one run of the every-minute handler.

```
the Worker runs in the real runtime at http://localhost:5173
wrong secret: 403
/watch 0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa savings -> 200 | Watching <code>savings</code> <code>0xaaaaaaaaaaaaaaaaaaaaaa
clock -> ok | alerts so far: 0
a transfer of 123.45 CAT to the watched wallet is put into block 1540
clock -> ok | alerts so far: 1
clock -> ok | alerts so far: 1
the alert:
    Watched: <code>savings</code> <code>0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</code>
    - In: 123.45 <code>CAT</code> (contract <code>0xcccccccccccccccccccccccccccccccccccccccc</code>) from <code>0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</code>. Block 1,540, transaction <code>0x0000000000000000000000000000000000000000000000000000000000000001</code>. Not final yet.
    
    Anybody can make a token with any name and send it to any address. Compare the address of the contract.
    Facts from the chain. Not advice.
the Worker is stopped and started again
/list after the restart -> 200 | Watched in this chat: 1. <code>savings</code> <code>0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</code>
clock -> ok | alerts so far: 1
the block is final now
clock -> ok | alerts so far: 1
one update sent twice -> 200 200 | answers to it: 1
/delete yes -> 200 | Everything stored for this chat is erased.
another transfer after the delete; clock -> ok | alerts so far: 1
RESULT: exactly one alert
```

## `/delete yes`: the storage before and after

`node apps/telegram/tools/delete-proof.mjs`. The storage code is the real one on SQLite; Telegram and the chain are pretended.

```
BEFORE /delete yes (2 saved answers, 1 question asked, 2 watched addresses, 2 alerts sent; another group watches one of the addresses too)
  storage of the group -1001:
    lessons   2 rows
    used      1 rows
    admins    1 rows
  what all chats share:
    seen      6 rows, 0 of them name this group
    checks    0 rows, 0 of them name this group
    watches   3 rows, 2 of them name this group
    scan      1 rows, 0 of them name this group
    events    2 rows, 0 of them name this group
    alerts    3 rows, 2 of them name this group
    tokens    1 rows, 0 of them name this group

the admin sends /delete yes, and the bot answers: Everything stored for this chat is erased.

AFTER /delete yes
  storage of the group -1001: no tables, nothing
  what all chats share:
    seen      7 rows, 0 of them name this group
    checks    0 rows, 0 of them name this group
    watches   1 rows, 0 of them name this group
    scan      1 rows, 0 of them name this group
    events    1 rows, 0 of them name this group
    alerts    1 rows, 0 of them name this group
    tokens    1 rows, 0 of them name this group

rows or tables that still name the group, outside the numbers of handled updates: 0
(the table seen holds only the numbers Telegram gives its updates, for one day; it never holds a chat)
```

The same deletion ran in the real runtime above ("/delete yes", and no alert for the transfer after it).

## What one day costs: one group with 10 watched addresses

**This is a calculation from the design and from Cloudflare's published prices, not a measurement.** Prices as read on 31 December 2026 from developers.cloudflare.com (Workers pricing, changed 21 December; Durable Objects pricing, changed 30 December; limits, changed 22 December).

What the design does in a day:

| What | How it is counted | A day |
|---|---|---|
| Runs of the clock | one a minute | 1,440 |
| Requests to the Worker | 1,440 runs, plus about 50 commands of the group (an assumption) | about 1,500 |
| Requests to the Durable Objects (each call is billed as one) | a quiet run makes 5 (anything watched, start, save, settle, claim); a command about 5; an alert about 6 more, with 20 alerts a day assumed | about 7,600 |
| Questions to the chain service | a run asks 4 times (newest block, final block, and two searches that hold all 10 addresses), one more for each watched contract; a /check about 15 to 30 | about 5,800 plus checks |
| Rows written | about 2 a quiet run, about 10 an alert, about 3 a command | about 3,300 |
| Rows read | about 100 a run (an estimate; SQLite also counts rows it passes over) | about 150,000 |
| Time the shared object is awake | between 5 seconds a run (assumed) and the whole day, at 128 MB | 900 to 10,800 GB-s |
| Stored | a few rows for each chat, events for 2 days | far below 1 MB |

The run of the clock asks for all watched addresses together. Up to 100 different addresses over all chats, it costs the same as for one; each further 100 add two questions to the chain a minute. More groups add only their commands and alerts.

Against the prices:

| | Included | This design, a day | A month (30 days) | Cost beyond what is included |
|---|---|---|---|---|
| Workers Paid: requests | 10 million a month, then $0.30 a million | 1,500 | 45,000 | $0 |
| Workers Paid: CPU | 30 million ms a month, then $0.02 a million ms | not measured | not measured | see below |
| Durable Objects: requests | 1 million a month, then $0.15 a million | 7,600 | 228,000 | $0 |
| Durable Objects: awake time | 400,000 GB-s a month, then $12.50 a million GB-s | 900 to 10,800 | 27,000 to 324,000 | $0 |
| Durable Objects: rows written | 50 million a month, then $1.00 a million | 3,300 | 99,000 | $0 |
| Durable Objects: rows read | 25 billion a month, then $0.001 a million | 150,000 | 4.5 million | $0 |
| Durable Objects: stored | 5 GB, then $0.20 a GB-month | below 1 MB | below 1 MB | $0 |

- **On the Workers Paid plan** ($5 a month for the whole account, which is paid once for all Workers of the account): this group adds **$0 a day**, as long as the account's other Workers leave that much of the included amounts free. If nothing were left, the same use would cost about $0.04 a month for the Durable Object requests and at most about $4 a month for awake time in the worst case that the shared object never sleeps.
- **On the Free plan**: the counts above are inside the daily limits (100,000 requests, 100,000 Durable Object requests, 13,000 GB-s, 100,000 rows written, 5 million rows read). But the Free plan allows 10 ms of CPU time for each run and each request, and 50 questions to other services. Adding up a token with thousands of transfers may need more than 10 ms. **This was not measured**, so I do not claim that the Free plan is enough.
- CPU time was not measured at all. The 24-hour run is where it is read from Cloudflare's own numbers.
- Telegram and the public chain service cost nothing. The chain service limits how often it is asked; it is not known how many questions a minute it allows.

## The 24-hour run: not tested yet

What the owner does, after this branch is deployed:

1. Make a private group, add @LangradBot as an ordinary member, and leave privacy mode on.
2. As an admin of the group: `/teach test question | test answer`, then `/watch 0x… test` with a wallet of his own. In a private chat with the bot: `/watch` the same wallet.
3. At three times he writes down (start, after about 12 hours, after about 23 hours): send a small amount of a token to the wallet, and send one away. Once: give a permission to spend. He keeps the transaction number and the time of each.
4. Once, from an account that is not an admin: `/teach`, `/forget 1`, `/watch`, `/unwatch 1`.
5. After 24 hours: `/list`, `/lessons`, then `/delete yes`.

What is recorded:

- For each of his transactions: did the group and the private chat each get an alert, how many, how many minutes later, and was it marked "Not final yet".
- Alerts that belong to none of his transactions.
- From Cloudflare's log of the Worker: how often the lines "the chain was not read", "an alert was not sent" and "an update was not handled" appear.
- From Cloudflare's numbers for the day: requests, CPU time for a run and for a `/check`, Durable Object requests, rows read and written, and awake time. These replace the calculation above with measurements.

## Limits

- Nothing here ran against the real Telegram. The watching ran against a pretended chain only.
- A new contract code is seen only through the usual events (Upgraded, a new owner or administrator, paused). ETH that moves, and tokens in the ERC-1155 form, are not seen.
- What happened before an address was watched, and in the minute before the first look after `/watch`, is not told.
- The bot cannot know what a token is worth, so a worthless token sent to a watched wallet is told like any other, without a link and with the address of its contract.
- If Telegram does not answer at all, that alert can be lost (see above).
- `/check` gives up after 20 seconds; the comparison shows what a check takes from this computer.

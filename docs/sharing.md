# Sharing a worker through a link

Other people can talk to a worker in their browser while it runs on your computer. They need no account and install nothing.

```
langrad share developer                    # prints a link; press Enter to end it
langrad share developer --name "Rust helper" --by Mira --hello "Ask me about Rust."
langrad share developer --public           # also in the list for everybody
langrad share developer --new-link         # the old link never works again
```

In the window, open **Share**: choose the worker, look at what visitors will see, and press Share it now. It ends with Stop sharing, or when you close Langrad. The window shares one worker at a time, through the usual relays.

Visitors open the link, or use the terminal:

```
langrad network                            # who shares with everybody right now
langrad talk https://langrad.com/talk/#…
```

It answers only while `langrad share` runs or the window is open. It gives 60 answers an hour at most, for all visitors together (`--most`), one after the other.

## What visitors can reach

Words from the model and what the worker learned, and nothing else: no notes, saved chats, files, projects or actions. Still, a worker can repeat what is in your corrections, and visitors can get the text of `--about` out of it. Do not share a worker whose corrections hold something private.

## Who can read what

Messages are sealed between the visitor and your computer and pass through public [Nostr](https://nostr.com) relays. Langrad has no server for this, unless you turn on questions while your computer is off (below).

| | Sees |
|---|---|
| You, who share it | Every question |
| Relays | Both public keys (that of a visitor is new for each visit), times, sizes and internet addresses, but not the words |
| Everybody, with `--public` | Name, first words, model, and that it is there |

The secret behind the link is in `~/.langrad/workers/NAME/share.key`. To use other relays, add `--relay wss://…`.

## While your computer is off

Without anything more, a visitor who comes while your computer is off reads that the worker is not there. With `--away` (in the window: "Take questions also while this computer is off") the visitor can do two things instead.

- **Leave the question.** It is sealed in the browser for your worker, as every message is, and waits at the away desk, a small server of Langrad at `langrad.com/api/away`. The next time you share the worker with `--away`, it answers what waits, one question after the other and within the same answers in an hour, and puts each answer at the desk, sealed for that visitor. The visitor opens the page again in the same browser and reads it. The worker itself wrote that answer; nothing stands in for it.
- **Get a quick answer too**, if they choose it. That one comes at once from the general AI of the website (the one behind "Try it"). The page says in each such answer that it is not your worker and has not learned what your worker learned. That question is read by Langrad's server, and the page says so.

| The away desk | |
|---|---|
| Sees | Both public keys, times and sizes, as a relay does, and the name, first words and model of the worker. Not the words of a question or an answer |
| Keeps | A message for a day at most, and it is erased as soon as the receiver read it. The card of the worker for 30 days after you last shared it |
| Takes | Only messages signed by their writer, to or from a worker that stands there. 40 messages wait for one receiver at most, 5 from one writer |

Sharing once without `--away`, or with `--new-link`, takes the worker off the desk together with all that waits for it. A visitor's key for a left question stays in their browser until the answer was read, so the desk can tell that two questions came from the same browser. The desk can keep a question back or lose it, but it cannot read it, change it or answer in the name of your worker.

To try it on your own computer: `tools/talk.sh /tmp/talk && node tools/try-away.mjs /tmp/talk`.

## The public list

Anybody can put a worker there, and nobody checks the names or the answers. Entries with links, or that call themselves Langrad, are not shown. An entry disappears about two and a half minutes after its computer is gone. In the page each visitor can hide entries, and `apps/talk/page/hidden.json` takes entries away for everybody on our page. Other pages and `langrad network` do not use that file.

## Limits

- The relays belong to others. They can be slow, refuse messages or end; several are used at the same time.
- If somebody gets the secret key later, they can read old messages that a relay kept against our request.
- Somebody who records the messages today could read them with a large quantum computer, if one is ever built.

The page is built with `tools/talk.sh FOLDER`.

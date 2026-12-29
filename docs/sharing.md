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

Messages are sealed between the visitor and your computer and pass through public [Nostr](https://nostr.com) relays. Langrad has no server for this.

| | Sees |
|---|---|
| You, who share it | Every question |
| Relays | Both public keys (that of a visitor is new for each visit), times, sizes and internet addresses, but not the words |
| Everybody, with `--public` | Name, first words, model, and that it is there |

The secret behind the link is in `~/.langrad/workers/NAME/share.key`. To use other relays, add `--relay wss://…`.

## The public list

Anybody can put a worker there, and nobody checks the names or the answers. Entries with links, or that call themselves Langrad, are not shown. An entry disappears about two and a half minutes after its computer is gone. In the page each visitor can hide entries, and `apps/talk/page/hidden.json` takes entries away for everybody on our page. Other pages and `langrad network` do not use that file.

## Limits

- The relays belong to others. They can be slow, refuse messages or end; several are used at the same time.
- If somebody gets the secret key later, they can read old messages that a relay kept against our request.
- Somebody who records the messages today could read them with a large quantum computer, if one is ever built.

The page is built with `tools/talk.sh FOLDER`.

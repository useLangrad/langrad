# Watching public addresses

Langrad can watch public addresses on Robinhood Chain and tell you when something happens. **It only looks.** It has no way to send a transaction, and it refuses private keys and recovery phrases without saving or repeating them.

In the window: **Crypto watch**. In the terminal:

```
langrad watch add 0x… --name savings --eth 0.1
langrad watch run            # looks every minute until Ctrl-C
langrad watch check          # looks once
langrad watch events --all
langrad watch limit 1 0x… 500   # one token only from 500 on
langrad watch remove 1
```

## What it tells

- Tokens and unique items received or sent.
- Permission given to another address to spend tokens, and permission to spend everything.
- New transactions sent by the address, and ETH that changed by more than the amount you chose.
- A contract with new code, a new owner or administrator, or that was paused; a plain wallet that suddenly has code.

Each event is told once. The newest blocks can still change, so an event is marked "not final yet" until its block is final, usually 15 to 30 minutes on this chain. If it is missing from the final chain, you are told that it was taken back.

## Privacy

The list and everything found stay in `~/.langrad/watch.db`, readable only by you. The chain service sees the addresses and your internet address. By default this is the public service of the chain, which limits how often one can ask. To use your own:

```
langrad watch service        # then paste its https address
```

It is read from the keyboard and not from the command, because it can hold a key.

## Limits

- It looks only while Langrad is open or `langrad watch run` is running. The next look catches up on tokens, permissions and contracts. For ETH it sees only the difference between two looks.
- What happened before you added an address is not looked up.
- Anyone can make a token with any name, and send it to you or pretend that you sent it. Compare the address of its contract.
- Transfers of tokens in the ERC-1155 form are not seen.
- It gives no advice about buying or selling, and shows no prices.

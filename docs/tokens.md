# Looking into tokens, and launching a coin

The window has a page **Tokens** for all of this. Below are the commands.

## Look into a token

```
langrad token new --hours 1                # launched on Pons a short time ago
langrad token check 0x…                    # who holds it, who launched it
langrad token check 0x… --block 148900000  # as it was at that block
langrad token rules largest=8 holders=50   # your own limits
```

`check` reads every transfer of a token on Robinhood Chain and adds them up on your computer. It then compares the result with your rules:

| Rule | Starts at |
|---|---|
| `largest`: largest holder | 5% |
| `ten`: ten largest holders | 25% |
| `creator`: held by its creator | 5% |
| `group`: wallets that sent the token to each other | 10% |
| `early`: still held by those who got it in the first 12 seconds or so | 15% |
| `holders`: number of holders | at least 100 |
| `launches`: other tokens of the creator in about 13 days | at most 3 |

It also says whether the contract has an owner, whether its code can be changed in the usual way, whether more tokens were made later, and whether the pool can be emptied.

**It gives no advice.** The starting limits are our guess and were not tested against how tokens did later. A token that breaks no rule can still lose all its value. One person can use many wallets that never touch each other, and then this does not see that they belong together.

More limits: only Robinhood Chain; tokens with more than 200,000 transfers are refused; the creator is known only for tokens launched directly through [Pons](https://ponsfamily.com), and whether the pool can be emptied only for its older kind of launch. The chain service sees which token you ask about.

## Launch a coin

Launching goes through Pons, which sends the transaction and pays for it. You need an account there and its key; Langrad never asks for the key of a wallet.

```
langrad token key                          # paste the key from ponsfamily.com/profile/api-keys
langrad draw "a cat asleep on the moon" --out cat.png
langrad token launch --idea "a cat that works at night" --image cat.png --rehearse
langrad token launch --name "Night Cat" --symbol NCAT --image cat.png
```

With `--idea` a model on your computer finds the name and the ticker. `--rehearse` lets Pons check everything and launches nothing. Without it you see all details and must type the ticker. That yes counts for exactly this coin and is written into `langrad activity`. The window always lets Pons check first, and then asks for the ticker too. If the connection breaks, run the same command again: it asks about the same launch and does not make a second coin.

**A launch is real, public and cannot be taken back.** Read the terms of Pons, and find out whether the law where you live allows it. We wrote this from the documentation of Pons and tested it against a pretended service; we have not launched a real coin with it.

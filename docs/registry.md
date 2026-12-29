# The public registry of workers

You trained a worker and want to give it to others. The registry lets them see who made it and whether the file they got is one of your versions. It is a contract on Robinhood Chain without an owner and without money.

```
langrad registry use 0x…                      # choose the contract, once
langrad registry add dev                      # register the version in use
langrad registry show dev                     # which versions are registered
langrad registry revoke dev 1                 # say that version 1 should not be used any more
langrad registry check 12 worker.safetensors --model qwen3-1.7b
```

`add` and `revoke` open a page in your browser, where you sign with your own wallet. Langrad never asks for the key of a wallet and cannot send anything itself. The entry moves no money and costs only gas. Is your wallet somewhere else? `--print` shows the entry; afterwards `langrad registry link dev 12` connects your worker with its number.

`use` accepts only a contract with exactly the code that Langrad knows, so a wrong address does nothing.

In the window it is on the page Workers, under *Public registry*. Nothing is asked from the chain before you open it there.

## What everybody can see

- the address of your wallet, the time, and how many versions you registered
- a fingerprint of each version, from its file and the name of its model

The worker, its name and what it learned stay on your computer. **An entry is public for ever.** Use a wallet that you do not mind being connected with your workers.

## What it does not prove

- It says who registered a file first in this entry, not who made it. Anybody can register a file they were given, under their own number. So ask the creator for their number.
- It says nothing about whether a worker is good or safe.
- The contract was not checked by independent auditors.

Tried on a local copy of the chain and with a pretended wallet; no worker was registered on the real chain when this was written.

# Teaching on a rented graphics card

If your computer is slow, a worker can learn on a graphics card that you rent by the hour. The card belongs to [Runpod](https://www.runpod.io). You use your own key there and pay Runpod directly; Langrad takes nothing.

**Not yet tried on a real rented machine.** The whole way was tested on one computer with a stand-in for Runpod. The engine itself ran and trained on a rented card before ([28 December 2026](evidence/2026-12-28-cloud-check.md)).

## How to

1. Make an account at Runpod, put some money on it, and make a key that may read and write pods.
2. In the window: **Workers**, your worker, **Teach it on a rented graphics card**. Or in the terminal:

```
langrad gpu connect                     # paste the key; it stays on this computer
langrad gpu list --worker desk          # cards that are free now and large enough
langrad gpu teach desk --minutes 60     # shows the most it can cost, and asks
langrad keep desk 1
```

If you close the program, the machine goes on. `langrad gpu continue` fetches the result, `langrad gpu stop` ends the machine.

## What it costs

You see the price of an hour and the most it can cost before you agree. The machine ends when the work is done, when your minutes are over, when you stop it, or when something goes wrong. If it cannot do that itself, Runpod stops it five minutes later. Should Langrad fail to end it, it says so and names the page where you can.

The minutes include starting the machine. If they are over before the work is done, what was learned until then is lost.

## What leaves your computer

- The questions and right answers this worker may learn from, and what it learned before.
- The model, if others cannot download the same one. A public model is fetched by the machine itself.
- Not your chats, notes, files, other workers, or the key.

It travels encrypted to Runpod, whose machine works on it unencrypted. The machine takes orders only with a secret made for it alone. Everything on it is erased when it ends. Do not send what Runpod must never see.

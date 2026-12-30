# Paid tasks: langrad.com/earn

People write 20 examples for a task on langrad.com/earn/, without any account.
A person of ours reads each work. Approved work is paid in USDC through a pool
on vAPI Network (Base). Langrad holds no money, no wallet and no key: vAPI's
contract holds the budget, and our human developer presses "Pay claim" there.

| Part | Where |
|---|---|
| The pages | `site/earn/` (task list and workshop, `ticket/`) |
| The rules of the form, shared by page and server | `site/earn/check.js` |
| The server, a Worker of its own (`langrad-earn`) | `apps/earn/` |
| Everything a human sets | `apps/earn/src/settings.js` |
| The review page, served by the server | `apps/earn/review/`, at langrad.com/earn-review/ |
| Tests of the server | `cd apps/earn && npm ci && npm test` |
| The whole path in Chrome, everything outside pretended | `node tools/try-earn.mjs [folder for pictures]` |

The page is not in any menu, and asks search engines not to list it.

## What is kept

One Durable Object with SQLite keeps: each sent work (task, examples, note,
version of the permission, times, state), only the SHA-256 digest of its ticket
code, the invite codes of each pool, and for one hour a salted mark of the
sender's network address, to limit repeated sending. No name, email address,
wallet or network address is kept.

- A work that is rejected, or not corrected within two days, loses its
  examples and its note at once.
- Thirty days after its end a ticket is erased: a work that was not approved
  goes completely; of an approved one only the examples, the task and the
  version of the permission stay, and no ticket or code leads to them.
  "Its end" is the answer for a work that was not approved, the payment for a
  paid one, and the last day the pool pays for one that was never collected.
- This runs with every request and once a day by a timer.

## The states of a work

| State | Holds a place | What follows |
|---|---|---|
| waiting | yes | approve, reject, or ask to correct (once) |
| correct | yes | the person corrects within two days, or it expires |
| approved | yes | the person collects on vAPI; we mark it as paid |
| paid | yes | – |
| rejected | no | erased after 30 days |
| expired | no | erased after 30 days |

## Setting it up (human developer)

Do these in order. None needs Claude to see a secret.

1. **Turnstile.** In the Cloudflare dashboard, Turnstile, add a widget for
   `langrad.com` (mode Managed). Put its *site key* into `TURNSTILE_SITE` in
   `apps/earn/src/settings.js`. Keep its *secret key* for step 4.
2. **Access.** In Zero Trust, Access, Applications, add a self-hosted
   application for `langrad.com/earn-review` (all paths below it), and one for
   `www.langrad.com/earn-review`, or include both in one. Policy: Allow, with
   only your own email address. Put the team domain
   (`name.cloudflareaccess.com`) and the Application Audience (AUD) tag into
   `ACCESS` in `settings.js`. While one of them is empty, the review page
   refuses everybody.
3. **Deploy the server.** From `apps/earn`: `npm ci && cf deploy`.
   Check before that the branch holds what is live (see the notes on deploys).
4. **The secret.** `tools/earn-keys.sh secret` asks for the secret key
   without showing it and stores it at Cloudflare. (`tools/earn-keys.sh`
   without a word asks for the three public values of steps 1 and 2.)
   Without it nobody can send. If sending says "the check that you are a
   person did not pass" after a later deploy, set it again.
5. **Deploy the pages.** `cf deploy site` from the repository root, from a
   branch that holds what is live plus `site/earn/`.
6. **Test the lock.** Open langrad.com/earn-review/ in a private window. You
   must be asked to sign in, and with another email you must not get in. Then
   open it signed in: it shows the task as "closed in our settings".
7. **The pools.** Each task has a pool of its own. Make and fund it on vAPI
   as `dev-vapi-setup-simple.md` says. Put its ID into `pool` of the task, set
   `places` to the number of rewards, set `open: true`, and deploy the server
   again (step 3). For the trial, open one task only, with 2 places.
8. **The invite codes.** Make them on the pool's page on vAPI and paste them
   into the field of the task on the review page. Never into a chat or a file.

## Every day while a task is open

1. Open the review page. Read each waiting work; the warnings decide nothing.
2. **Approve**, **Ask to correct** or **Reject**, within 3 days. Approving
   asks vAPI at that moment and refuses when the pool could not pay. Ask to
   correct is for something small: the person reads your text, can change the
   examples once, and has two days. Reject needs a polite reason.
3. On vAPI, open the claim. Its note must hold the approval number that the
   review page shows for an approved work. If it matches: **Pay claim**.
4. Paste the link of the payment (basescan.org) into **Mark as paid**.

Pay everybody you approved. Never close a pool while an approved person waits.

## Turning a task off

Set `open: false` and deploy the server: no new work is taken. Finish reading,
pay the approved ones, wait until they collected or the deadline passed, and
only then close the pool on vAPI.

## Texts for the privacy and terms pages

These are drafts. They are **not on the site**: they go there only after a yes.

### Privacy page, a new part "Paid tasks" under "The website"

> When you write examples for a paid task on langrad.com/earn, they stay in
> your browser until you press “Send to Langrad”. Then your examples and your
> short note go to our server at Cloudflare. A person of ours reads them. If
> they are approved, we use them to teach our models, and they can become part
> of a model or a set of examples that we publish.
>
> We ask for no name, no email address and no wallet. To limit repeated
> sending, we turn your internet address and the hour into a shortened code,
> mixed with a secret of our server. We do not save the address itself, and
> the codes of an hour are erased in the next. When you send, a check by
> Cloudflare (Turnstile) looks whether you are a person; for this Cloudflare
> sees your internet address and details of your browser.
>
> You get a private link, your ticket. We keep only a digest of its code, from
> which the link cannot be made again, so we cannot send it to you a second
> time. Your browser remembers what you write and your tickets until you
> erase its data for this site.
>
> If your work is not approved, or not corrected in time, your examples and
> your note are erased at once. A ticket is erased 30 days after its work is
> finished. Approved examples are kept after that, with nothing that leads
> back to a ticket.
>
> The reward is paid by vAPI Network, a separate service, on the public
> blockchain Base. To collect it you sign in there under vAPI's own terms and
> privacy policy. Our server never gets your vAPI account or your wallet. The
> person of ours who releases your reward sees on vAPI which account claims
> it, and the payment and the wallet that received it are public on the chain
> and cannot be erased.

Further changes on that page:

- "In short": after "We do not sell data, show ads or train on your messages."
  add "The one exception: examples that you send us yourself for a paid task,
  with your permission."
- "Who helps us run this": add Cloudflare Turnstile (the check that somebody
  is a person) and vAPI Network (holds and pays the rewards).
- "Teach an AI" says today that what you write "is gone when you close the
  page". The Teach page itself says it stays in the browser until "Forget
  everything", and that is what happens. This is wrong today, apart from Earn.

### Terms page, a new section "Paid tasks"

> On langrad.com/earn we offer rewards for examples that teach our models.
> The rules of a task are on its page and do not change after it opened. You
> can take part if you are 18 or older and it is allowed where you live.
>
> The examples you send must be your own work. With the box that you tick you
> allow Langrad to use, change and publish them to teach its models, also
> after the task ends and without further payment. Otherwise they stay yours.
> Work that is not approved is erased and not used.
>
> A person of ours decides whether a work meets the written rules, and
> answers within 3 days. Everybody whose work meets them is paid, as long as
> the task has places. A place is held for you from the moment you send. One
> person can do each task once.
>
> The reward is paid in USDC through vAPI Network, a separate service that is
> not a partner of Langrad. The money of a task is locked in a contract there
> before the task opens. To collect, you need an account there that vAPI has
> confirmed; we cannot open one for you, and we cannot pay in another way. If
> you do not collect before the last day shown on your ticket, the reward can
> no longer be paid. Taxes on a reward are yours.
>
> We can stop taking new work for a task at any time. Work that was approved
> before is still paid.

Three points in these drafts are decisions, not facts: the age of 18, that
the permission stays when the task ends, and that there is no other way to be
paid than vAPI.

## After payment: teaching and measuring

The rules are in [earn-test.md](earn-test.md), fixed before any result. In short:

1. Download `approved.jsonl` from the review page. Examples that ask one of
   our 150 test questions are already left out.
2. Let the untrained model answer `fixtures/earn/held-out.jsonl` and the 100
   general questions, before any teaching.
3. Teach three runs with the settings written in the rules, and let each
   answer the same questions.
4. Score with `tools/earn-test.py UNTRAINED.jsonl TRAINED-1.jsonl …` and, for
   the general questions, `tools/other-skills.py`.
5. Publish the result, also if it is not better.

Steps 2 to 5 have not been run.

## Not built yet

A way for a person to take back a sent work themselves; messages about new
tasks; more tasks and larger pools.

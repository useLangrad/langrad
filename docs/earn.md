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
version of the permission, time, state), only the SHA-256 digest of its ticket
code, the invite codes of each pool, and for one hour a salted mark of the
sender's network address, to limit repeated sending. No name, email address,
wallet or network address is kept. A rejected work loses its examples and its
note at once. There is no timer yet that erases old tickets: that comes with
the three real tasks.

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
4. **The secret.** `cf workers secrets update TURNSTILE --worker langrad-earn --type secret_text --text "THE-SECRET-KEY"`.
   Without it nobody can send. If sending says "the check that you are a
   person did not pass" after a later deploy, set it again.
5. **Deploy the pages.** `cf deploy site` from the repository root, from a
   branch that holds what is live plus `site/earn/`.
6. **Test the lock.** Open langrad.com/earn-review/ in a private window. You
   must be asked to sign in, and with another email you must not get in. Then
   open it signed in: it shows the task as "closed in our settings".
7. **The pool.** Make and fund the pool on vAPI as `dev-vapi-setup-simple.md`
   says. Put its ID into `pool` of the task, set `places` to the number of
   rewards, set `open: true`, and deploy the server again (step 3).
8. **The invite codes.** Make them on the pool's page on vAPI and paste them
   into the field of the task on the review page. Never into a chat or a file.

## Every day while a task is open

1. Open the review page. Read each waiting work; the warnings decide nothing.
2. **Approve** or **Reject** with a polite reason, within 3 days. Approving
   asks vAPI at that moment and refuses when the pool could not pay.
3. On vAPI, open the claim. Its note must hold the approval number that the
   review page shows for an approved work. If it matches: **Pay claim**.
4. Paste the link of the payment (basescan.org) into **Mark as paid**.

Pay everybody you approved. Never close a pool while an approved person waits.

## Turning a task off

Set `open: false` and deploy the server: no new work is taken. Finish reading,
pay the approved ones, wait until they collected or the deadline passed, and
only then close the pool on vAPI.

## Not built yet

One correction of a work, the other two tasks, timers that erase old tickets,
and the final texts for the privacy and terms pages.

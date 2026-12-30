<p align="center"><img src="apps/cli/src/app/icon.svg" width="96" alt="Langrad logo"></p>
<h1 align="center">Langrad</h1>
<p align="center"><b>AI workers you own. They run on your computer, learn from your corrections, and show whether they got better.</b></p>
<p align="center">
<a href="#see-it">See it</a> ·
<a href="#start-in-five-minutes">Start</a> ·
<a href="#what-it-can-do">What it can do</a> ·
<a href="#how-learning-works">Learning</a> ·
<a href="#what-we-measured">Results</a> ·
<a href="#privacy-and-safety">Privacy</a> ·
<a href="#what-does-not-work-yet">Limits</a> ·
<a href="SECURITY.md">Security</a> ·
<a href="LICENSE">License</a>
</p>
<p align="center">
<a href="https://langrad.com">langrad.com</a> ·
<a href="https://langrad.com/docs/">Docs</a> ·
<a href="https://market.langrad.com">Market</a> ·
<a href="https://x.com/useLangrad">X</a> ·
<a href="https://github.com/useLangrad">GitHub</a>
</p>

![A chat in Langrad: the worker writes an email and then makes it more formal](docs/images/chat-email.png)

Most AI assistants live on somebody else's computer. They see everything you type, they are the same for everyone, and when you correct them they forget it.

Langrad turns that around. You get a **worker**: a small AI model on your own computer, with your corrections and its own versions. You decide what it may learn from. A new version is tested before you use it, and you can always go back.

> **Early development.** Chat, code repair on a Mac and learning work today. The models are small and make mistakes. Below you find what we measured, also where it went wrong.

## See it

These are real pictures of the app with real answers from Qwen3 1.7B, on a Mac with an M4 chip and 16 GB of memory. Nothing was sent to the internet.

### Ask, and see that it runs on your computer

Below each answer you can copy it, have it read aloud, see exactly what the model saw, and correct it.

![The worker explains why a loop adds odd numbers and shows the corrected loop](docs/images/chat-code.png)

### Correct it, and choose whether it may learn

Click **Correct** below an answer and write what it should have been. The box for learning is empty until you tick it.

![Correcting an answer, with an empty box "My worker may learn from this on this computer"](docs/images/correct.png)

### Let it repair code, and decide yourself

The worker found this bug in our small example project in 32 seconds. It works in a closed copy without internet, runs the tests there, and shows the change. Your project stays as it is until you click **Use this change**, and you can undo it.

![A proposed repair with the wrong line hatched and the right line in white](docs/images/projects.png)

### Every version stays yours

![The Workers page with a trained version in use and a button to undo the choice](docs/images/workers.png)

### Offer it on the market

At [market.langrad.com](https://market.langrad.com) people offer workers they taught, and others get them. A worker is listed with two results: how many of 100 general questions it answered right before and after it was taught, measured once by its creator and once by a reviewer. Its creator can enter it in a public Registry on Robinhood Chain. Every worker is free for now; nothing can be bought or paid out yet.

![The market: five workers, each with its results before and after teaching and its entry on the chain](docs/images/market.png)

### The newer pages

The window has a home page, a room where a worker repairs a project, a place for everything a worker learned, and one page for who has access and what was done.

<table>
<tr>
<td width="50%"><img src="docs/images/home.png" alt="The home page with a field for a question, three example questions and Repair a project"><br><b>Home</b>: ask, or start a job</td>
<td width="50%"><img src="docs/images/worker-room.png" alt="The worker room: what the worker does by itself, what only after your yes, and what never"><br><b>Worker room</b>: what it may do, and what never</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/learning-center.png" alt="The learning center with the versions of a worker, its corrections and its nights"><br><b>Learning center</b>: versions, corrections, nights</td>
<td width="50%"><img src="docs/images/devices.png" alt="Devices and privacy: pause or stop everything, and pair a browser"><br><b>Devices and privacy</b>: pause, stop, see who has access</td>
</tr>
</table>

<table>
<tr>
<td width="50%"><img src="docs/images/chat-light.png" alt="The same chat in light colours"><br><b>Dark or light</b>, following your system</td>
<td width="50%"><img src="docs/images/japanese.png" alt="The window in Japanese"><br><b>17 languages</b> for the window</td>
</tr>
</table>

## Start in five minutes

**[Download for Mac, Windows or Linux](https://uselangrad.github.io/langrad-app/)**, or read about [all ways to install](docs/install.md).

To build it yourself, you need [Rust](https://rustup.rs) 1.89 or newer. For the model in the pictures, 16 GB of memory and 4 GB of disk; there are much smaller ones.

```sh
cargo build --release -p langrad
alias langrad="$PWD/target/release/langrad"

langrad doctor       # is this computer ready?
langrad app          # opens the window; choose a model there and it is downloaded
```

This program has the older window. To add the newer pages (worker room, learning center, projects, devices, a trial in the browser), build them first. The installers do this by themselves.

```sh
rustup target add wasm32-unknown-unknown
tools/pages.sh target/pages
LANGRAD_PAGES=$PWD/target/pages cargo build --release -p langrad
```

Or everything in the terminal:

```sh
langrad models import --manifest fixtures/qwen3-1.7b.json     # once, 4.1 GB
langrad ask "What is the difference between a stack and a queue?"
langrad worker create developer                               # your own worker
langrad run developer --workspace fixtures/project            # finds and repairs a bug
langrad changes apply 1                                       # asks before it changes anything
```

After the download it works without internet.

## What it can do

| | What you get | More |
|---|---|---|
| **Chat** | Saved, temporary and searchable chats, notes it remembers, export | `langrad app`, `langrad chat` |
| **Code repair** | Fixes failing tests of Rust projects in a closed copy, and asks before changing yours | `langrad run` |
| **Learning** | Trains on corrections you allowed, compares versions, can be undone | [below](#how-learning-works) |
| **Speech** | Dictate a message or turn a recording into text; hear answers in English | [guide](docs/speech-and-pictures.md) |
| **Pictures** | Make a picture from a short description, in seconds | [guide](docs/speech-and-pictures.md) |
| **Office** | Drafts with checked names and numbers, invoices that are added up again, holdings, answers from your documents | [guide](docs/office.md) |
| **Workflows** | Ask a worker at set times. What reaches outside waits for your approval | [guide](docs/automation.md) |
| **API and MCP** | Use your workers from your editor and other programs on your computer | [guide](docs/api.md) |
| **Encrypted backup** | On a USB disk or in a synced folder. Off until you set it up | [guide](docs/backup.md) |
| **Crypto watch** | Tells you about transfers, permissions and changed contracts on Robinhood Chain. It only looks and never needs a key | [guide](docs/crypto-watch.md) |
| **Sharing** | Let others talk to a worker through a link while it runs on your computer, or put it in a public list | [guide](docs/sharing.md) |
| **Registry of workers** | Let others check who made a worker and which version they got, signed with your own wallet. Only fingerprints are public | [guide](docs/registry.md) |
| **Your own model and the market** | Bring a model from Ollama, a GGUF file, a folder or Hugging Face, teach it with corrections or a file of your own examples, and hand in or fetch trained workers at [market.langrad.com](https://market.langrad.com). A worker's file can also be uploaded on the page of the market. The market is a test version without money | [guide](docs/market.md) |
| **Tokens** | See who holds a token on Robinhood Chain and what breaks your own rules, or launch a coin through Pons. No advice | [guide](docs/tokens.md) |
| **Teaching on a rented graphics card** | For a slow computer: rent a card at Runpod with your own key, teach your worker there, and get the result back. The machine ends by itself. Tried once on a real rented machine | [guide](docs/rented-graphics-cards.md) |
| **Teaching in the browser** | Teach a small model inside a web page, ours or your own, by correcting it or with a file, and download the result. Nothing to install | [open](https://langrad.com/teach/), [how](docs/teaching-in-the-browser.md) |
| **Export** | Take a model, or a worker with what it learned, to Ollama or llama.cpp | `langrad export` |

An answer from documents shows where each sentence comes from, and what was removed:

```
$ langrad office research "How long was the bridge at Holm closed and what did the repair cost?" a.md b.txt

- The bridge at Holm was closed for 6 days. [1] (passage found by search)

## The documents may disagree
- The repair cost 1.8 million euros. [1], but The repair of the bridge at Holm cost 2.4 million euros. [2]

## Removed from the answer
- The repair cost 2.4 million euros. ("2.4 million euros" is not in the named passage)
```

## Choose a model

![The Models page: qwen3-1.7b is installed and suggested for this computer, below it smaller models](docs/images/models.png)

Smaller copies need less memory and answer a little less well.

| Model | Good for | Download | With 8 bits | With 4 bits |
|---|---|---|---|---|
| `qwen3-1.7b` | The best answers here | 4.1 GB | 1.8 GB | 1.1 GB |
| `qwen3-0.6b` | Faster, simpler answers | 1.5 GB | 645 MB | 424 MB |
| `qwen2.5-coder-0.5b` | Questions about programming | 988 MB | 532 MB | 353 MB |
| `smollm2-360m` | Older computers | 724 MB | 386 MB | 229 MB |
| `smollm2-135m` | Trying it out | 269 MB | 145 MB | 92 MB |
| `langrad-tiny` | Langrad's own 5M model: simple facts, sums, short Rust fixes | built in, 10 MB | | |

For speech and pictures there are `whisper-small`, `kokoro-82m` and `sdxs-512`: [guide](docs/speech-and-pictures.md).

`langrad-tiny` was trained from nothing by Langrad and comes inside the program, so it installs without the network: `langrad models import --manifest fixtures/langrad-tiny.json`. It is very fast but knows only what it was taught, and is best in English.

The window also offers uncensored versions of the two Qwen3 models, and two chat models for adults (18 or older) mixed from Llama 3.2. Every downloaded file is checked against a known digest.

```sh
langrad models shrink qwen3-1.7b --bits 8                     # makes qwen3-1.7b-8bit
langrad export --worker developer --bits 8 --out my-worker    # GGUF file and Modelfile
cd my-worker && ollama create my-worker -f Modelfile          # use it in Ollama
langrad grow --data pairs.jsonl --work my-run --vocab 1024    # train a tiny model from nothing
```

## How learning works

```mermaid
flowchart LR
    A[Your worker answers] --> B[You correct it]
    B --> C{May it learn<br>from this?}
    C -- no --> D[Only saved]
    C -- yes --> E[A new version<br>is trained]
    E --> F[Old and new version<br>take the same test]
    F --> G{You choose}
    G -- keep --> A
    G -- refuse or undo --> H[The old version stays]
```

1. **You correct.** In the chat, or by changing a repair in your editor. Passwords and keys that are recognised are taken out before saving.
2. **It trains** a small add-on; the model itself stays unchanged. Press **Teach now** (or run `langrad teach`), or let `langrad night` do it on a Mac while it is idle and plugged in. It rehearses ordinary conversations at the same time, so that it [forgets less](docs/rehearsal.md), and stops once your corrections are learned.
3. **It is tested.** The old and the new version solve the same tasks, and `langrad report` shows what was won and lost.
4. **You choose** with `langrad keep`, `reject` or `undo`.

## What we measured

We write down the rules before each test and publish the result, also when it is bad.

**Small Rust bugs fixed: from 50% to 73%.** Qwen3 1.7B, on 60 bugs it had never seen, average of three training runs.

| Question | Before | After training, average | Three runs | Result |
|---|---|---|---|---|
| Small Rust bugs it had never seen, fixed of 60 | 30 | **44** | 41, 45 and 46 | **Better** ([report](docs/evidence/2026-12-28-learning-test.md)) |
| Real bugs from 27 open source projects, fixed of 56 | 0 | **2** | 2, 2 and 2 | **Not passed** ([report](docs/evidence/2026-12-28-real-bugs.md)) |
| General questions, right of 100 | 91 | **84** | 87, 81 and 83 | **Worse** ([report](docs/evidence/2026-12-28-other-skills.md)) |

In the test on real bugs, two faults in our own program also cost answers. Both are corrected, and the same bugs are being tried again.

What this means: training makes a worker better at the kind of task it was trained for, and a bit worse at others. So use a trained version for its job and the untrained one for the rest. These versions were trained before [rehearsal](docs/rehearsal.md) was added; in a trial with a very small model it prevented nearly all of the loss, and larger models still have to be tested. Part of the gain is the form of the answers: scored less strictly, the untrained model fixes 33, and one of the three runs misses our rule. Large real projects are still too hard.

Memory on an Apple M4: 2.3 GB for the 0.6B model and 4.5 GB for the 1.7B ([details](docs/evidence/2026-12-28-memory.md)).

## Privacy and safety

- **Your data stays with you.** Chats, corrections and workers are in `~/.langrad`, readable only by your user. There is no account and no tracking.
- **When the internet is used:** to download a model you chose; by Crypto watch and `langrad token`, whose chain service sees the addresses you ask about; by a launch you confirm; by `langrad gpu`, which sends a worker's model and examples to the machine you rent; and while you share a worker or talk to a shared one.
- **Code runs in a closed copy** on a Mac, without internet and without access to your other files.
- **Nothing important happens without you.** Changing a project, writing outside its folder and sending need your approval of exactly that content.
- **You can look and stop.** `langrad activity` lists what workers did. `langrad stop` ends everything.

Chats and notes on your disk are encrypted with AES-256, and so is the backup. Their key is in `chats.key` beside them, so this protects a copy of the chats alone, not from someone who can read all your files. What a project holds is encrypted with the same key, except the names of projects and files. Corrections and the runs of a team are not encrypted yet.

## Your system

| | Mac | Linux | Windows | Browser |
|---|---|---|---|---|
| Chat | yes | yes | builds, not tried on a real PC yet | yes, with a model on our server or a small one in the page |
| Smaller copies, export | yes | yes | builds, not tried on a real PC yet | no |
| Teaching a worker | yes | yes, tried on a rented NVIDIA card | tested automatically, not tried on a real PC yet | a tiny model inside the page ([how](docs/teaching-in-the-browser.md)) |
| Teaching on a rented graphics card | yes, tried once on a real machine | not tried yet | not tried yet | no |
| The market | get workers and hand in yours | the same, not tried yet | the same, not tried yet | look around, and upload the file of a worker |
| Graphics card | yes | NVIDIA through Vulkan, tried on rented cards ([check](docs/evidence/2026-12-28-cloud-check.md)); AMD and Intel cards not tried yet | not tried yet | no |
| Repairing code | yes | no: needs a sandbox we do not have there | no | no |
| Learning at night by itself | yes | no | no | no |

## What does not work yet

- Small models state wrong things with confidence, also about programming. Check what matters.
- They are best in English. Other languages are weaker, and the 16 translations of the window have not been checked by a native speaker.
- Code repair is for Rust only, and works best for a mistake inside one function.
- Learning by itself was not yet tried over many real nights, or by people outside our team.
- The installers are not signed with an Apple or Windows certificate, so both systems warn at the first start.
- Workflows cannot send messages yet, and there is no web search.

## How it is built

Everything is written in Rust, with our own engine: it reads the models, runs them on the CPU or the graphics card, and trains them. No Python and no other AI framework is needed.

| Folder | What is in it |
|---|---|
| `crates/engine` | Models, graphics card, training, smaller copies, export |
| `crates/media` | Speech to text, reading aloud, pictures |
| `crates/code`, `crates/sandbox` | Finding and repairing bugs, the closed copy |
| `crates/learn`, `crates/eval` | Chats, corrections, versions; tests that compare them |
| `crates/policy` | What needs approval, and the record of every action |
| `crates/office`, `crates/automate`, `crates/vault`, `crates/gateway`, `crates/chain` | Office, workflows, backup, API, Crypto watch |
| `crates/share`, `crates/tokens` | Sharing a worker through a link; looking into tokens and launching a coin |
| `apps/cli`, `apps/desktop` | The command and the window, the app |
| `apps/web`, `apps/teach`, `apps/talk` | Pages for the browser: a model, teaching one, talking to a shared worker |

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                                # no model needed
cargo test -p engine --test reference -- --ignored    # needs the imported model
cargo run -p xtask -- doctor                          # is this computer ready
cargo run -p xtask -- test-local-learning             # learning, with small made-up models
cargo run -p xtask -- test-journeys                   # the tests for each way people use Langrad
cargo run -p xtask -- test-economics                  # payments: not built here, so this fails
cargo run -p xtask -- check-coverage FOLDER           # compares a list of features with the code
cargo run -p xtask -- release-check --all             # format, clippy, tests, and what a release needs
```

The last six list what they did not check and why, and fail if they checked nothing. The workflow `check` runs the first three on Mac, Windows and Linux when somebody starts it by hand.

<details>
<summary><b>Making installers and the web page</b></summary>

`tools/installers.sh FOLDER` makes what users install: `Langrad-mac.dmg`, `Langrad-windows-setup.exe`, or
`Langrad-linux.AppImage` and `.deb`, on the system it runs on. The workflow in `.github/workflows/installers.yml`
does this on all three, installs the result there, lets a model answer and opens the window.
`site` is the website, where users also choose their system. It has no build step: `python3 -m http.server -d site` shows it.

A push to `main` that raises the version in `Cargo.toml` becomes a release with these files, if all of them work.
`tools/publish.sh VERSION` then puts the files and the page into the public repository `langrad-app`.

With a release key, a release also gets signed updates, install scripts and a list of all parts ([how](docs/releasing.md)).

`tools/mac-app.sh FOLDER` makes only the app, for the Mac it is built on unless you have an Apple certificate. `tools/web.sh FOLDER` builds a page that runs
a small model inside the browser itself; the first visit downloads the model.

</details>

## Security

Found a security problem? Please report it privately; [SECURITY.md](SECURITY.md) says how.

## Rights

Copyright 2026 Langrad. The code is under the [Apache License 2.0](LICENSE). The models are under Apache 2.0 too, except the picture model, which is under OpenRAIL++, and the two for adults, which are under the Llama 3.2 Community License (Built with Llama). All libraries, models and data with their licences: [docs/rights.md](docs/rights.md).

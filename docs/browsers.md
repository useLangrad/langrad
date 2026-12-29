# The trial in a browser

> Not finished. This is about the new page in `apps/trial`, built with `tools/trial.sh`. The page at langrad.com/try is the one in `apps/web`.

The page `Try in this browser` runs a small model inside a browser. This file says what each browser should be able to do, what happens where it cannot, and how to check it. Running a model in a browser and training a worker in the app are different things: a browser never trains.

## What is needed

| | Chrome | Edge | Firefox | Safari |
|---|---|---|---|---|
| Oldest version that can run a model | 102 | 102 | 114 | 16.4 |
| Graphics card, on a computer | 113 on Mac, Windows and ChromeOS; 144 on Linux with newer Intel graphics | the same as Chrome | 141 on Windows, 145 on Macs with Apple chips | 26 |
| Graphics card, on a phone or tablet | 121 on Android | not checked | not by default | 26 |
| Tells how much memory there is | yes | yes | no, a careful guess is used | no, a careful guess is used |
| Keeps the model for the next visit | yes | yes | yes, not in private windows | yes, not in private windows |
| Opens without a network after the first visit | yes | yes | yes, not in private windows | yes, not in private windows |

The versions come from the browser compatibility data of MDN (version 8.1.14, December 2026), not from our own tests. The page does not look at the name of the browser to decide this. It tries each thing: it runs a small sum on the graphics card and writes a small file.

## What happens where something is missing

| Missing | What the page does |
|---|---|
| Graphics card, or it fails the small sum | Uses the processor and says why |
| Support for the graphics card in this build of the page | Uses the processor and says so |
| Enough memory for the larger model | Chooses a smaller one and says why; the larger one can be chosen anyway if it may work |
| Enough memory for any model that answers well enough | Chooses nothing, says why, and names the other way: install Langrad on a computer and pair this browser with it |
| Private storage | Keeps the model only while the page is open, and says so |
| WebAssembly with SIMD (browsers from before 2023) | Says that the browser is too old, and names the other way |
| The graphics card is lost during an answer | Starts the same question again on the processor |
| Memory runs out during an answer | Ends the engine, not the page, and returns to the choice |

Safari can erase what a page keeps after seven days without a visit. The page then says so and downloads the model again.

Only one processor core is used. A graphics card that the browser imitates is not chosen by itself, because it is slower.

## Where the words go

- What is written in the page goes to the engine, a worker that is started so that it has the rule of the page: `connect-src 'none'`. The browser refuses every connection from the page and from this worker.
- Models are fetched by another worker. It may use the network and is never given what was written.
- The rule does not stop the page from loading its own files from its own server (scripts and pictures), and no such rule can stop a page from sending the reader to another address. The code of the page does neither with what was written.

The server that sends the page should also send this rule as a header for the page:

```
Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self' blob:; style-src 'self'; font-src 'self'; connect-src 'none'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'
```

`loader.js` and `sw.js` need `connect-src 'self'` instead, because these two fetch files. Send `.js` files as `text/javascript` and `.wasm` files as `application/wasm`.

## Results on real devices

No device has gone through all steps below yet. Fill in a line only after that.

One measurement exists of the engine on the graphics card, made with another page that uses the same engine and the same model files, not with this one: Chrome on a Mac with an M4 chip, Qwen3 1.7B in 4 bits, 1.14 GB in 48 parts, 2048 tokens of context. It answered, and the first words came after 1.6 to 5.9 seconds.

| Browser and version | Device | Chosen, and the reason shown | Tokens a second, card | Tokens a second, processor | Continued download | Without a network | Private window | Date |
|---|---|---|---|---|---|---|---|---|
| Chrome | not tested | | | | | | | |
| Edge | not tested | | | | | | | |
| Firefox | not tested | | | | | | | |
| Safari on a Mac | not tested | | | | | | | |
| Safari on an iPhone or iPad | not tested | | | | | | | |
| Chrome on Android | not tested | | | | | | | |

## Steps

Build the page once. Langrad Tiny comes with this repository; other models must be installed first, see the README.

```
rustup target add wasm32-unknown-unknown
langrad models import --manifest fixtures/smollm2-135m.json
langrad models shrink smollm2-135m --bits 4
tools/trial.sh /tmp/langrad-trial langrad-tiny smollm2-135m-4bit
python3 -m http.server --bind 127.0.0.1 --directory /tmp/langrad-trial 8000
```

The page picks the largest model that fits, and on a phone the smallest. Models below 50 MB, such as Langrad Tiny, are listed with the note that they are very small and often wrong, and are never picked by the page. Where only such a model fits, the page picks nothing, says why, and shows how to pair a computer or install the app. Browsers allow what the page needs only on `https` or on `127.0.0.1` and `localhost`. For a phone, put the folder on a server with `https`.

In each browser:

1. Open `http://127.0.0.1:8000` in a normal window. Write down which device is chosen and the reason. Compare with `chrome://gpu`, `edge://gpu`, or `about:support` in Firefox.
2. Check that size and licence are shown before the download starts. Start it, press Stop at about half, load the page again and continue. The number must go on from where it was, not from 0, once the check of the first part is done. This needs a server that can send a part of a file; the one of Python sends the whole file again, so use another for this step, for example `npx http-server`.
3. Ask a question. The page must scroll and react while the answer is written. Press Stop during an answer: it must end within two seconds. Write down the tokens a second.
4. Choose the other device and ask the same question. Write down the tokens a second.
5. Stop the server and load the page again. It must open, start the model and answer.
6. Lose the graphics card during an answer. In Chrome and Edge open `about:gpucrash` in another tab. The answer must start again on the processor, with a line that says so.
7. Open the developer tools, choose the page and enter `fetch("/x")` in the console. The browser must refuse it because of the rule. Choose the worker whose address starts with `blob:` and do the same there. It must be refused too.
8. Open the page in a private window. It must run, or say what is missing.
9. Erase the model and check in the storage part of the developer tools that `langrad-models` is empty.

Without a browser, `node --test apps/trial/tests/*.test.mjs` tests the download, the steps of the page and its messages. With `LANGRAD_WEB` set to a folder that was built from the model of `cargo run -p trial --example tiny`, it also runs the real engine with a tiny untrained model, on the processor.

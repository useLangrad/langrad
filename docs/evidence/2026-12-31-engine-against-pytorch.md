# The engine against PyTorch: answers and gradients

31 December 2026, on an Apple M4 with 16 GB, macOS. Model: `qwen3-0.6b` with 32-bit weights. Reference: torch 2.16.0 and transformers 5.27.1 on the CPU.

Langrad's engine is written from nothing in Rust. This page asks whether it works out the same numbers as PyTorch, the program most models are made with, and what it costs in time and memory.

## Check it on your own computer

```
langrad proof
```

This needs the model `qwen3-0.6b` and nothing else: no Python and no internet. The values of PyTorch come with the program. It takes about 20 seconds here and ends with an error if anything is outside the limits. On this computer:

```
Answers (transformers 5.27.1, torch 2.16.0, CPU float32)
  next words that differ from PyTorch's: 0 of 72
  largest difference in a score: 0.000059 (allowed 0.001)

Gradients (torch 2.16.0 with 64-bit numbers, transformers 5.27.1, CPU)
  CPU: loss 0.137078 (PyTorch 0.137077), largest relative difference 6.0e-5 (allowed 1e-3)
  Apple M4 (Metal): loss 0.137077 (PyTorch 0.137077), largest relative difference 1.6e-5 (allowed 1e-3)
```

`proof` keeps two numbers of each matrix of the gradient, so it is a smaller check than the full one below. A matrix that is one hundredth too large does not pass it, and neither does a gradient that leaves out one of its two parts (4.5e-2 off); the test `gradients_match_pytorch` tries both.

## Answers

For three prompts, PyTorch's ten highest scores for the next word and its next 24 words were written down (`tools/reference.py`, `fixtures/qwen3-0.6b-reference.json`).

| | Result |
|---|---|
| Next words that are the same as PyTorch's | 72 of 72 |
| Largest difference in one of the 30 scores | 0.000059 |

## Gradients, number by number

A gradient says how each trained number must change to learn a lesson. If it is wrong, the model learns something else than what it was taught.

**What was compared.** An add-on of rank 8 on all seven matrices of all 28 layers: 392 trained matrices with 5,046,272 numbers. One lesson of 48 tokens, of which 24 are learned. The gradient has the two parts Langrad trains with: the loss of the wanted answer, and the distance from the answers of the untrained model. PyTorch built the same add-on from the same random numbers, bit for bit (`tools/reference-gradients.py`).

**What counts as true.** PyTorch worked the gradient out with 64-bit numbers. Programs normally use 32-bit numbers, which round a little at every step, so two correct programs never agree exactly. To know how much rounding is normal, PyTorch also did it with 32-bit numbers.

For each matrix: the length of the difference from the true gradient, divided by the length of the true gradient.

| | Largest of 392 matrices | Middle one |
|---|---|---|
| PyTorch with 32-bit numbers | 7.5e-5 | 3.9e-5 |
| **Langrad on the CPU** | **1.4e-4** | 3.3e-5 |
| **Langrad on the graphics card (Metal)** | **3.1e-5** | 1.2e-5 |

| | Loss |
|---|---|
| PyTorch, 64 bits | 0.13707703 |
| PyTorch, 32 bits | 0.13707657 |
| Langrad, CPU | 0.13707839 |
| Langrad, graphics card | 0.13707680 |

So Langrad's gradients differ from the true ones about as much as PyTorch's own 32-bit gradients do. On the CPU the worst matrix is twice as far off as PyTorch's worst; on the graphics card it is closer than PyTorch.

## Time and memory for this one gradient

Each was run alone, once. Memory is the most the whole process held, loading the model included (`/usr/bin/time -l`).

| | Time | Most memory |
|---|---|---|
| PyTorch, CPU, 32 bits, 4 threads | 2.8 s | 3.2 GB |
| Langrad, CPU | 8.9 s | 1.7 GB |
| Langrad, graphics card (Metal) | 1.9 s | 1.6 GB |

**On the CPU Langrad is about three times slower than PyTorch.** It needs about half the memory. With the graphics card it is faster than PyTorch on the CPU, which is not a fair race: PyTorch was not tried on the graphics card.

## What this does not show

- **One model, one lesson, one computer.** Other models, longer lessons, Windows, Linux and other graphics cards were not compared with PyTorch here. `langrad proof` is how to find out on another computer.
- **The limit of 1e-3 was chosen after the numbers were seen**, at about seven times the largest difference found. It was not written down before.
- **Only the gradient was compared, not a whole training run.** The steps that follow it (how the numbers are changed, and when training stops) are Langrad's own and are tested elsewhere, not against PyTorch.
- **Smaller copies were not compared.** Models shrunk to 8 or 4 bits answer a little differently by design.
- The times are one run each and can differ by some tenths of a second. On Apple computers the memory of the graphics card is part of the ordinary memory, and we do not know that this measurement counts all of it.
- **It checks arithmetic, not truth.** A model that is worked out correctly can still give a wrong answer.

## Do it again

```
# the values of PyTorch (needs Python with torch and transformers)
python tools/reference.py MODEL_DIR > fixtures/qwen3-0.6b-reference.json
LANGRAD_GRADIENTS_OUT=out cargo test --release -p engine --test reference write_gradients -- --ignored --nocapture
python tools/reference-gradients.py MODEL_DIR fixtures/qwen3-0.6b-reference.json out > fixtures/qwen3-0.6b-gradients.json

# the tests against them
cargo test -p engine --test reference -- --ignored --nocapture
```

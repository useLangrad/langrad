"""Compare the gradients of our engine with PyTorch, for crates/engine/tests/reference.rs.

Development tool only; nothing in the product uses Python.

usage: python tools/reference-gradients.py MODEL_DIR fixtures/NAME-reference.json [FOLDER] > fixtures/NAME-gradients.json

It builds the same add-on as `gradient_case` in the test (the same random
numbers, bit for bit), learns the same lesson, and lets PyTorch work out the
gradient of every trained matrix twice: with 64-bit numbers, which we take as
the true value, and with 32-bit numbers, as PyTorch is normally used. The file
it prints holds two numbers for each matrix of the 64-bit gradient.

With FOLDER, it also reads `cpu.f32` and `gpu.f32`, which the test
`write_gradients_for_the_reference_tool` wrote there, and says on stderr how
far each is from the true value, matrix by matrix.

With ONLY_32_BITS=1 it only works out the 32-bit gradient once and prints
nothing but the time, so that `/usr/bin/time -l` shows the memory of that.
"""
import json, os, sys, time
import numpy as np
import torch
import transformers
from transformers import AutoModelForCausalLM

RANK, ALPHA, SEED = 8, 16.0, 5
SLOTS = ["self_attn.q_proj", "self_attn.k_proj", "self_attn.v_proj", "self_attn.o_proj",
         "mlp.gate_proj", "mlp.up_proj", "mlp.down_proj"]

path, reference = sys.argv[1], json.load(open(sys.argv[2]))
folder = sys.argv[3] if len(sys.argv) > 3 else None
run = reference["runs"][2]
tokens, answer_from = run["ids"] + run["greedy"], len(run["ids"])


def random(count, first):
    """`Adapter::new`: numbers `first`.. of its stream, as 32-bit floats in [-1, 1)"""
    with np.errstate(over="ignore"):
        z = np.uint64(SEED) + np.arange(first + 1, first + count + 1, dtype=np.uint64) * np.uint64(0x9E3779B97F4A7C15)
        z = (z ^ (z >> np.uint64(30))) * np.uint64(0xBF58476D1CE4E5B9)
        z = (z ^ (z >> np.uint64(27))) * np.uint64(0x94D049BB133111EB)
    z = (z ^ (z >> np.uint64(31))) >> np.uint64(40)
    return z.astype(np.float32) / np.float32(1 << 23) - np.float32(1.0)


def add_on(model):
    """One (A, B) for each slot of each layer, as 32-bit numpy arrays"""
    out, used = [], 0
    for layer in model.model.layers:
        for slot in SLOTS:
            line = layer.get_submodule(slot)
            rows, cols = line.weight.shape
            a = random(RANK * cols, used) * (np.float32(1.0) / np.sqrt(np.float32(cols)))
            used += RANK * cols
            b = np.float32(0.02) * a[np.arange(rows * RANK) % a.size]
            out.append((a.reshape(RANK, cols), b.reshape(rows, RANK)))
    return out


def gradients(dtype):
    """Loss, drift and the gradient of every matrix, in the order of the test"""
    model = AutoModelForCausalLM.from_pretrained(path, dtype=dtype).eval()
    for p in model.parameters():
        p.requires_grad_(False)
    trained, on = [], [True]
    lines = [layer.get_submodule(slot) for layer in model.model.layers for slot in SLOTS]
    for line, (a, b) in zip(lines, add_on(model)):
        a = torch.tensor(a, dtype=dtype, requires_grad=True)
        b = torch.tensor(b, dtype=dtype, requires_grad=True)
        trained += [a, b]
        # y = x W^T + scale * (x A^T) B^T
        line.register_forward_hook(
            lambda _, x, y, a=a, b=b: y + (ALPHA / RANK) * (x[0] @ a.T) @ b.T if on[0] else y)
    start = time.time()
    ids = torch.tensor([tokens])
    wanted = torch.tensor(tokens[answer_from:])
    scores = lambda: torch.log_softmax(model(ids).logits[0, answer_from - 1:-1], dim=-1)
    new = scores()
    on[0] = False
    with torch.no_grad():
        old = scores()
    # Mean loss of each wanted token, and mean distance from the untrained model
    loss = -new[torch.arange(len(wanted)), wanted].mean()
    drift = (old.exp() * (old - new)).sum(dim=-1).mean()
    (loss + drift).backward()
    print(f"{dtype}: {time.time() - start:.1f} s for one gradient, on {torch.get_num_threads()} threads", file=sys.stderr)
    return loss.item(), drift.item(), [t.grad.double().flatten().numpy() for t in trained]


def far(name, got, true):
    """Distance of each matrix from the true one, relative to its size"""
    off = np.array([np.linalg.norm(g - t) / np.linalg.norm(t) for g, t in zip(got, true)])
    print(f"{name}: largest relative difference {off.max():.2e}, middle one {np.median(off):.2e}, "
          f"over {len(off)} matrices", file=sys.stderr)
    return off.max()


if os.environ.get("ONLY_32_BITS"):  # to measure time and memory of PyTorch as it is normally used
    gradients(torch.float32)
    sys.exit()
loss, drift, true = gradients(torch.float64)
loss32, drift32, usual = gradients(torch.float32)
print(f"64 bits: loss {loss:.8f} drift {drift:.3e};  32 bits: loss {loss32:.8f} drift {drift32:.3e}", file=sys.stderr)
found = {"pytorch 32 bits": far("PyTorch with 32-bit numbers", usual, true)}
if folder:
    sizes = [len(t) for t in true]
    for name, file in [("langrad cpu", "cpu.f32"), ("langrad graphics card", "gpu.f32")]:
        if os.path.exists(os.path.join(folder, file)):
            raw = np.fromfile(os.path.join(folder, file), dtype="<f4").astype(np.float64)
            assert raw.size == sum(sizes), f"{file} has {raw.size} numbers, not {sum(sizes)}"
            found[name] = far(name, np.split(raw, np.cumsum(sizes)[:-1]), true)

# Two numbers for each matrix: its size, and its product with a fixed wave.
# A matrix with the right size that points another way fails the second.
wave = lambda n: np.cos(0.37 * np.arange(n))
json.dump({"reference": f"torch {torch.__version__} with 64-bit numbers, transformers {transformers.__version__}, CPU",
           "rank": RANK, "alpha": ALPHA, "seed": SEED, "tokens": len(tokens), "answer_from": answer_from,
           "loss": loss, "drift": drift,
           "largest_relative_difference": {k: float(f"{v:.3e}") for k, v in found.items()},
           "size": [float(np.linalg.norm(t)) for t in true],
           "wave": [float(t @ wave(len(t))) for t in true]}, sys.stdout, indent=1)
print()

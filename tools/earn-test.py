#!/usr/bin/env python3
"""Scores answers by the rules in docs/earn-test.md.

Each file has the lines of fixtures/earn/held-out.jsonl, each with the
"answer" a model gave.

usage: tools/earn-test.py UNTRAINED.jsonl TRAINED.jsonl...
"""
import collections, json, math, re, sys


def correct(row):
    return any(
        re.search(r"(?<!\w)" + re.escape(a) + r"(?!\w)", row["answer"], re.IGNORECASE)
        for a in row["accept"]
    )


def chance(better, worse):
    """Exact one-sided chance of at least this many gains by luck."""
    n = better + worse
    return sum(math.comb(n, k) for k in range(better, n + 1)) / 2**n if n else 1.0


if len(sys.argv) < 2:
    sys.exit(__doc__)
runs = [[json.loads(line) for line in open(p) if line.strip()] for p in sys.argv[1:]]
assert all([r["question"] for r in run] == [r["question"] for r in runs[0]] for run in runs), "not the same questions"
marks = [[correct(r) for r in run] for run in runs]
base, trained = marks[0], marks[1:]
total = len(base)
if sum(base) * 6 > total * 5:
    print(f"untrained: {sum(base)}/{total}. More than five in six: the test is too easy and needs new questions.")
passed = bool(trained)
for name, m in zip(sys.argv[1:], marks):
    kinds = collections.Counter(r["kind"] for r, ok in zip(runs[0], m) if ok)
    better = sum(t and not b for b, t in zip(base, m))
    worse = sum(b and not t for b, t in zip(base, m))
    p = chance(better, worse)
    print(f"{name}: {sum(m)}/{total}, gained {better}, lost {worse}, p for a gain {p:.3f}, {dict(kinds)}")
    if m is not base and not (sum(m) > sum(base) and p < 0.05):
        passed = False
if trained:
    print("BETTER in all runs" if passed else "not better by the rule")

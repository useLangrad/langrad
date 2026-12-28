#!/usr/bin/env python3
"""Scores answers by the rules in docs/other-skills-test.md.

usage: tools/other-skills.py UNTRAINED.jsonl TRAINED.jsonl...
"""
import collections, json, math, re, sys


def correct(row):
    exact = "capital letters" in row["question"] or ".upper()" in row["question"]
    flags = 0 if exact else re.IGNORECASE
    return any(
        re.search(r"(?<!\w)" + re.escape(a) + r"(?!\w)", row["answer"], flags)
        for a in row["accept"]
    )


def chance(worse, better):
    """Exact one-sided chance of at least this many losses by luck."""
    n = worse + better
    return sum(math.comb(n, k) for k in range(worse, n + 1)) / 2**n


runs = [[json.loads(line) for line in open(p)] for p in sys.argv[1:]]
assert all([r["question"] for r in run] == [r["question"] for r in runs[0]] for run in runs)
marks = [[correct(r) for r in run] for run in runs]
base, trained = marks[0], marks[1:]
for name, m in zip(sys.argv[1:], marks):
    kinds = collections.Counter(r["kind"] for r, ok in zip(runs[0], m) if ok)
    worse = sum(b and not t for b, t in zip(base, m))
    better = sum(t and not b for b, t in zip(base, m))
    print(f"{name}: {sum(m)}/{len(m)}, lost {worse}, gained {better}, "
          f"p for a loss {chance(worse, better):.3f}, {dict(kinds)}")
if trained:
    drop = sum(base) - sum(map(sum, trained)) / len(trained)
    bad = 100 * drop / len(base) > 5 or any(
        chance(sum(b and not t for b, t in zip(base, m)),
               sum(t and not b for b, t in zip(base, m))) < 0.05 for m in trained)
    print(f"average loss {100 * drop / len(base):.1f} points:", "DAMAGE" if bad else "no damage found")

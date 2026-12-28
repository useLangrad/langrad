#!/usr/bin/env python3
"""Counts results of tools/real-bugs.py by the rules in docs/real-bugs-test.md.

usage: tools/real-bugs-report.py BASE.jsonl:WORKER OTHER.jsonl:WORKER...
Compares every other column with the first one.
"""
import json, math, sys


def load(place):
    path, worker = place.rsplit(":", 1)
    rows = [r for r in map(json.loads, open(path)) if r["worker"] == worker]
    assert len({r["case"] for r in rows}) == len(rows), "a bug is there twice"
    return {r["case"]: r for r in rows}


def repaired(r):
    return r["proposed"] and r["still_failing"] == []


def chance(more, fewer):
    """Exact one-sided chance of at least this many gains by luck."""
    n = more + fewer
    return sum(math.comb(n, k) for k in range(more, n + 1)) / 2**n


runs = [load(p) for p in sys.argv[1:]]
assert all(r.keys() == runs[0].keys() for r in runs), "the runs do not cover the same bugs"
for place, run in zip(sys.argv[1:], runs):
    print(f"\n{place}: {len(run)} bugs")
    for name, good in [("repaired", repaired), ("right function reached", lambda r: r["reached"])]:
        more = sum(good(run[c]) and not good(runs[0][c]) for c in run)
        fewer = sum(good(runs[0][c]) and not good(run[c]) for c in run)
        print(f"  {name}: {sum(map(good, run.values()))}, gained {more}, lost {fewer}, p {chance(more, fewer):.3f}")
    partly = sum(r["proposed"] and not repaired(r) for r in run.values())
    print(f"  proposed but not all tests pass: {partly}; errors: {sum(not r['proposed'] and r['why'] is None or r['answers'] == 0 for r in run.values())}")
    print("  repaired: " + ", ".join(f"{r['project']} {r['commit'][:7]}" for r in run.values() if repaired(r)))

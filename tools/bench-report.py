#!/usr/bin/env python3
"""Shows reports of `langrad eval` side by side in a terminal.

usage: tools/bench-report.py REPORT.json...
Make one with: langrad eval --suite fixtures/bugs --model NAME --answers 5 --out REPORT.json
Every number is counted from the reports; nothing is estimated.
"""
import json, os, statistics, sys

DIM, BOLD, GREEN, RED, YELLOW, CYAN, END = (f"\033[{n}m" for n in (2, 1, 32, 31, 33, 36, 0))
MARK = {"passed": GREEN + "●", "failed_tests": RED + "✗", "does_not_compile": YELLOW + "!", "no_code": YELLOW + "!"}
runs = []
for path in sys.argv[1:]:
    d = json.load(open(path))
    d["answers"] = d.get("answers_allowed", 1)
    runs.append(d)
if not runs:
    sys.exit(__doc__)
tasks = [r["task"] for r in runs[0]["results"]]
assert all([r["task"] for r in d["results"]] == tasks for d in runs), "the reports cover different tasks"


def label(d):
    n = d["answers"]
    return f'{d["model"]}, {n} {"try" if n == 1 else "tries"}' + (" + add-on" if d.get("adapter") else "")


def count(d, *outcomes):
    return sum(r["outcome"] in outcomes for r in d["results"])


wide = max(24, *(len(label(d)) + 2 for d in runs))
print(f"\n  {BOLD}LANGRAD AGENT BENCHMARK{END}   {DIM}repair a broken Rust function; hidden tests decide{END}")
print(f'  {DIM}{len(tasks)} tasks from {runs[0]["suite"]} · {" / ".join(sorted({d["device"] for d in runs}))} · offline{END}\n')
print(f'  {DIM}{"MODEL":<{wide}}{"FIXED":<37}{"TESTS FAIL":>11}{"NO BUILD":>10}{"TOKENS/S":>10}{END}')
for d in runs:
    n, total = d["passed"], d["total"]
    assert n == count(d, "passed") and total == len(tasks), "the totals do not match the results"
    bar = round(20 * n / total)
    speed = [r["answer"]["tokens_per_second"] for r in d["results"] if r.get("answer")]
    fixed = f"{n:>2}/{total} {100 * n / total:>3.0f}%"
    print(f'  {BOLD}{label(d):<{wide}}{END}{GREEN}{"█" * bar}{END}{DIM}{"░" * (20 - bar)}{END} {BOLD}{fixed:<16}{END}'
          f'{count(d, "failed_tests"):>11}{count(d, "does_not_compile", "no_code"):>10}{statistics.median(speed):>10.0f}')

print(f"\n  {DIM}TASK BY TASK, one mark for each row above in its order{END}")
half = -(-len(tasks) // 3)
cell = max(map(len, tasks)) + 2
for i in range(half):
    row = ""
    for j in range(i, len(tasks), half):
        marks = " ".join(MARK.get(d["results"][j]["outcome"], DIM + "?") for d in runs)
        row += f"  {tasks[j]:<{cell}}{marks}{END}    "
    print(row.rstrip())
other = {r["outcome"] for d in runs for r in d["results"]} - MARK.keys()
print(f"\n  {GREEN}●{END} fixed   {RED}✗{END} hidden tests fail   {YELLOW}!{END} no code that builds" + (f"   ? {', '.join(sorted(other))}" if other else ""))
print(f"  {DIM}With several tries a task counts if any answer passes.{END}\n")

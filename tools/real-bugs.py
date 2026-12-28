#!/usr/bin/env python3
"""Lets workers repair prepared real bugs and records every result.

usage: tools/real-bugs.py LANGRAD CASES.jsonl PREPARED_FOLDER OUT.jsonl WORKER... [--OPTION...]
Run again to continue after a stop. Rules: docs/real-bugs-test.md
"""
import json, os, subprocess, sys, time

langrad, cases, prepared, out, *workers = sys.argv[1:]
options = [w for w in workers if w.startswith("--")]  # given to every `langrad run`
workers = [w for w in workers if not w.startswith("--")]
cases = [json.loads(line) for line in open(cases)]
done = set()
if os.path.exists(out):
    done = {(r["case"], r["worker"]) for r in map(json.loads, open(out))}
for i, case in enumerate(cases):
    for worker in workers:
        if (i, worker) in done:
            continue
        start = time.time()
        p = subprocess.run(
            [langrad, "--json", "run", worker, "--workspace", os.path.join(prepared, str(i)),
             "--minutes", "5", "--answers", "5", "--device", "gpu", *options],
            capture_output=True, text=True)
        r = json.loads(p.stdout) if p.stdout.strip() else {"result": "error", "why": p.stderr[-2000:]}
        steps = [s for s in r.get("steps", []) if s["step"] == "answer"]
        row = {
            "case": i, "project": case["project"], "commit": case["commit"], "worker": worker,
            "proposed": "diff" in r,
            "still_failing": r.get("remaining"),
            "why": r.get("why"),
            "answers": len(steps),
            "reached": any(s["function"] == case["function"] and s["file"] == case["file"] for s in steps),
            "attempts": [[s["function"], s["result"]] for s in steps],
            "diff": r.get("diff"),
            "seconds": round(time.time() - start),
        }
        with open(out, "a") as f:
            f.write(json.dumps(row) + "\n")
        print(i, case["project"], case["function"], "|", worker, "|",
              "PROPOSED" if row["proposed"] else (row["why"] or "")[:60], "|", row["seconds"], "s", flush=True)

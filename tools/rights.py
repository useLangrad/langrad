#!/usr/bin/env python3
"""Lists the licence of every library in docs/rights.md, and refuses unknown ones.

usage: tools/rights.py          write the list again
       tools/rights.py --check  fail if the list is out of date
"""
import json, pathlib, re, subprocess, sys

ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Zlib", "ISC", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "BSL-1.0",
    "CC0-1.0", "Unlicense", "Unicode-3.0", "CDLA-Permissive-2.0",
    "Apache-2.0 WITH LLVM-exception",
    # Allowed because we use these libraries unchanged; see docs/rights.md.
    "MPL-2.0",
}


def fine(licence):
    """Every part joined by AND needs at least one licence we allow."""
    parts = re.split(r"\s+AND\s+(?![^(]*\))", licence.replace("/", " OR "))
    return all(any(x.strip(" ()") in ALLOWED for x in p.split(" OR ")) for p in parts)


root = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--offline", "--locked"],
    cwd=root, capture_output=True, check=True).stdout)
libraries = sorted({(p["name"], p["version"], p["license"] or "") for p in meta["packages"] if p["source"]})
bad = [f"{n} {v}: {l or 'no licence'}" for n, v, l in libraries if not fine(l)]
if bad:
    sys.exit("licences that need a decision:\n" + "\n".join(bad))
page = root / "docs/rights.md"
head, mark, old = page.read_text().partition("<!-- made by tools/rights.py -->\n")
assert mark, "the marker line is missing"
new = "".join(["| Library | Version | Licence |\n|---|---|---|\n"]
              + [f"| {n} | {v} | {l} |\n" for n, v, l in libraries])
if "--check" in sys.argv:
    sys.exit(None if new == old else "docs/rights.md is out of date: run tools/rights.py")
page.write_text(head + mark + new)
print(len(libraries), "libraries, all with an allowed licence")

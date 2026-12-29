#!/usr/bin/env python3
"""Cut an installed model into parts for the website, with a digest for each.
usage: tools/web-model.py MODEL_FOLDER OUT_FOLDER"""
import hashlib, json, pathlib, sys

PART = 24 << 20  # one file on Cloudflare may have 25 MiB
FILES = ["config.json", "tokenizer.json", "tokenizer_config.json", "model.safetensors"]
source, out = map(pathlib.Path, sys.argv[1:3])
# The words of Apache-2.0, for models that come without a copy of it.
TERMS = source.parent / "qwen3-0.6b" / "LICENSE"
out.mkdir(parents=True)
files, parts = [], []
for name in FILES:
    with open(source / name, "rb") as f:
        n = 0
        while piece := f.read(PART):
            digest = hashlib.sha256(piece).hexdigest()
            parts.append({"path": f"{digest[:32]}.bin", "size": len(piece), "sha256": digest})
            (out / parts[-1]["path"]).write_bytes(piece)
            n += 1
    files.append({"name": name, "size": (source / name).stat().st_size, "parts": n})
(out / "list.json").write_text(json.dumps({"files": files, "parts": parts}, indent=1) + "\n")
# Says where it is from and what we changed, as the licence asks.
made = json.loads((source / "manifest.json").read_text())
if made["license"] == "llama3.2":  # its terms ask for this exact file and these words
    (out / "Notice.txt").write_text("Llama 3.2 is licensed under the Llama 3.2 Community License, Copyright © Meta Platforms, Inc. All Rights Reserved.\n")
    assert (source / "LICENSE").exists(), "the Llama licence must be passed on with the model"
licence = (source / "LICENSE").read_text() if (source / "LICENSE").exists() else TERMS.read_text().split("APPENDIX:")[0].rstrip() + "\n"
where = made["source"].split(", ")[-1].removesuffix("/resolve").replace("built-in", "Langrad")
changed = " Changed by Langrad: its weights are stored in fewer bits." if made["name"].endswith("bit") else ""
(out / "LICENSE.txt").write_text(f"{made['name']}, from {where}, version {made['revision']}, under {made['license']}.{changed}\n\n{licence}")
print(f"{len(parts)} parts, {sum(f['size'] for f in files) / 1e6:.0f} MB")

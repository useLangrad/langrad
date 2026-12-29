#!/usr/bin/env python3
"""Cut an installed model into parts for the website, with a digest for each.
usage: tools/web-model.py MODEL_FOLDER OUT_FOLDER"""
import hashlib, json, pathlib, shutil, sys

PART = 24 << 20  # one file on Cloudflare may have 25 MiB
FILES = ["config.json", "tokenizer.json", "tokenizer_config.json", "model.safetensors"]
source, out = map(pathlib.Path, sys.argv[1:3])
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
shutil.copy(source / "LICENSE", out / "LICENSE.txt")
print(f"{len(parts)} parts, {sum(f['size'] for f in files) / 1e6:.0f} MB")

"""Record reference outputs for crates/engine/tests/reference.rs.

Development tool only; nothing in the product uses Python.
usage: python tools/reference.py MODEL_DIR > fixtures/qwen3-0.6b-reference.json
"""
import json, sys
import torch
from transformers import AutoModelForCausalLM, AutoTokenizer

path = sys.argv[1]
tok = AutoTokenizer.from_pretrained(path)
model = AutoModelForCausalLM.from_pretrained(path, dtype=torch.float32).eval()
texts = [
    "Hello, world!", "  leading and   inner spaces\n\n\ttabs\r\n", "fn main() { println!(\"{}\", 12345); }",
    "It's we'll THEY'RE 2026-12-27", "বাংলা ভাষায় একটি চিঠি", "e\u0301 café 中文 🚀👩‍💻", "", "a", "\n",
]
prompts = [
    "The capital of France is",
    "fn add(a: i32, b: i32) -> i32 {",
    "<|im_start|>user\nWrite a Rust function that returns the larger of two integers.<|im_end|>\n"
    "<|im_start|>assistant\n<think>\n\n</think>\n\n",
]
runs = []
for p in prompts:
    ids = tok(p, return_tensors="pt").input_ids
    with torch.no_grad():
        logits = model(ids).logits[0, -1]
        out = model.generate(ids, max_new_tokens=24, do_sample=False)
    top = torch.topk(logits, 10)
    runs.append({"prompt": p, "ids": ids[0].tolist(), "top_ids": top.indices.tolist(),
                 "top_logits": [round(v, 5) for v in top.values.tolist()],
                 "greedy": out[0, ids.shape[1]:].tolist()})
import transformers
json.dump({"reference": f"transformers {transformers.__version__}, torch {torch.__version__}, CPU float32",
           "tokenizer": [{"text": t, "ids": tok(t).input_ids} for t in texts], "runs": runs},
          sys.stdout, ensure_ascii=False, indent=1)
print()

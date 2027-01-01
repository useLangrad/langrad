#!/usr/bin/env python3
"""Writes site/newyear/models.json and the makers' marks in site/newyear/logos
from the model list of the AI Gateway of Vercel.

usage: python3 -I tools/newyear-models.py MODELS.json ICONS_FOLDER
  MODELS.json   what GET https://ai-gateway.vercel.sh/v1/models answers
  ICONS_FOLDER  the folder icons/ of the npm package @lobehub/icons-static-svg (MIT)
"""
import json, os, re, sys

models_file, icons = sys.argv[1], sys.argv[2]
root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "site", "newyear")
KINDS = ("language", "image", "video")
# maker in the list -> (name on the page, mark in the icon set)
MAKERS = {
    "openai": ("OpenAI", "openai"), "google": ("Google", "google"), "alibaba": ("Alibaba", "qwen"), "anthropic": ("Anthropic", "claude"),
    "spacexai": ("xAI", "xai"), "xai": ("xAI", "xai"), "meta": ("Meta", "meta"), "mistral": ("Mistral", "mistral"), "zai": ("Z.ai", "zai"),
    "deepseek": ("DeepSeek", "deepseek"), "bfl": ("Black Forest Labs", "bfl"), "bytedance": ("ByteDance", "bytedance"), "microsoft": ("Microsoft", "microsoft"),
    "klingai": ("Kling", "kling"), "recraft": ("Recraft", "recraft"), "cohere": ("Cohere", "cohere"), "minimax": ("MiniMax", "minimax"),
    "tencent": ("Tencent", "tencent"), "moonshotai": ("Moonshot AI", "moonshot"), "nvidia": ("NVIDIA", "nvidia"), "amazon": ("Amazon", "aws"),
    "perplexity": ("Perplexity", "perplexity"), "baseten": ("Baseten", "baseten"), "liquid": ("Liquid AI", "liquid"), "sakana": ("Sakana AI", "sakana"),
    "stepfun": ("StepFun", "stepfun"), "topaz": ("Topaz Labs", "topazlabs"), "xiaomi": ("Xiaomi", "xiaomimimo"), "inference-net": ("Inference.net", "inference"),
    "morph": ("Morph", "morph"), "upstage": ("Upstage", "upstage"), "fireworks": ("Fireworks", "fireworks"), "langchain": ("LangChain", "langchain"),
    "heygen": ("HeyGen", "heygen"), "elevenlabs": ("ElevenLabs", "elevenlabs"),
}

def mark(slug):
    """The coloured mark when the set has one, else the plain one drawn in white."""
    for name, white in ((f"{slug}-color.svg", False), (f"{slug}.svg", True)):
        path = os.path.join(icons, name)
        if os.path.exists(path):
            svg = open(path).read()
            if white: svg = svg.replace("currentColor", "#fff")
            return re.sub(r"<title>.*?</title>", "", svg)

def price(m):
    p = m.get("pricing") or {}
    if m["type"] == "language" and p.get("input") and p.get("output"):
        return f'${float(p["input"]) * 1e6:.2f} in, ${float(p["output"]) * 1e6:.2f} out for a million tokens'
    if m["type"] == "image":
        costs = [float(p["image"])] if p.get("image") else []
        costs += [float(t["cost"]) for t in p.get("image_dimension_quality_pricing") or [] if t.get("cost")]
        return f"from ${min(costs):.3f} a picture" if costs else ""
    if m["type"] == "video":
        secs = [float(t["cost_per_second"]) for t in p.get("video_duration_pricing") or [] if t.get("cost_per_second")]
        return f"from ${min(secs):.2f} a second" if secs else ""
    return ""

def about(text):
    text = re.sub(r"\s+", " ", text or "").strip()
    first = re.split(r"(?<=[.!?])\s", text)[0]
    return first if len(first) <= 200 else first[:197].rsplit(" ", 1)[0] + " …"

data = json.load(open(models_file))["data"]
out, makers, drawn = [], {}, 0
for m in data:
    if m.get("type") not in KINDS: continue
    who = m["id"].split("/")[0]
    name, slug = MAKERS.get(who, (who.replace("-", " ").title(), who))
    if who not in makers:
        svg = mark(slug)
        if svg: open(os.path.join(root, "logos", f"{who}.svg"), "w").write(svg); drawn += 1
        makers[who] = {"name": name, "logo": bool(svg)}
    text = m["type"] == "language"
    out.append({"id": m["id"], "name": m.get("name") or m["id"], "kind": m["type"], "maker": who, "about": about(m.get("description")),
                "price": price(m), **({"context": m["context_window"]} if text and m.get("context_window") else {}),
                **({"callable": False} if text and not price(m) else {}), "released": m.get("released") or 0,
                **({"seconds": m["video_capabilities"].get("supported_durations_seconds")} if (m.get("video_capabilities") or {}).get("supported_durations_seconds") else {})})
out.sort(key=lambda x: (-x["released"], x["id"]))
json.dump({"made": max(m.get("released") or 0 for m in data), "makers": makers, "models": out}, open(os.path.join(root, "models.json"), "w"), separators=(",", ":"), ensure_ascii=False)
kinds = {k: sum(1 for x in out if x["kind"] == k) for k in KINDS}
print(len(out), "models", kinds, "|", len(makers), "makers,", drawn, "with a mark | without:", sorted(k for k, v in makers.items() if not v["logo"]))

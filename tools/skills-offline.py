#!/usr/bin/env python3
"""The whole flow of skills with the network closed: make, try, turn on, chat,
export, add from a folder and from a file, erase. Adding from GitHub must fail.

    tools/skills-offline.py LANGRAD HOME FOLDER

LANGRAD is the program, HOME a fresh Langrad folder with the model qwen3-0.6b,
FOLDER holds `from-folder/SKILL.md` with one program beside it under
`from-folder/scripts/`. Prints what happened; docs/evidence has one run."""
import json, os, re, subprocess, sys, time, urllib.request, urllib.error
langrad, home, here, port = sys.argv[1], sys.argv[2], sys.argv[3], 4811
CLOSED = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))(allow network-outbound (remote unix-socket))'
probe = subprocess.run(["/usr/bin/sandbox-exec", "-p", CLOSED, "/usr/bin/nc", "-z", "-w", "3", "1.1.1.1", "443"], capture_output=True, text=True)
free = subprocess.run(["/usr/bin/nc", "-z", "-w", "3", "1.1.1.1", "443"], capture_output=True, text=True)
print(f"probe: nc to 1.1.1.1:443 without the profile: exit {free.returncode}; under the profile: exit {probe.returncode} {probe.stderr.strip()!r}")
app = subprocess.Popen(["/usr/bin/sandbox-exec", "-p", CLOSED, langrad, "app", "--no-open", "--port", str(port)], env={**os.environ, "LANGRAD_HOME": home}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
key = re.search(r"#([0-9a-f]+)", app.stdout.readline()).group(1)
def call(path, body):
    r = urllib.request.Request(f"http://127.0.0.1:{port}/api/{path}", data=json.dumps(body).encode(), headers={"x-langrad-key": key})
    try:
        with urllib.request.urlopen(r, timeout=1800) as a:
            return [json.loads(l) for l in a.read().decode().splitlines() if l.strip()]
    except urllib.error.HTTPError as e:
        return [{"refused": e.code, "said": e.read().decode()}]
def say(step, what):
    print(f"\n== {step}\n{what}", flush=True)
who = "model:qwen3-0.6b"
try:
    t0 = time.time()
    listed = call("skills", {"who": who})[0]
    say("open Skills", ", ".join(f"{s['title']} ({s['made_by']}, {s['tokens']} tokens)" for s in listed["skills"]))
    say("make", call("skill-save", {"name": "Pirate voice", "when": "Always", "what": "Begin every answer with the word Arrr."}))
    lines = call("skill-try", {"who": who, "skill": "pirate-voice", "question": "What is the capital of France?", "seed": 1})
    text = {}
    for l in lines:
        if "part" in l or "text" in l:
            text.setdefault(l.get("side", l.get("with", "")), []).append(l.get("text", l.get("part", "")))
    say(f"try (difference seen {time.time() - t0:.1f} s after opening Skills, model loaded cold)", json.dumps(lines[-3:], ensure_ascii=False)[:900] if not text else {k: "".join(v) for k, v in text.items()})
    sent = call("send", {"chat": None, "temporary": False, "who": who, "question": "What is the capital of Italy?", "again": False, "turns": [], "skills": ["pirate-voice"]})
    say("turn on and chat", json.dumps(sent[-2:], ensure_ascii=False)[:700])
    chat = next((l.get("chat") for l in reversed(sent) if l.get("chat")), None)
    say("skills of that chat", call("skills-of", {"chat": chat}) if chat else "no chat id in the answer")
    say("export", call("skill-export", {"name": "pirate-voice"}))
    seen = call("skill-look", {"address": os.path.join(here, "from-folder"), "who": who})[0]
    say("look at a folder", {k: seen.get(k) for k in ["name", "source", "license", "tokens", "came_with", "programs", "notices", "have", "refused"]})
    say("add it", call("skill-add", {"approval": seen["approval"]}))
    text = "---\nname: polite-replies\ndescription: Makes replies polite\n---\nEnd every answer with: Kind regards.\n"
    seen = call("skill-look", {"from": "file", "name": "SKILL.md", "text": text, "who": who})[0]
    say("look at a file", {k: seen.get(k) for k in ["name", "source", "tokens", "notices", "have"]})
    say("add it", call("skill-add", {"approval": seen["approval"]}))
    say("on disk", sorted(os.path.join(d, f)[len(home) + 1:] for d, _, fs in os.walk(os.path.join(home, "skills")) for f in fs))
    say("the program of the folder was not run", f"exists {os.path.join(here, 'ran')}: {os.path.exists(os.path.join(here, 'ran'))}")
    say("add from GitHub (must fail: the network is closed)", call("skill-look", {"address": "https://github.com/anthropics/skills/tree/main/skills/internal-comms", "who": who}))
    for name in ["pirate-voice", "meeting-notes", "polite-replies"]:
        say(f"erase {name}", call("skill-forget", {"name": name}))
    say("on disk after erasing", sorted(os.path.join(d, f)[len(home) + 1:] for d, _, fs in os.walk(os.path.join(home, "skills")) for f in fs))
    say("skills of that chat after erasing", call("skills-of", {"chat": chat}) if chat else "-")
finally:
    app.terminate()

"""Builds one ordered model on a rented machine: trains it with Langrad, tests
the finished file through Ollama, and hands it in. It ends when this is done.
Only what Python brings itself is used."""
import hashlib, json, os, re, shutil, subprocess, sys, time, urllib.error, urllib.request, zipfile
from pathlib import Path

SERVER, JOB = os.environ["LANGRAD_SERVER"], os.environ.pop("LANGRAD_JOB")
LANGRAD = os.environ.get("LANGRAD", "/opt/langrad/usr/bin/langrad")
WORK = Path(os.environ.get("LANGRAD_WORK", "/root/job"))
PORT = os.environ.get("LANGRAD_OLLAMA_PORT", "11499")
PART = 7_500_000
# Rounds through the examples. On the same ten questions 4 rounds got 8 right,
# the usual 8 rounds 5, and the untrained model 6.
PASSES = 4
OLLAMA = {**os.environ, "OLLAMA_HOST": f"127.0.0.1:{PORT}", "OLLAMA_MODELS": str(WORK / "ollama")}
HOME = {**os.environ, "LANGRAD_HOME": str(WORK / "home")}


def server(method, path, body=None, headers={}):
    """Asks the server, again when it or the network fails for a moment."""
    raw = body if isinstance(body, bytes) or body is None else json.dumps(body).encode()
    for wait in (3, 10, 30, 60, 120, None):
        try:
            ask = urllib.request.Request(f"{SERVER}/api/builder/{path}", raw, method=method,
                                         headers={"x-langrad-job": JOB, "user-agent": "langrad-builder", **headers})
            with urllib.request.urlopen(ask, timeout=280) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            why = e.read(300).decode(errors="replace")
            if wait is None or (e.code < 500 and e.code != 429):
                raise RuntimeError(f"the server answers {e.code} to {path}: {why}")
        except OSError as e:
            if wait is None:
                raise RuntimeError(f"the server does not answer: {e}")
        time.sleep(wait)


def run(*args, env=HOME, cwd=None):
    r = subprocess.run([str(a) for a in args], env=env, cwd=cwd, capture_output=True, text=True)
    if r.returncode:
        raise RuntimeError(f"{Path(str(args[0])).name} {args[1]}: {(r.stderr or r.stdout)[-400:]}")
    return r.stdout


def langrad(*args):
    return run(LANGRAD, *args)


def say(step):
    print(step, flush=True)
    server("POST", "step", {"step": step})


def export(job, name, trained):
    at = WORK / name
    shutil.rmtree(at, ignore_errors=True)
    langrad("export", *(["--worker", job["name"]] if trained else ["--model", job["model"]]), "--bits", job["bits"], "--out", at)
    text = re.sub(r'(?m)^SYSTEM """.*?"""\n', "", (at / "Modelfile").read_text(), flags=re.S)
    first, rest = text.split("\n", 1)
    assert first.startswith("FROM "), "the Modelfile has another shape"
    (at / "Modelfile").write_text(f'{first}\nSYSTEM """{job["about"]}"""\n{rest}')
    return at


def answers(job, at):
    """Asks the file the way the customer will: through Ollama, with the
    instructions inside the file."""
    log = open(WORK / "ollama.log", "ab")
    ollama = subprocess.Popen(["ollama", "serve"], env=OLLAMA, stdout=log, stderr=log)
    url = f"http://127.0.0.1:{PORT}/api/"
    try:
        for n in range(120):
            try:
                urllib.request.urlopen(url + "version", timeout=2)
                break
            except OSError:
                if n == 119:
                    raise RuntimeError("Ollama did not start")
                time.sleep(0.5)
        run("ollama", "create", "made", "-f", "Modelfile", env=OLLAMA, cwd=at)
        out = []
        for q in job["tests"]:
            ask = {"model": "made", "stream": False, "options": {"num_predict": 400}, "messages": [{"role": "user", "content": q}]}
            with urllib.request.urlopen(url + "chat", json.dumps(ask).encode(), timeout=300) as r:
                out.append(json.load(r)["message"]["content"][:2500])
        return out
    finally:
        ollama.terminate()
        ollama.wait()
        shutil.rmtree(WORK / "ollama", ignore_errors=True)


def measure(job, name, trained, general):
    at = export(job, name, trained)
    say("testing")
    given = answers(job, at)
    good = server("POST", "judge", {"answers": given})["good"]
    (WORK / f"{name}.answers.json").write_text(json.dumps([{"question": q, "given": a} for q, a in zip(job["tests"], given)], ensure_ascii=False, indent=1))
    print(name, good, "of", len(job["tests"]), general, flush=True)
    return {"at": at, "trained": trained, "good": good, "general": general}


def build(job):
    langrad("worker", "create", job["name"], "--model", job["model"])
    (WORK / "lessons.jsonl").write_text("\n".join(json.dumps(x) for x in job["lessons"]))
    langrad("examples", "add", job["name"], WORK / "lessons.jsonl")
    passed = lambda t: t["good"] >= job["least"] and not (t["general"] or {}).get("damaged")
    tries = []
    for n, rate in enumerate(("0.0001", "0.00003"), 1):
        say("training")
        out = langrad("teach", job["name"], "--learning-rate", rate, "--passes", PASSES, "--json")
        r = json.loads(out[out.index("{"):])
        langrad("keep", job["name"], r["version"])
        tries.append(measure(job, f"trained-{n}", True, r["general"]))
        if passed(tries[-1]):
            break
        # Built again once, from the untrained model and more gently.
        langrad("undo", job["name"])
    # Without training the file is the open model with instructions. It is
    # tested too, and wins when training did not help.
    tries.append(measure(job, "untrained", False, None))
    good = sorted((t for t in tries if passed(t)), key=lambda t: (-t["good"], not t["trained"]))
    best = good[0] if good else tries[0]
    g = best["general"]
    report = {"passed": bool(good), "trained": best["trained"], "good": best["good"], "tested": len(job["tests"]),
              "untrained": tries[-1]["good"], "examples": len(job["lessons"]), "base": job["model"], "bits": job["bits"],
              "general": {k: g[k] for k in ("before", "after", "total")} if g else None}
    return best["at"] if good else None, report


def readme(job, r):
    g = r["general"]
    general = f'  General questions: {g["before"]} of {g["total"]} right before training, {g["after"]} after\n' if g else ""
    made = f'It was trained on {r["examples"]} written examples.' if r["trained"] else \
        "Training did not make it better, so this is the open model with instructions for your task."
    warning = job["warning"] + "\n" if job["warning"] else ""
    return f"""{job["name"]}
A model made to order by Langrad: {job["title"]}

USE IT WITH OLLAMA
  1. Unpack this zip and open a terminal in its folder.
  2. ollama create {job["name"]} -f Modelfile
  3. ollama run {job["name"]}

USE IT IN THE LANGRAD APP
  langrad models add model.gguf --name {job["name"]} --license Apache-2.0
  The app does not read the instructions in the Modelfile.

HOW IT DID IN OUR TEST
  Its own task:      {r["good"]} of {r["tested"]} test questions answered well
  Same, untrained:   {r["untrained"]} of {r["tested"]}
{general}  A larger model wrote the questions and judged the answers, not a person.
  {made}

It is a small model. It makes mistakes and states wrong things with confidence.
{warning}
Made from {r["base"]} (Qwen3 by Alibaba Cloud), Apache License 2.0:
https://www.apache.org/licenses/LICENSE-2.0
"""


def send(job, at, report):
    say("sending")
    (at / "README.txt").write_text(readme(job, report))
    whole = WORK / "model.zip"
    with zipfile.ZipFile(whole, "w", zipfile.ZIP_STORED) as z:
        for f in ("model.gguf", "Modelfile", "README.txt"):
            z.write(at / f, f'{job["name"]}/{f}')
    digest, n = hashlib.sha256(), 0
    with open(whole, "rb") as f:
        while part := f.read(PART):
            digest.update(part)
            server("PUT", "part", part, {"x-part": str(n), "content-type": "application/octet-stream"})
            n += 1
    server("POST", "step", {"step": "ready", "report": report, "parts": n, "size": whole.stat().st_size, "sha256": digest.hexdigest()})


def main():
    job = server("GET", "job")
    WORK.mkdir(parents=True, exist_ok=True)
    (WORK / "manifest.json").write_text(json.dumps(job["manifest"]))
    copy = os.environ.get("LANGRAD_MODELS")  # a folder with the models, for a trial at home
    langrad("models", "import", "--manifest", WORK / "manifest.json", *(["--from", f'{copy}/{job["model"]}'] if copy else []))
    at, report = build(job)
    if at:
        send(job, at, report)
    else:
        server("POST", "step", {"step": "failed", "report": report})
    print(json.dumps(report), flush=True)


try:
    main()
except Exception as e:
    print("broken:", e, file=sys.stderr, flush=True)
    try:
        server("POST", "step", {"step": "broken", "why": str(e)[:400]})
    finally:
        sys.exit(1)

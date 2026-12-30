"""Runs one rental of a graphics card (langrad.com/gpu): fetches an open model
from Ollama, or teaches one the customer's examples with Langrad, then answers
their questions with it through Ollama until the paid minutes are over. The questions are fetched
from the server and the answers sent there; nothing can connect to this
machine. Only what Python brings itself is used."""
import hashlib, json, os, re, shutil, subprocess, sys, threading, time, urllib.error, urllib.request, zipfile
from pathlib import Path

SERVER, JOB = os.environ["LANGRAD_SERVER"], os.environ.pop("LANGRAD_JOB")
LANGRAD = os.environ.get("LANGRAD", "/opt/langrad/usr/bin/langrad")
WORK = Path(os.environ.get("LANGRAD_WORK", "/root/job"))
PORT = os.environ.get("LANGRAD_OLLAMA_PORT", "11499")
PART = 7_500_000
# Seconds kept free at the end of the paid time for loading the model.
RESERVE = 240
OLLAMA = {**os.environ, "OLLAMA_HOST": f"127.0.0.1:{PORT}", "OLLAMA_MODELS": str(WORK / "ollama")}
HOME = {**os.environ, "LANGRAD_HOME": str(WORK / "home")}
URL = f"http://127.0.0.1:{PORT}/api/"


def server(method, path, body=None, headers={}, waits=(3, 10, 30, 60, None)):
    """Asks the server, again when it or the network fails for a moment."""
    raw = body if isinstance(body, bytes) or body is None else json.dumps(body).encode()
    for wait in waits:
        try:
            ask = urllib.request.Request(f"{SERVER}/api/builder/{path}", raw, method=method,
                                         headers={"x-langrad-job": JOB, "user-agent": "langrad-builder", **headers})
            with urllib.request.urlopen(ask, timeout=120) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            why = e.read(300).decode(errors="replace")
            if wait is None or (e.code < 500 and e.code != 429):
                raise RuntimeError(f"the server answers {e.code} to {path}: {why}")
        except OSError as e:
            if wait is None:
                raise RuntimeError(f"the server does not answer: {e}")
        time.sleep(wait)


def run(*args, env=HOME, cwd=None, seconds=None):
    """Runs a program. Returns nothing when it took longer than `seconds`."""
    try:
        r = subprocess.run([str(a) for a in args], env=env, cwd=cwd, capture_output=True, text=True, timeout=seconds)
    except subprocess.TimeoutExpired:
        return None
    if r.returncode:
        raise RuntimeError(f"{Path(str(args[0])).name} {args[1]}: {(r.stderr or r.stdout)[-400:]}")
    return r.stdout


def langrad(*args, seconds=None):
    return run(LANGRAD, *args, seconds=seconds)


def step(name, **more):
    print(name, flush=True)
    return server("POST", "step", {"step": name, **more})


def teach(job, ends):
    """Teaches the examples. Returns the report, and whether a taught worker
    is there. Teaching that would not end in the paid time is stopped: then
    the open model is used as it is, and the report says so."""
    report = {"trained": False, "examples": len(job["lessons"]), "general": None, "why": ""}
    if not job["lessons"]:
        return report
    langrad("worker", "create", job["name"], "--model", job["model"])
    (WORK / "lessons.jsonl").write_text("\n".join(json.dumps(x) for x in job["lessons"]))
    langrad("examples", "add", job["name"], WORK / "lessons.jsonl")
    left = ends - time.time() - RESERVE
    out = langrad("teach", job["name"], "--json", seconds=left) if left > 60 else None
    if out is None:
        report["why"] = "Teaching did not fit into the paid minutes, so this is the open model as it is."
        return report
    r = json.loads(out[out.index("{"):])
    langrad("keep", job["name"], r["version"])
    g = r.get("general") or {}
    if all(isinstance(g.get(k), int) for k in ("before", "after", "total")):
        report["general"] = {k: g[k] for k in ("before", "after", "total")}
    report["device"] = str(r.get("device") or "")[:60]  # the graphics card, or "CPU"
    report["trained"] = True
    return report


def export(job, trained):
    at = WORK / "made"
    shutil.rmtree(at, ignore_errors=True)
    langrad("export", *(["--worker", job["name"]] if trained else ["--model", job["model"]]), "--bits", job["bits"], "--out", at)
    text = re.sub(r'(?m)^SYSTEM """.*?"""\n', "", (at / "Modelfile").read_text(), flags=re.S)
    first, rest = text.split("\n", 1)
    assert first.startswith("FROM "), "the Modelfile has another shape"
    (at / "Modelfile").write_text(f'{first}\nSYSTEM """{job["about"]}"""\n{rest}')
    return at


def readme(job, r):
    g = r["general"]
    general = f'General questions: {g["before"]} of {g["total"]} right before teaching, {g["after"]} after.\n' if g else ""
    return f"""{job["name"]}
Taught on a rented graphics card at langrad.com/gpu, with {r["examples"]} examples of your own.

USE IT WITH OLLAMA
  1. Unpack this zip and open a terminal in its folder.
  2. ollama create {job["name"]} -f Modelfile
  3. ollama run {job["name"]}

USE IT IN THE LANGRAD APP
  langrad models add model.gguf --name {job["name"]} --license Apache-2.0
  The app does not read the instructions in the Modelfile.

{general}Nobody tested what it learned. Try it with questions of your own.
It is a small model. It makes mistakes and states wrong things with confidence.

Made from {job["model"]} (Qwen3 by Alibaba Cloud), Apache License 2.0:
https://www.apache.org/licenses/LICENSE-2.0
"""


def send(job, at, report):
    """Hands in the taught model as a file to download, while questions are answered."""
    try:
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
        server("POST", "step", {"step": "file", "parts": n, "size": whole.stat().st_size, "sha256": digest.hexdigest()})
        print("file sent", flush=True)
    except Exception as e:  # the rental goes on without the download
        print("file not sent:", e, file=sys.stderr, flush=True)


def answer(messages):
    # A model that thinks first needs room for its thoughts and for the answer.
    ask = {"model": "made", "stream": False, "options": {"num_predict": 1500}, "messages": messages}
    with urllib.request.urlopen(URL + "chat", json.dumps(ask).encode(), timeout=170) as r:
        text = json.load(r)["message"]["content"]
    # What the model thought before it answered is not part of the answer.
    text = re.sub(r"(?s)<think>.*?(</think>|$)", "", text).strip()[:8000]
    return text or "(The model thought for too long and gave no answer. Ask in a simpler way.)"


def ollama():
    """Starts Ollama for this rental alone. Returns its process."""
    log = open(WORK / "ollama.log", "ab")
    process = subprocess.Popen(["ollama", "serve"], env=OLLAMA, stdout=log, stderr=log)
    for n in range(120):
        try:
            urllib.request.urlopen(URL + "version", timeout=2)
            return process
        except OSError:
            if n == 119:
                process.terminate()
                raise RuntimeError("Ollama did not start")
            time.sleep(0.5)


def serve():
    """Answers questions until the server says that the time is over."""
    while True:
        said = server("POST", "next", {}, waits=(2, 5, 15, 30, None))
        if said["left"] <= 0:
            return
        q = said["question"]
        if not q:
            time.sleep(1)
            continue
        try:
            text = answer(q["messages"])
        except Exception as e:
            print("no answer:", e, file=sys.stderr, flush=True)
            text = "(The model could not answer this. Ask again.)"
        server("POST", "said", {"n": q["n"], "answer": text})


def fetched(job):
    """A model of Ollama, as it is, with the customer's instructions. It is
    fetched before the paid minutes begin."""
    run("ollama", "pull", job["ollama"], env=OLLAMA)
    at = WORK / "made"
    at.mkdir(parents=True, exist_ok=True)
    (at / "Modelfile").write_text(f'FROM {job["ollama"]}\nSYSTEM """{job["about"]}"""\n')
    step("loading")
    return at, {"trained": False, "examples": 0, "general": None, "why": ""}


def made(job):
    """A model that Langrad can teach, taught the examples if there are any."""
    (WORK / "manifest.json").write_text(json.dumps(job["manifest"]))
    copy = os.environ.get("LANGRAD_MODELS")  # a folder with the models, for a trial at home
    langrad("models", "import", "--manifest", WORK / "manifest.json", *(["--from", f'{copy}/{job["model"]}'] if copy else []))
    # From here the paid minutes run.
    left = step("training" if job["lessons"] else "loading")["left"]
    report = teach(job, time.time() + left)
    return export(job, report["trained"]), report


def main():
    job = server("GET", "job")
    WORK.mkdir(parents=True, exist_ok=True)
    process = ollama()
    try:
        at, report = fetched(job) if job["ollama"] else made(job)
        run("ollama", "create", "made", "-f", "Modelfile", env=OLLAMA, cwd=at)
        answer([{"role": "user", "content": "Hello"}])  # loads the model, so that the first question is not slow
        step("open", report=report)
        sending = threading.Thread(target=send, args=(job, at, report), daemon=True) if report["trained"] else None
        if sending:
            sending.start()
        serve()
        if sending:
            sending.join(480)  # the file may still be on its way when the minutes are over
        step("over")
    finally:
        process.terminate()
        process.wait()
    print(json.dumps(report), flush=True)


try:
    main()
except Exception as e:
    print("broken:", e, file=sys.stderr, flush=True)
    try:
        server("POST", "step", {"step": "broken", "why": str(e)[:400]})
    finally:
        sys.exit(1)

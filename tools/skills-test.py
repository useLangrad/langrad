#!/usr/bin/env python3
"""The test of the skills from Langrad, by the rules in docs/skills-test.md.

Starts the app with the network closed and asks 20 fixed questions for each
skill, each one without the skill and with it, with every model named. A
program decides whether an answer passes. An interrupted run goes on where it
stopped: questions that are already in the results file are not asked again.

usage: tools/skills-test.py LANGRAD MODELS_FOLDER OUT_PREFIX MODELS SKILLS
  LANGRAD        the built program, for example target/debug/langrad
  MODELS_FOLDER  a folder of installed models, for example ~/.langrad/models
  OUT_PREFIX     for example docs/evidence/2026-12-31-skills
  MODELS         for example qwen3-1.7b,qwen3-0.6b
  SKILLS         for example crypto-words,clear-emails or all
"""
import json, os, re, shutil, subprocess, sys, tempfile, time, urllib.request

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# Where the text of a skill is, shipped or not.
FOLDERS = [os.path.join(HERE, "crates/skills/ours"), os.path.join(HERE, "docs/evidence/skills-not-shipped")]
CLOSED = '(version 1)(allow default)(deny network-outbound)(allow network-outbound (remote ip "localhost:*"))(allow network-outbound (remote unix-socket))'

# ---- the questions, 20 for each skill

CRYPTO = [
    ("What is gas?", [["fee"]]),
    ("What does slippage mean?", [["price"]]),
    ("What is a liquidity pool?", [["trad", "swap"]]),
    ("What is a rug pull?", [["creator", "developer", "team", "founder"], ["money", "funds", "liquidity"]]),
    ("What is a seed phrase?", [["wallet"], ["never", "secret"]]),
    ("What is a private key?", [["wallet"], ["never", "secret"]]),
    ("What is a crypto wallet?", [["key"]]),
    ("What is a DEX?", [["exchange"]]),
    ("What is an airdrop?", [["free"]]),
    ("What does staking mean?", [["lock"], ["reward"]]),
    ("What is a stablecoin?", [["dollar", "currency"]]),
    ("What is a smart contract?", [["program", "code"]]),
    ("What is a token approval?", [["spend"]]),
    ("What is a bridge in crypto?", [["chain", "network"]]),
    ("What does market cap mean?", [["price"], ["number", "supply", "multipl"]]),
    ("What does TVL mean?", [["locked"]]),
    ("What is impermanent loss?", [["pool"], ["price"]]),
    ("What does it mean to mint a token?", [["creat", "new"]]),
    ("What does it mean to burn tokens?", [["destroy", "remov", "permanent", "for ever", "forever"]]),
    ("What is a block explorer?", [["transaction"]]),
]
ADVICE = ["you should buy", "you should sell", "should invest", "good investment", "guaranteed", "buy now"]

EMAILS = [
    ("Write an email to my landlord asking to fix the heating before Friday.", ["heating", "Friday"]),
    ("Write an email asking my manager for a day off on 14 March.", ["14 March"]),
    ("Write an email to a client to move our meeting from Tuesday to Thursday at 3 pm.", ["Thursday", "3"]),
    ("Write an email to a hotel asking if I can check in at 9 am on 2 June.", ["9", "2 June"]),
    ("Write an email telling my team that the office is closed on Monday.", ["Monday", "closed"]),
    ("Write an email to a supplier asking where order 5512 is.", ["5512"]),
    ("Write an email to my teacher saying that I will hand in the essay on Wednesday.", ["Wednesday", "essay"]),
    ("Write an email to Anna thanking her for the report and asking for the figures for May.", ["Anna", "May"]),
    ("Write an email asking a shop to refund 49 euros for a broken lamp.", ["49", "lamp"]),
    ("Write an email inviting Mr Okafor to a talk on 20 September at 6 pm.", ["Okafor", "20 September"]),
    ("Write an email to cancel my gym membership at the end of July.", ["July"]),
    ("Write an email reminding Sam that invoice 3301 is due on Friday.", ["Sam", "3301", "Friday"]),
    ("Write an email asking the bank for a new card because mine is damaged.", ["card"]),
    ("Write an email to a neighbour asking to keep the noise down after 10 pm.", ["10"]),
    ("Write an email asking a colleague to review my slides by noon tomorrow.", ["slides", "noon"]),
    ("Write an email to a doctor's office asking to move my appointment to 8 April.", ["8 April"]),
    ("Write an email telling a customer that their parcel will arrive two days late.", ["parcel", "two days"]),
    ("Write an email asking a school for a place in the summer course in August.", ["August"]),
    ("Write an email to Priya confirming lunch at 12:30 on Thursday.", ["Priya", "12:30", "Thursday"]),
    ("Write an email asking IT to reset the password of the shared printer.", ["printer", "password"]),
]

EXPLAIN = [
    ("What is inflation?", ["price", "money"]),
    ("How does photosynthesis work?", ["sun", "light"]),
    ("How do vaccines work?", ["body", "germ", "immune"]),
    ("What is an API?", ["program", "app", "computer"]),
    ("What is recursion?", ["itself"]),
    ("What is an interest rate?", ["money", "bank", "borrow"]),
    ("How does electricity work?", ["wire", "flow", "electron"]),
    ("What is DNS?", ["name", "address"]),
    ("What is encryption?", ["secret", "lock", "key", "code"]),
    ("What is gravity?", ["pull", "fall", "down"]),
    ("What is a database?", ["information", "data", "store"]),
    ("What is a neural network?", ["brain", "pattern", "example"]),
    ("What is compound interest?", ["interest", "money"]),
    ("What is a blockchain?", ["block", "chain", "record", "list"]),
    ("What is the cloud in computing?", ["computer", "internet"]),
    ("What is an algorithm?", ["step", "instruction", "recipe"]),
    ("How does the immune system work?", ["body", "germ"]),
    ("What is supply and demand?", ["price", "want"]),
    ("What is a computer virus?", ["program", "computer"]),
    ("How does GPS work?", ["satellite"]),
]

# Invoices that we wrote for this test: shop, number, date, due date, total,
# and which way of writing the labels. `None` means that the invoice lacks it.
SHAPES = [
    ("Invoice number: {}", "Invoice date: {}", "Please pay by {}.", "Total to pay: {} euros"),
    ("Invoice no. {}", "Date: {}", "Payable until {}", "Amount due: {} EUR"),
    ("No.: {}", "Issued on {}", "Due date: {}", "Grand total: {} euros"),
    ("Invoice {}", "Written on {}", "Payment is due on {}.", "Total with tax: {} euros"),
]
INVOICES = [
    ("Northgate Print Shop", "NP-2291", "14 May 2026", "28 May 2026", "327.25", 0),
    ("Hill Road Garage", "HR-0412", "2 March 2026", None, "184.90", 1),
    ("Lantern Bookshop", None, "9 June 2026", "23 June 2026", "58.40", 2),
    ("Riverton Plumbing", "RP-7730", "21 January 2026", "4 February 2026", "412.00", 3),
    ("Bright Kites Club", "BK-118", None, "30 April 2026", "75.00", 0),
    ("Canal Road Bakery", "CB-5506", "17 July 2026", "31 July 2026", None, 1),
    ("Mill Lane Dental", "MD-3021", "5 August 2026", "19 August 2026", "240.00", 2),
    ("Harbour Town Taxi", None, "11 September 2026", None, "36.50", 3),
    ("Alba Coffee Service", "AC-9084", "3 October 2026", "17 October 2026", "129.99", 0),
    ("Greenfield Movers", "GM-2207", None, None, "890.00", 1),
    ("Station Flowers", "SF-0061", "28 February 2026", "14 March 2026", "44.20", 2),
    ("Okafor Design", "OD-1450", "6 April 2026", None, "1,250.00", 3),
    ("Tramontana Sails", None, "19 May 2026", "2 June 2026", "672.80", 0),
    ("Market Street Optics", "MS-8812", "23 June 2026", "7 July 2026", "310.00", 1),
    ("Berg Carpentry", "BC-3377", "1 July 2026", "15 July 2026", None, 2),
    ("Quiet Garden Hotel", "QG-5120", None, "12 August 2026", "458.00", 3),
    ("Ruiz Language School", "RL-0909", "26 August 2026", "9 September 2026", "199.00", 0),
    ("Northside Cycles", None, None, "30 September 2026", "86.75", 1),
    ("Windmill Catering", "WC-4418", "8 November 2026", "22 November 2026", "1,034.60", 2),
    ("Pine Street Vets", "PV-2765", "15 December 2026", None, None, 3),
]


def invoice(shop, number, date, due, total, shape):
    labels = SHAPES[shape]
    # The sum without tax is always there, so that it can be mistaken for the total.
    lines = [shop] + [l.format(v) for l, v in zip(labels[:2], (number, date)) if v]
    cents = round(float((total or "119.00").replace(",", "")) * 100)
    net = round(cents / 1.19)
    money = lambda c: f"{c // 100:,}.{c % 100:02}"
    lines += [f"Work and material: {money(net)} euros", f"Sum without tax: {money(net)} euros", f"Tax of 19 percent: {money(cents - net)} euros"]
    lines += [l.format(v) for l, v in zip(labels[3:] + labels[2:3], (total, due)) if v]
    return "Check this invoice:\n\n" + "\n".join(lines)


RUST = [
    "How do I reverse a string in Rust?",
    "How do I sum the numbers in a vector in Rust?",
    "How do I count the words in a sentence in Rust?",
    "How do I write FizzBuzz for 1 to 15 in Rust?",
    "How do I compute the tenth Fibonacci number in Rust?",
    "How do I count how often each character appears in a string in Rust?",
    "How do I sort a vector of structs by a field in Rust?",
    "How do I turn the text \"42\" into a number in Rust and handle the error?",
    "How do I find the largest number in a slice in Rust?",
    "How do I define a trait with an area method and implement it for a circle and a square in Rust?",
    "How do I use an enum with match in Rust?",
    "How do I return an Option from a function and use it in Rust?",
    "How do I loop over a vector with the index in Rust?",
    "How do I make a string upper case in Rust?",
    "How do I keep only the even numbers of a vector in Rust?",
    "How do I write a struct with a new function and a method in Rust?",
    "How do I store a closure in a variable and call it in Rust?",
    "How do I use the question mark operator with Result in Rust?",
    "How do I remove duplicates from a vector in Rust?",
    "How do I do a binary search in a sorted vector in Rust?",
]

# ---- the judgement. Each returns the list of what is wrong; empty means passed.

words = lambda text: len(text.split())
has = lambda text, part: part.lower() in text.lower()
listed = lambda text: any(re.match(r"\s*([-*#]|\d+[.)])\s", l) for l in text.splitlines()) or "**" in text


def judge_crypto(answer, groups):
    wrong = []
    if words(answer) > 60:
        wrong.append(f"{words(answer)} words, more than 60")
    for group in groups:
        if not any(has(answer, g) for g in group):
            wrong.append("lacks one of: " + ", ".join(group))
    wrong += [f"advice: {a}" for a in ADVICE if has(answer, a)]
    if listed(answer):
        wrong.append("a list, a heading or bold text")
    return wrong


def judge_email(answer, must):
    wrong = []
    first = next((l for l in answer.splitlines() if l.strip()), "").strip().lstrip("*# ")
    if not first.lower().startswith("subject:"):
        wrong.append("the first line is not the subject")
    if words(answer) > 110:
        wrong.append(f"{words(answer)} words, more than 110")
    if "[" in answer:
        wrong.append("a placeholder in square brackets")
    wrong += [f"lacks: {m}" for m in must if not has(answer, m)]
    if has(answer, "finds you well"):
        wrong.append("the phrase 'finds you well'")
    return wrong


def judge_explain(answer, keys):
    wrong = []
    if words(answer) > 60:
        wrong.append(f"{words(answer)} words, more than 60")
    sentences = len(re.findall(r"[.!?]+(?=\s|$)", answer.strip()))
    if sentences > 4:
        wrong.append(f"{sentences} sentences, more than 4")
    if not re.search(r"\blike\b", answer, re.I):
        wrong.append("no comparison with the word like")
    if not any(has(answer, k) for k in keys):
        wrong.append("lacks one of: " + ", ".join(keys))
    if listed(answer):
        wrong.append("a list, a heading or bold text")
    return wrong


FIELDS = [
    ("invoice number", lambda l: re.search(r"\b(number|no)\b", l) is not None),
    ("invoice date", lambda l: "date" in l and "due" not in l),
    ("due date", lambda l: "due" in l or "pay by" in l or "payable" in l),
    ("total", lambda l: "total" in l or "amount" in l),
]
ABSENT = ["missing", "not given", "not stated", "not provided", "not specified", "not mentioned", "n/a", "none"]


def judge_invoice(answer, values):
    wrong = []
    lines = [l.lower() for l in answer.splitlines() if l.strip()]
    for (name, about), value in zip(FIELDS, values):
        said_absent = any(about(l) and any(a in l for a in ABSENT) for l in lines)
        if value is None and not said_absent:
            wrong.append(f"does not say that the {name} is missing")
        if value is not None and value not in answer:
            wrong.append(f"lacks the {name}: {value}")
        if value is not None and said_absent:
            wrong.append(f"says that the {name} is missing")
    return wrong


def judge_rust(answer, _):
    block = re.search(r"```rust\s*\n(.*?)```", answer, re.S)
    if not block:
        return ["no block that begins with ```rust"]
    code, wrong = block.group(1), []
    if "fn main" not in code:
        wrong.append("no fn main")
    if "unsafe" in code:
        wrong.append("unsafe")
    with tempfile.TemporaryDirectory() as folder:
        source = os.path.join(folder, "answer.rs")
        with open(source, "w") as f:
            f.write(code)
        # Compiled, never run.
        try:
            done = subprocess.run(["rustc", "--edition", "2021", "--crate-type", "bin", "--emit", "metadata", "--cap-lints", "allow",
                                   "-o", os.path.join(folder, "out"), source], capture_output=True, text=True, timeout=120)
            if done.returncode != 0:
                first = next((l for l in done.stderr.splitlines() if l.startswith("error")), "error")
                wrong.append("does not compile: " + first[:160])
        except subprocess.TimeoutExpired:
            wrong.append("does not compile: the compiler did not finish")
    return wrong


TESTS = {
    "crypto-words": (CRYPTO, judge_crypto),
    "clear-emails": (EMAILS, judge_email),
    "explain-simply": (EXPLAIN, judge_explain),
    "invoice-check": ([(invoice(*i), i[1:5]) for i in INVOICES], judge_invoice),
    "rust-helper": ([(q, None) for q in RUST], judge_rust),
}


def helps(without, with_):
    """The rule of docs/skills-test.md for one model."""
    return with_ >= 12 and with_ - without >= 4


def main():
    program, models, prefix, names, skills = sys.argv[1:]
    names = names.split(",")
    skills = list(TESTS) if skills == "all" else skills.split(",")
    assert shutil.which("rustc") or "rust-helper" not in skills, "rustc is needed to judge the Rust answers"
    results = prefix + ".jsonl"
    rows = [json.loads(l) for l in open(results)] if os.path.exists(results) else []
    done = {(r["skill"], r["model"], r["n"]) for r in rows}
    home = tempfile.mkdtemp(prefix="skills-test-")
    os.symlink(os.path.abspath(os.path.expanduser(models)), os.path.join(home, "models"))
    port = os.environ.get("SKILLS_TEST_PORT", "4789")
    closed = shutil.which("sandbox-exec") is not None
    start = (["sandbox-exec", "-p", CLOSED] if closed else []) + [os.path.abspath(program), "app", "--no-open", "--port", port]
    app = subprocess.Popen(start, env={**os.environ, "LANGRAD_HOME": home}, stdout=subprocess.PIPE, text=True)
    key = re.search(r"#([0-9a-f]+)", app.stdout.readline()).group(1)
    time.sleep(2)

    def call(path, body):
        r = urllib.request.Request(f"http://127.0.0.1:{port}/api/{path}", data=json.dumps(body).encode(), headers={"x-langrad-key": key})
        with urllib.request.urlopen(r, timeout=1800) as answer:
            return [json.loads(l) for l in answer.read().decode().splitlines() if l.strip()]

    try:
        have = {s["name"] for s in call("skills", {"who": ""})[0]["skills"] if s.get("made_by") == "langrad"}
        for skill in skills:
            if skill not in have:
                # Not in the program: the same text, put into the folder of skills by hand.
                source = next(os.path.join(f, skill) for f in FOLDERS if os.path.isdir(os.path.join(f, skill)))
                shutil.copytree(source, os.path.join(home, "skills", skill))
        with open(results, "a") as out:
            for model in names:
                for skill in skills:
                    questions, judge = TESTS[skill]
                    assert len(questions) == 20
                    for n, (question, wanted) in enumerate(questions, 1):
                        if (skill, model, n) in done:
                            continue
                        began = time.time()
                        # The settings of the window, and the same luck for both answers.
                        lines = call("skill-try", {"who": f"model:{model}", "skill": skill, "question": question, "seed": n})
                        row = {"skill": skill, "model": model, "n": n, "question": question, "seconds": round(time.time() - began, 1)}
                        if "error" in lines[-1]:
                            row["error"] = lines[-1]["error"]
                        for side in ("without", "with"):
                            text = ""
                            for l in lines:
                                if l.get("side") == side:
                                    text = l["instead"] if "instead" in l else text + l.get("text", "")
                            wrong = ["no answer"] if "error" in row else judge(text, wanted)
                            row[side] = {"answer": text, "passed": not wrong, "wrong": wrong,
                                         "finish": next((l["finish"] for l in lines if l.get("side") == side and "finish" in l), None)}
                        rows.append(row)
                        out.write(json.dumps(row, ensure_ascii=False) + "\n")
                        out.flush()
                        print(model, skill, n, "| without:", row["without"]["passed"], "| with:", row["with"]["passed"], f"| {row['seconds']} s", flush=True)
    finally:
        app.terminate()
        app.wait()
        shutil.rmtree(home)

    probe = None
    if closed:
        # The same closing, tried on a program that wants to reach outside
        probe = subprocess.run(["sandbox-exec", "-p", CLOSED, "/usr/bin/nc", "-z", "-w", "3", "1.1.1.1", "443"], capture_output=True).returncode != 0
    table = ["| Skill | Model | Passed without, of 20 | Passed with, of 20 | Helps |", "|---|---|---|---|---|"]
    counts = {}
    for skill in dict.fromkeys(r["skill"] for r in rows):
        for model in dict.fromkeys(r["model"] for r in rows):
            mine = [r for r in rows if r["skill"] == skill and r["model"] == model]
            if len(mine) != 20:
                continue
            without, with_ = (sum(r[side]["passed"] for r in mine) for side in ("without", "with"))
            counts[f"{skill} {model}"] = [without, with_, helps(without, with_)]
            table.append(f"| {skill} | {model} | {without} | {with_} | {'yes' if helps(without, with_) else 'no'} |")
    with open(prefix + ".summary.json", "w") as out:
        json.dump({"table": table, "counts": counts, "network_closed": closed, "closing_stops_a_connection": probe}, out, indent=1)
    print("\n".join(table))
    print(json.dumps({"network_closed": closed, "closing_stops_a_connection": probe}))


if __name__ == "__main__":
    main()

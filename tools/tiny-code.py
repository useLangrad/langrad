#!/usr/bin/env python3
"""More training data for Langrad's own small model: thousands of different
small Rust functions, each built at random from parts, with one bug put in.

Learning a few kinds of function by heart is not enough; with every function
new, the model has to read the code and find what is wrong. rustc runs every
correct function to get the expected results, and every bug must fail the test
that is shown with it.

Development tool only; nothing in the product uses Python.
usage: python3 tools/tiny-code.py OUT_FOLDER [FUNCTIONS]
writes code-train.jsonl ({"question", "answer"}) and code-exam.jsonl (bug
tasks from functions that training never shows)
"""
import json, os, random, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

R = random.Random(7_202_612)

VERBS = ["count", "sum", "find", "score", "measure", "total", "pick", "check", "rate", "weigh",
         "tally", "compute", "get", "mix", "scan", "fold", "grade", "track", "test", "judge"]
NOUNS = ["items", "values", "steps", "points", "gaps", "runs", "peaks", "marks", "hits", "parts",
         "cells", "nums", "pairs", "words", "chars", "spots", "bits", "tiles", "rows", "bonus"]
NUMS = ["a", "b", "c", "x", "y", "n", "m", "k", "lo", "hi", "left", "right", "base", "limit", "step"]
LISTS = ["v", "xs", "values", "items", "nums", "list", "data", "scores"]
TEXTS = ["s", "text", "word", "line", "input", "name"]


def fname():
    return f"{R.choice(VERBS)}_{R.choice(NOUNS)}"


def const(lo=1, hi=9):
    return str(R.randint(lo, hi))


def expr(vars_, depth=2):
    """A whole-number expression over `vars_`, small enough not to overflow."""
    if depth == 0 or R.random() < 0.3:
        return R.choice(vars_) if R.random() < 0.7 else const()
    a, b = expr(vars_, depth - 1), expr(vars_, depth - 1)
    kind = R.random()
    if kind < 0.3:
        return f"{a} + {b}"
    if kind < 0.5:
        return f"{a} - {b}"
    if kind < 0.62:
        return f"({a}) * {const(2, 4)}"
    if kind < 0.72:
        return f"({a}) % {const(2, 7)}"
    if kind < 0.82:
        return f"({a}).max({b})"
    if kind < 0.9:
        return f"({a}).min({b})"
    return f"({a} - {b}).abs()"


def cond(vars_):
    a = R.choice(vars_)
    op = R.choice([">", "<", ">=", "<=", "==", "!="])
    b = R.choice([v for v in vars_ if v != a] + [const(0, 9)]) if R.random() < 0.6 else const(0, 9)
    c = f"{a} {op} {b}"
    if R.random() < 0.2:
        c = f"{a} % 2 == {R.choice('01')}"
    if R.random() < 0.15:
        c = f"{c} {R.choice(['&&', '||'])} {cond(vars_) if R.random() < 0.3 else R.choice(vars_) + ' > ' + const(0, 5)}"
    return c


def scalar_fn():
    k = R.randint(1, 3)
    ps = R.sample(NUMS, k)
    lines, vars_ = [], list(ps)
    for _ in range(R.randint(0, 2)):
        t = R.choice(["t", "u", "w", "d", "r"])
        if t in vars_:
            continue
        lines.append(f"let {t} = {expr(vars_)};")
        vars_.append(t)
    if R.random() < 0.6:
        lines.append(f"if {cond(vars_)} {{\n        {expr(vars_)}\n    }} else {{\n        {expr(vars_)}\n    }}")
    else:
        lines.append(expr(vars_, 3))
    gen = lambda: [R.randint(-20, 20) for _ in ps]
    return ps, [(p, "i64") for p in ps], "i64", "\n    ".join(lines), gen


def fold_fn():
    v, x = R.choice(LISTS), R.choice(["x", "item", "value", "n"])
    extra = [p for p in R.sample(["k", "limit", "t"], R.randint(0, 1))]
    vars_ = [x] + extra
    init = R.choice(["0", "0", "1", "-1", f"{v}.len() as i64"])
    update = R.choice([f"acc + {x}", "acc + 1", f"acc.max({x})", f"acc.min({x})", f"acc + {x} * {x}",
                       f"acc - {x}", f"acc + ({x}).abs()", f"acc * 2 + {x} % 3"])
    if R.random() < 0.7:
        body = f"let mut acc = {init};\n    for &{x} in {v} {{\n        if {cond(vars_)} {{\n            acc = {update};\n        }}\n    }}\n    acc"
    else:
        other = R.choice(["acc - 1", "acc", f"acc - {x}"])
        body = (f"let mut acc = {init};\n    for &{x} in {v} {{\n        if {cond(vars_)} {{\n            acc = {update};\n"
                f"        }} else {{\n            acc = {other};\n        }}\n    }}\n    acc")
    params = [(v, "&[i64]")] + [(e, "i64") for e in extra]
    gen = lambda: [[R.randint(-9, 9) for _ in range(R.randint(0, 7))]] + [R.randint(-5, 5) for _ in extra]
    return [v] + extra, params, "i64", body, gen


def pairs_fn():
    v = R.choice(LISTS)
    i = R.choice(["i", "j", "at"])
    a, b = f"{v}[{i}]", f"{v}[{i} - 1]"
    test = R.choice([f"{a} > {b}", f"{a} < {b}", f"{a} == {b}", f"{a} >= {b}", f"({a} - {b}).abs() > {const(1, 4)}"])
    kind = R.random()
    if kind < 0.5:
        body = f"let mut count = 0;\n    for {i} in 1..{v}.len() {{\n        if {test} {{\n            count += 1;\n        }}\n    }}\n    count"
        ret = "usize"
    elif kind < 0.8:
        body = f"for {i} in 1..{v}.len() {{\n        if {test} {{\n            return Some({i});\n        }}\n    }}\n    None"
        ret = "Option<usize>"
    else:
        body = f"let mut best = 0;\n    for {i} in 1..{v}.len() {{\n        if {test} {{\n            best = best.max({a} - {b});\n        }}\n    }}\n    best"
        ret = "i64"
    gen = lambda: [[R.randint(-6, 6) for _ in range(R.randint(0, 7))]]
    return [v], [(v, "&[i64]")], ret, body, gen


def iter_fn():
    v, x = R.choice(LISTS), R.choice(["x", "n", "e"])
    keep = cond([x])
    change = expr([x], 1)
    end = R.choice(["sum::<i64>()", "count()", "max()", "min()", "collect()", "last()", "next()"])
    ret = {"sum::<i64>()": "i64", "count()": "usize", "max()": "Option<i64>", "min()": "Option<i64>",
           "collect()": "Vec<i64>", "last()": "Option<i64>", "next()": "Option<i64>"}[end]
    chain = f"{v}.iter().copied()"
    if R.random() < 0.8:
        chain += f".filter(|&{x}| {keep})"
    if end != "count()" and R.random() < 0.7:
        chain += f".map(|{x}| {change})"
    if R.random() < 0.15:
        chain += f".{R.choice(['skip', 'take'])}({const(1, 3)})"
    gen = lambda: [[R.randint(-9, 9) for _ in range(R.randint(0, 7))]]
    return [v], [(v, "&[i64]")], ret, f"{chain}.{end}", gen


CHAR_TESTS = ["c.is_alphabetic()", "c.is_ascii_digit()", "c.is_uppercase()", "c.is_lowercase()", "c == ' '",
              "c == 'a'", "c == 'e'", "\"aeiou\".contains(c)", "c.is_whitespace()", "c != 'x'"]
WORDS = ["Hello World", "rust 2024", "a b  c", "AbC dEf", "zebra", "", "12 apples", "x-y-z", "see you, later", "MiXeD 9"]


def text_fn():
    s = R.choice(TEXTS)
    t = R.choice(CHAR_TESTS)
    kind = R.random()
    if kind < 0.3:
        body, ret = f"{s}.chars().filter(|&c| {t}).count()", "usize"
    elif kind < 0.5:
        m = R.choice(["c.to_ascii_uppercase()", "c.to_ascii_lowercase()", "'_'", "'*'"])
        body, ret = f"{s}.chars().map(|c| if {t} {{ {m} }} else {{ c }}).collect()", "String"
    elif kind < 0.65:
        body, ret = f"{s}.chars().position(|c| {t})", "Option<usize>"
    elif kind < 0.8:
        sep = R.choice(["' '", "','", "'-'"])
        body, ret = f"{s}.split({sep}).filter(|w| !w.is_empty()).count()", "usize"
    else:
        body = (f"let mut run = 0;\n    let mut best = 0;\n    for c in {s}.chars() {{\n        if {t} {{\n            run += 1;\n"
                f"            best = best.max(run);\n        }} else {{\n            run = 0;\n        }}\n    }}\n    best")
        ret = "usize"
    gen = lambda: [R.choice(WORDS)]
    return [s], [(s, "&str")], ret, body, gen


def loop_fn():
    n = R.choice(NUMS[:8])
    k = const(1, 5)
    step = R.choice([f"{n} - {const(1, 3)}", f"{n} / 2", f"{n} / {const(2, 3)}"])
    count = R.choice(["steps += 1;", f"steps += {n} % {const(2, 4)};", "steps += 2;"])
    # The loop has a fixed end, so that no bug can make it run forever.
    body = (f"let mut {n} = {n};\n    let mut steps = 0;\n    for _ in 0..100 {{\n        if {n} <= {k} {{\n            break;\n        }}\n"
            f"        {n} = {step};\n        {count}\n    }}\n    steps")
    gen = lambda: [R.randint(0, 60)]
    return [n], [(n, "i64")], "i64", body, gen


SHAPES = [(scalar_fn, 3), (fold_fn, 3), (pairs_fn, 2), (iter_fn, 3), (text_fn, 2), (loop_fn, 1)]


def make():
    make_shape = R.choices([s for s, _ in SHAPES], [w for _, w in SHAPES])[0]
    names, params, ret, body, gen = make_shape()
    name = fname()
    sig = f"pub fn {name}({', '.join(f'{p}: {t}' for p, t in params)}) -> {ret}"
    return dict(name=name, params=params, ret=ret, code=f"{sig} {{\n    {body}\n}}\n", gen=gen,
                shape=make_shape.__name__)


def rust(v, t):
    if t == "&str":
        return json.dumps(v)
    if t == "&[i64]":
        return "&[" + ", ".join(map(str, v)) + "]"
    return str(v)


# Small changes that make bugs: (pattern, replacements). A changed number is
# not among them: one failing test cannot tell what the number was.
MUTATIONS = [
    (r"(?<![<>=!&|+\-*/%]) \+ (?!=)", [" - ", " * "]), (r" - (?!=)", [" + "]), (r" \* ", [" + "]),
    (r" > ", [" < ", " >= "]), (r" < ", [" > ", " <= "]), (r" >= ", [" > ", " < "]), (r" <= ", [" < ", " > "]),
    (r" == ", [" != "]), (r" != ", [" == "]), (r" && ", [" || "]), (r" \|\| ", [" && "]),
    (r"\.max\(", [".min("]), (r"\.min\(", [".max("]), (r"\b1\.\.", ["0..", "2.."]), (r"\b0\.\.", ["1.."]),
    (r"\bSome\((\w+)\)", None), (r"= 0;", ["= 1;"]), (r"= 1;", ["= 0;"]),
    (r"\.count\(\)", [".count() + 1"]), (r"\.is_uppercase\(\)", [".is_lowercase()"]),
    (r"\.is_lowercase\(\)", [".is_uppercase()"]), (r"\.skip\(", [".take("]), (r"\.take\(", [".skip("]),
    (r"\.max\(\)", [".min()"]), (r"\.min\(\)", [".max()"]), (r"\.last\(\)", [".next()"]), (r"\.next\(\)", [".last()"]),
    (r"run = 0;", ["run = 1;"]), (r"\[(\w+) - 1\]", None), (r"% 2 == 0", ["% 2 == 1"]), (r"% 2 == 1", ["% 2 == 0"]),
]


def mutants(code):
    """Every single change of the list above, as new code."""
    head, body = code.split("{", 1)
    out = set()
    for pat, reps in MUTATIONS:
        for m in re.finditer(pat, body):
            if reps is None:
                g = m.group(1) if m.groups() else m.group(0)
                if pat.startswith(r"\bSome"):
                    new = [body[:m.start()] + f"Some({g} + 1)" + body[m.end():]]
                else:
                    new = [body[:m.start()] + f"[{g}]" + body[m.end():], body[:m.start()] + f"[{g} + 1]" + body[m.end():]]
            else:
                new = [body[:m.start()] + r + body[m.end():] for r in reps]
            for n in new:
                if n != body:
                    out.add(head + "{" + n)
    return sorted(out)


def limited(code):
    """The same code, but a loop that never ends panics. Only for checking."""
    return re.sub(r"( *)(while [^{\n]*\{\n)", r"\1let mut fuel = 0;\n\1\2\1    fuel += 1;\n"
                  r"\1    if fuel > 10_000 {\n\1        panic!(\"endless\");\n\1    }\n", code)


SHOW = """fn show(i: usize, j: usize, f: &(dyn Fn() -> String + std::panic::RefUnwindSafe)) {
    println!("{i} {j} {}", std::panic::catch_unwind(f).unwrap_or("PANIC".into()));
}
fn main() {
    std::panic::set_hook(Box::new(|_| {}));
"""


def call(f, args):
    return f"{f['name']}({', '.join(rust(x, t) for x, (_, t) in zip(args, f['params']))})"


def evaluate(jobs):
    """Run each (function, code) on the function's inputs. Gives what every
    call returns, or None for code that does not compile."""
    parts = []
    for i, (f, code) in enumerate(jobs):
        shows = "".join(f'    super::show({i}, {j}, &|| format!("{{:?}}", {call(f, a)}));\n' for j, a in enumerate(f["inputs"]))
        parts.append(f"#[allow(unused)]\nmod m{i} {{\n{limited(code)}pub fn run() {{\n{shows}}}\n}}\n")
    bad = set()
    with tempfile.TemporaryDirectory() as tmp:
        path, exe = os.path.join(tmp, "all.rs"), os.path.join(tmp, "all")
        # Each round leaves out the code that rustc complained about; later
        # stages of the compiler can find more.
        for _ in range(6):
            owner, text = [], []
            for i, p in enumerate(parts):
                if i not in bad:
                    text.append(p)
                    owner += [i] * p.count("\n")
            runs = "".join(f"    m{i}::run();\n" for i in range(len(parts)) if i not in bad)
            with open(path, "w") as w:
                w.write("".join(text) + SHOW + runs + "}\n")
            r = subprocess.run(["rustc", "--edition", "2024", "-A", "warnings", "-C", "debug-assertions=on",
                                "--error-format=short", "-o", exe, path], capture_output=True, text=True)
            if r.returncode == 0:
                break
            lines = [int(n) for n in re.findall(r"all\.rs:(\d+):\d+: error", r.stderr)]
            found = {owner[n - 1] for n in lines if n <= len(owner)}
            if not found:
                raise SystemExit("generated code does not compile:\n" + r.stderr[:2000])
            bad |= found
        else:
            raise SystemExit("generated code still does not compile:\n" + r.stderr[:2000])
        r = subprocess.run([exe], capture_output=True, text=True, timeout=120)
        if r.returncode:
            raise SystemExit("a generated program stopped early:\n" + r.stderr[:2000])
    got = [None if i in bad else {} for i in range(len(jobs))]
    for line in r.stdout.splitlines():
        i, j, v = line.split(" ", 2)
        got[int(i)][int(j)] = v
    return [g and [g[j] for j in range(len(g))] for g in got]


def in_parallel(jobs, size=250):
    with ThreadPoolExecutor(4) as pool:
        parts = [jobs[k:k + size] for k in range(0, len(jobs), size)]
        return [x for part in pool.map(evaluate, parts) for x in part]


def check(f, args, want):
    return f"assert_eq!({call(f, args)}, {'vec!' + want if want.startswith('[') else want});"


def question(bug, shown):
    return ("This Rust code has a bug.\n\n```rust\n" + bug + "```\n\nThis test fails:\n\n```rust\n#[test]\nfn visible() {\n    "
            + shown + "\n}\n```\n\nFix the bug. Reply with the complete corrected code in one ```rust block, without tests.")


def main():
    out = sys.argv[1]
    want = int(sys.argv[2]) if len(sys.argv) > 2 else 12000
    os.makedirs(out, exist_ok=True)
    fns, seen = [], set()
    while len(fns) < want * 1.3:
        f = make()
        if f["code"] not in seen:
            seen.add(f["code"])
            fns.append(f)
    for f in fns:
        f["inputs"], f["bugs"] = [], []
        for _ in range(12):
            a = f["gen"]()
            if a not in f["inputs"]:
                f["inputs"].append(a)
    good = []
    for f, got in zip(fns, in_parallel([(f, f["code"]) for f in fns])):
        # A function that gives one answer for everything teaches nothing.
        if got and "PANIC" not in got and len(set(got)) > 1:
            f["asserts"] = [check(f, a, v) for a, v in zip(f["inputs"], got)]
            f["want"] = got
            good.append(f)
    print(f"{len(good)} of {len(fns)} functions work", flush=True)
    jobs = []
    for f in good:
        every = mutants(f["code"])
        jobs += [(f, m) for m in R.sample(every, min(5, len(every)))]
    for (f, m), got in zip(jobs, in_parallel(jobs)):
        failed = [k for k, v in enumerate(got or []) if v != f["want"][k]]
        if failed and len(f["bugs"]) < 3:
            f["bugs"].append((m, f["asserts"][failed[0]]))
    fns = good
    fns = [f for f in fns if f["bugs"]]
    R.shuffle(fns)
    exam_fns, train_fns = fns[:300], fns[300:]
    train = []
    for f in train_fns:
        for bug, shown in f["bugs"]:
            train.append({"question": question(bug, shown), "answer": f"```rust\n{f['code']}```"})
    exam = []
    for k, f in enumerate(exam_fns):
        bug, shown = R.choice(f["bugs"])
        hidden = "\n".join(f"    {a}" for a in f["asserts"] if a != shown)
        tests = f"#[test]\nfn visible() {{\n    {shown}\n}}\n\n#[test]\nfn hidden() {{\n{hidden}\n}}\n"
        exam.append({"name": f"{f['name']}-{k}", "buggy": bug, "fixed": f["code"], "tests": tests})
    R.shuffle(train)
    rows_of = [("code-train.jsonl", train), ("code-exam.jsonl", exam)]
    for file, rows in rows_of:
        with open(os.path.join(out, file), "w") as w:
            for x in rows:
                w.write(json.dumps(x, ensure_ascii=False) + "\n")
    shapes = {}
    for f in train_fns:
        shapes[f["shape"]] = shapes.get(f["shape"], 0) + 1
    print(f"{len(train_fns)} functions for training ({len(train)} bugs), {len(exam)} for the exam; {shapes}")


if __name__ == "__main__":
    main()

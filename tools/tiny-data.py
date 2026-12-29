#!/usr/bin/env python3
"""Make the training data of Langrad's own small model, and its exam.

Every example is written here: small Rust functions, questions in several
wordings, and simple bugs. Nothing comes from elsewhere. Every correct function
is compiled and passes its tests, and every bug fails the test that is shown
with it; rustc checks both before anything is written.

Development tool only; nothing in the product uses Python.
usage: python3 tools/tiny-data.py OUT_FOLDER
writes train.jsonl ({"question", "answer"}), exam.jsonl (bug tasks with hidden
tests, the format of `langrad eval --suite`; the same kinds of function as in
training) and exam-new.jsonl (kinds of function that training never shows)
"""
import json, os, random, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

R = random.Random(20261228)

# Kinds of function that training never shows, for an honest second exam.
UNSEEN = {"smaller", "last", "count_pos", "safe_div", "shout", "sum_to"}

INTS = ["i32", "i64"]
UNSIGNED = ["u32", "u64", "usize"]


def lit(v, t):
    """A Rust literal of type t."""
    if t == "f64":
        s = repr(float(v))
        return s if "." in s or "e" in s or "inf" in s else s + ".0"
    if t in ("&str", "String"):
        return json.dumps(v, ensure_ascii=False)
    if t == "char":
        return "'" + v.replace("\\", "\\\\").replace("'", "\\'") + "'"
    if t == "bool":
        return "true" if v else "false"
    if t.startswith("&[") or t.startswith("Vec<"):
        inner = t[2:-1] if t.startswith("&[") else t[4:-1]
        return "vec![" + ", ".join(lit(x, inner) for x in v) + "]"
    if t.startswith("Option<"):
        return "None" if v is None else f"Some({lit(v, t[7:-1])})"
    return str(v)


def arg_lit(v, t):
    if t.startswith("&["):
        return "&" + lit(v, t)
    return lit(v, t)


# Each family: names, what it does, parameters (name, type), result type,
# correct body, bugs, a Python model of the correct function, and inputs.
# "{T}" stands for the number type of the instance.
F = []


def family(**k):
    F.append(k)


def ints(lo=-50, hi=50):
    return lambda t: R.randint(0 if t in UNSIGNED else lo, hi)


family(key="add", names=["add", "sum_two", "plus"], types=INTS + UNSIGNED,
       does="returns the sum of {a} and {b}", params=[("a", "{T}"), ("b", "{T}")], ret="{T}",
       body="{a} + {b}", bugs=["{a} - {b}", "{a} * {b}"],
       py=lambda a, b: a + b, gen=lambda t: [R.randint(0, 40), R.randint(0, 40)])
family(key="larger", names=["larger", "max_of", "bigger"], types=INTS + UNSIGNED + ["f64"],
       does="returns the larger of {a} and {b}", params=[("a", "{T}"), ("b", "{T}")], ret="{T}",
       body="if {a} > {b} {{ {a} }} else {{ {b} }}",
       bugs=["if {a} < {b} {{ {a} }} else {{ {b} }}", "if {a} > {b} {{ {b} }} else {{ {a} }}"],
       py=lambda a, b: max(a, b), gen=lambda t: [ints()(t), ints()(t)] if t != "f64" else [R.randint(-20, 20) / 2, R.randint(-20, 20) / 2])
family(key="smaller", names=["smaller", "min_of", "lesser"], types=INTS + UNSIGNED,
       does="returns the smaller of {a} and {b}", params=[("a", "{T}"), ("b", "{T}")], ret="{T}",
       body="if {a} < {b} {{ {a} }} else {{ {b} }}",
       bugs=["if {a} > {b} {{ {a} }} else {{ {b} }}", "if {a} < {b} {{ {b} }} else {{ {a} }}"],
       py=lambda a, b: min(a, b), gen=lambda t: [ints()(t), ints()(t)])
family(key="distance", names=["distance", "abs_diff", "gap"], types=INTS,
       does="returns how far apart {a} and {b} are", params=[("a", "{T}"), ("b", "{T}")], ret="{T}",
       body="({a} - {b}).abs()", bugs=["{a} - {b}", "({a} + {b}).abs()"],
       py=lambda a, b: abs(a - b), gen=lambda t: [ints()(t), ints()(t)])
family(key="mean2", names=["mean_of_two", "midpoint", "average_two"], types=["f64"],
       does="returns the average of {a} and {b}", params=[("a", "f64"), ("b", "f64")], ret="f64",
       body="({a} + {b}) / 2.0", bugs=["{a} + {b} / 2.0", "({a} + {b}) / 3.0"],
       py=lambda a, b: (a + b) / 2, gen=lambda t: [float(R.randint(-10, 10) * 2), float(R.randint(-10, 10) * 2)])
family(key="divides", names=["divides", "is_multiple", "divisible"], types=UNSIGNED,
       does="tells whether {a} is a multiple of {b}", params=[("a", "{T}"), ("b", "{T}")], ret="bool",
       body="{a} % {b} == 0", bugs=["{a} % {b} == 1", "{b} % {a} == 0"],
       py=lambda a, b: a % b == 0, gen=lambda t: (lambda b: [b * R.randint(1, 9) + R.choice([0, 0, 1, 2]), b])(R.randint(2, 9)))
family(key="power", names=["power", "pow_of", "raise"], types=["u64"],
       does="returns {a} raised to the power {b}", params=[("a", "u64"), ("b", "u32")], ret="u64",
       body="let mut result = 1;\n    for _ in 0..{b} {{\n        result *= {a};\n    }}\n    result",
       bugs=["let mut result = 1;\n    for _ in 1..{b} {{\n        result *= {a};\n    }}\n    result",
             "let mut result = 0;\n    for _ in 0..{b} {{\n        result *= {a};\n    }}\n    result"],
       py=lambda a, b: a ** b, gen=lambda t: [R.randint(2, 6), R.randint(1, 6)])
family(key="gcd", names=["gcd", "greatest_common_divisor", "common_factor"], types=["u64", "u32"],
       does="returns the greatest common divisor of {a} and {b}", params=[("a", "{T}"), ("b", "{T}")], ret="{T}",
       body="let (mut x, mut y) = ({a}, {b});\n    while y != 0 {{\n        (x, y) = (y, x % y);\n    }}\n    x",
       bugs=["let (mut x, mut y) = ({a}, {b});\n    while y != 0 {{\n        (x, y) = (y, x % y);\n    }}\n    y",
             "let (mut x, mut y) = ({a}, {a});\n    while y != 0 {{\n        (x, y) = (y, x % y);\n    }}\n    x"],
       py=lambda a, b: __import__("math").gcd(a, b), gen=lambda t: (lambda g: [g * R.randint(1, 9), g * R.randint(1, 9)])(R.randint(1, 8)))
family(key="even", names=["is_even", "even", "has_no_remainder_by_two"], types=INTS + UNSIGNED,
       does="tells whether {a} is even", params=[("a", "{T}")], ret="bool",
       body="{a} % 2 == 0", bugs=["{a} % 2 == 1", "{a} % 3 == 0"],
       py=lambda a: a % 2 == 0, gen=lambda t: [ints()(t)])
family(key="positive", names=["is_positive", "above_zero", "positive"], types=INTS + ["f64"],
       does="tells whether {a} is greater than zero", params=[("a", "{T}")], ret="bool",
       body="{a} > {zero}", bugs=["{a} >= {zero}", "{a} < {zero}"],
       py=lambda a: a > 0, gen=lambda t: [R.choice([0, R.randint(-9, 9)]) * (1.0 if t == "f64" else 1)])
family(key="square", names=["square", "squared", "times_itself"], types=INTS + UNSIGNED + ["f64"],
       does="returns {a} multiplied by itself", params=[("a", "{T}")], ret="{T}",
       body="{a} * {a}", bugs=["{a} + {a}", "{a} * 2{suffix}"],
       py=lambda a: a * a, gen=lambda t: [R.randint(3, 12) * (1.0 if t == "f64" else 1)])
family(key="factorial", names=["factorial", "fact", "product_up_to"], types=["u64"],
       does="returns the product of all numbers from 1 to {a}", params=[("a", "u64")], ret="u64",
       body="(1..={a}).product()", bugs=["(1..{a}).product()", "(0..={a}).product()"],
       py=lambda a: __import__("math").factorial(a), gen=lambda t: [R.randint(2, 10)])
family(key="sum_to", names=["sum_to", "triangle", "sum_up_to"], types=["u64", "u32"],
       does="returns the sum of all numbers from 1 to {a}", params=[("a", "{T}")], ret="{T}",
       body="(1..={a}).sum()", bugs=["(1..{a}).sum()", "(2..={a}).sum()"],
       py=lambda a: a * (a + 1) // 2, gen=lambda t: [R.randint(2, 30)])
family(key="fib", names=["fibonacci", "fib", "nth_fibonacci"], types=["u64"],
       does="returns the {a}-th Fibonacci number, counting from fibonacci(0) = 0", params=[("a", "u32")], ret="u64",
       body="let (mut x, mut y) = (0, 1);\n    for _ in 0..{a} {{\n        (x, y) = (y, x + y);\n    }}\n    x",
       bugs=["let (mut x, mut y) = (1, 1);\n    for _ in 0..{a} {{\n        (x, y) = (y, x + y);\n    }}\n    x",
             "let (mut x, mut y) = (0, 1);\n    for _ in 0..{a} {{\n        (x, y) = (y, x + y);\n    }}\n    y"],
       py=lambda a: (lambda f: f(f, a))(lambda f, n: n if n < 2 else f(f, n - 1) + f(f, n - 2)), gen=lambda t: [R.randint(2, 20)])
family(key="digits", names=["count_digits", "digit_count", "number_of_digits"], types=["u64", "u32"],
       does="returns how many decimal digits {a} has", params=[("a", "{T}")], ret="u32",
       body="let mut n = {a};\n    let mut count = 1;\n    while n >= 10 {{\n        n /= 10;\n        count += 1;\n    }}\n    count",
       bugs=["let mut n = {a};\n    let mut count = 0;\n    while n >= 10 {{\n        n /= 10;\n        count += 1;\n    }}\n    count",
             "let mut n = {a};\n    let mut count = 1;\n    while n > 10 {{\n        n /= 10;\n        count += 1;\n    }}\n    count"],
       py=lambda a: len(str(a)), gen=lambda t: [R.choice([R.randint(0, 9), 10, 100, R.randint(10, 99999)])])
family(key="clamp", names=["clamp", "keep_between", "limit"], types=INTS,
       does="returns {a} moved into the range from {b} to {c}", params=[("a", "{T}"), ("b", "{T}"), ("c", "{T}")], ret="{T}",
       body="if {a} < {b} {{\n        {b}\n    }} else if {a} > {c} {{\n        {c}\n    }} else {{\n        {a}\n    }}",
       bugs=["if {a} < {b} {{\n        {c}\n    }} else if {a} > {c} {{\n        {b}\n    }} else {{\n        {a}\n    }}",
             "if {a} < {b} {{\n        {b}\n    }} else if {a} > {c} {{\n        {a}\n    }} else {{\n        {a}\n    }}"],
       py=lambda a, b, c: min(max(a, b), c), gen=lambda t: [R.randint(-20, 20), -5, 5])
family(key="sign", names=["sign", "signum", "sign_of"], types=INTS,
       does="returns -1 for a negative {a}, 0 for zero and 1 for a positive {a}", params=[("a", "{T}")], ret="{T}",
       body="if {a} < 0 {{\n        -1\n    }} else if {a} == 0 {{\n        0\n    }} else {{\n        1\n    }}",
       bugs=["if {a} < 0 {{\n        1\n    }} else if {a} == 0 {{\n        0\n    }} else {{\n        -1\n    }}",
             "if {a} <= 0 {{\n        -1\n    }} else if {a} == 0 {{\n        0\n    }} else {{\n        1\n    }}"],
       py=lambda a: (a > 0) - (a < 0), gen=lambda t: [R.choice([0, R.randint(-9, 9)])])
family(key="sum", names=["total", "sum_all", "add_up"], types=INTS + UNSIGNED,
       does="returns the sum of the numbers in {a}", params=[("a", "&[{T}]")], ret="{T}",
       body="{a}.iter().sum()", bugs=["{a}.iter().skip(1).sum()", "{a}.iter().take(2).sum()"],
       py=lambda a: sum(a), gen=lambda t: [[R.randint(0, 9) for _ in range(R.randint(3, 6))]])
family(key="product", names=["product", "multiply_all", "product_of"], types=INTS + UNSIGNED,
       does="returns the product of the numbers in {a}", params=[("a", "&[{T}]")], ret="{T}",
       body="{a}.iter().product()", bugs=["{a}.iter().sum()", "{a}.iter().skip(1).product()"],
       py=lambda a: __import__("math").prod(a), gen=lambda t: [[R.randint(2, 5) for _ in range(R.randint(2, 4))]])
family(key="largest", names=["largest", "max_value", "biggest"], types=INTS,
       does="returns the largest number in {a}, or None if it is empty", params=[("a", "&[{T}]")], ret="Option<{T}>",
       body="let mut best = None;\n    for &x in {a} {{\n        if best.map_or(true, |b| x > b) {{\n            best = Some(x);\n        }}\n    }}\n    best",
       bugs=["let mut best = None;\n    for &x in {a} {{\n        if best.map_or(true, |b| x < b) {{\n            best = Some(x);\n        }}\n    }}\n    best",
             "let mut best = Some(0);\n    for &x in {a} {{\n        if best.map_or(true, |b| x > b) {{\n            best = Some(x);\n        }}\n    }}\n    best"],
       py=lambda a: max(a) if a else None, gen=lambda t: [R.choice([[], [R.randint(-30, -1) for _ in range(3)], [R.randint(-9, 30) for _ in range(R.randint(2, 6))]])])
family(key="count_pos", names=["count_positive", "positives", "how_many_positive"], types=INTS,
       does="counts the numbers in {a} that are greater than zero", params=[("a", "&[{T}]")], ret="usize",
       body="{a}.iter().filter(|&&x| x > 0).count()", bugs=["{a}.iter().filter(|&&x| x >= 0).count()", "{a}.iter().filter(|&&x| x < 0).count()"],
       py=lambda a: sum(x > 0 for x in a), gen=lambda t: [[R.randint(-3, 3) for _ in range(R.randint(3, 7))]])
family(key="contains", names=["contains", "has_value", "includes"], types=INTS + UNSIGNED,
       does="tells whether {b} appears in {a}", params=[("a", "&[{T}]"), ("b", "{T}")], ret="bool",
       body="{a}.iter().any(|&x| x == {b})", bugs=["{a}.iter().all(|&x| x == {b})", "{a}.iter().skip(1).any(|&x| x == {b})"],
       py=lambda a, b: b in a, gen=lambda t: (lambda v: [v, R.choice(v + [99])])([R.randint(0, 9) for _ in range(R.randint(2, 5))]))
family(key="index_of", names=["index_of", "find_position", "position_of"], types=INTS + UNSIGNED,
       does="returns the position of the first {b} in {a}, or None", params=[("a", "&[{T}]"), ("b", "{T}")], ret="Option<usize>",
       body="{a}.iter().position(|&x| x == {b})", bugs=["{a}.iter().rposition(|&x| x == {b})", "{a}.iter().skip(1).position(|&x| x == {b})"],
       py=lambda a, b: a.index(b) if b in a else None, gen=lambda t: (lambda v: [v, R.choice(v + [99])])([R.randint(0, 5) for _ in range(R.randint(3, 6))]))
family(key="mean", names=["average", "mean", "mean_value"], types=["f64"],
       does="returns the average of {a}, or None if it is empty", params=[("a", "&[f64]")], ret="Option<f64>",
       body="if {a}.is_empty() {{\n        return None;\n    }}\n    Some({a}.iter().sum::<f64>() / {a}.len() as f64)",
       bugs=["Some({a}.iter().sum::<f64>() / {a}.len() as f64)",
             "if {a}.is_empty() {{\n        return None;\n    }}\n    Some({a}.iter().sum::<f64>() / ({a}.len() + 1) as f64)"],
       py=lambda a: sum(a) / len(a) if a else None, gen=lambda t: [R.choice([[], [float(R.randint(0, 8) * 2) for _ in range(R.choice([1, 2, 4]))]])])
family(key="double", names=["double_all", "doubled", "times_two"], types=INTS + UNSIGNED,
       does="returns a new list with every number in {a} doubled", params=[("a", "&[{T}]")], ret="Vec<{T}>",
       body="{a}.iter().map(|x| x * 2).collect()", bugs=["{a}.iter().map(|x| x + 2).collect()", "{a}.iter().map(|x| x * x).collect()"],
       py=lambda a: [x * 2 for x in a], gen=lambda t: [[R.randint(0, 9) for _ in range(R.randint(2, 5))]])
family(key="evens", names=["evens", "keep_even", "only_even"], types=INTS + UNSIGNED,
       does="returns the even numbers of {a}, in order", params=[("a", "&[{T}]")], ret="Vec<{T}>",
       body="{a}.iter().copied().filter(|x| x % 2 == 0).collect()", bugs=["{a}.iter().copied().filter(|x| x % 2 == 1).collect()", "{a}.iter().copied().filter(|x| x % 2 != 0).collect()"],
       py=lambda a: [x for x in a if x % 2 == 0], gen=lambda t: [[R.randint(0, 9) for _ in range(R.randint(3, 6))]])
family(key="reversed", names=["reversed", "backwards", "reverse_list"], types=INTS + UNSIGNED,
       does="returns the numbers of {a} in reverse order", params=[("a", "&[{T}]")], ret="Vec<{T}>",
       body="{a}.iter().rev().copied().collect()", bugs=["{a}.iter().copied().collect()", "{a}.iter().rev().skip(1).copied().collect()"],
       py=lambda a: a[::-1], gen=lambda t: [[R.randint(0, 9) for _ in range(R.randint(2, 5))]])
family(key="last", names=["last_item", "final_value", "last_of"], types=INTS + UNSIGNED,
       does="returns the last number in {a}, or None if it is empty", params=[("a", "&[{T}]")], ret="Option<{T}>",
       body="{a}.last().copied()", bugs=["{a}.first().copied()", "{a}.get({a}.len()).copied()"],
       py=lambda a: a[-1] if a else None, gen=lambda t: [R.choice([[], [R.randint(0, 9) for _ in range(R.randint(2, 5))]])])
family(key="count_eq", names=["count_of", "occurrences", "how_many"], types=INTS + UNSIGNED,
       does="counts how often {b} appears in {a}", params=[("a", "&[{T}]"), ("b", "{T}")], ret="usize",
       body="{a}.iter().filter(|&&x| x == {b}).count()", bugs=["{a}.iter().filter(|&&x| x != {b}).count()", "{a}.iter().position(|&x| x == {b}).unwrap_or(0)"],
       py=lambda a, b: a.count(b), gen=lambda t: [[R.randint(0, 3) for _ in range(R.randint(3, 7))], R.randint(0, 3)])
family(key="vowels", names=["count_vowels", "vowels", "vowel_count"], types=["&str"],
       does="counts the vowels a, e, i, o and u in {a}", params=[("a", "&str")], ret="usize",
       body="{a}.chars().filter(|c| \"aeiou\".contains(*c)).count()", bugs=["{a}.chars().filter(|c| \"aeio\".contains(*c)).count()", "{a}.chars().filter(|c| !\"aeiou\".contains(*c)).count()"],
       py=lambda a: sum(c in "aeiou" for c in a), gen=lambda t: [R.choice(["rust", "hello", "queue", "sky", "banana", "audio", "program"])])
family(key="rev_str", names=["reverse_text", "backwards_text", "reversed_string"], types=["&str"],
       does="returns {a} with its characters in reverse order", params=[("a", "&str")], ret="String",
       body="{a}.chars().rev().collect()", bugs=["{a}.chars().collect()", "{a}.chars().rev().skip(1).collect()"],
       py=lambda a: a[::-1], gen=lambda t: [R.choice(["abc", "rust", "hello", "été", "ab"])])
family(key="palindrome", names=["is_palindrome", "palindrome", "reads_same_backwards"], types=["&str"],
       does="tells whether {a} reads the same forwards and backwards", params=[("a", "&str")], ret="bool",
       body="{a}.chars().eq({a}.chars().rev())", bugs=["{a}.chars().eq({a}.chars())", "{a}.chars().rev().eq({a}.chars().skip(1))"],
       py=lambda a: a == a[::-1], gen=lambda t: [R.choice(["level", "rust", "noon", "abca", "racecar", "ab"])])
family(key="words", names=["word_count", "count_words", "number_of_words"], types=["&str"],
       does="counts the words in {a}, separated by any whitespace", params=[("a", "&str")], ret="usize",
       body="{a}.split_whitespace().count()", bugs=["{a}.split(' ').count()", "{a}.split_whitespace().count() + 1"],
       py=lambda a: len(a.split()), gen=lambda t: [R.choice(["one two", "  a  b c ", "hello", "x\ty z", "the  end"])])
family(key="shout", names=["shout", "to_capitals", "loud"], types=["&str"],
       does="returns {a} in capital letters", params=[("a", "&str")], ret="String",
       body="{a}.to_uppercase()", bugs=["{a}.to_lowercase()", "{a}.to_string()"],
       py=lambda a: a.upper(), gen=lambda t: [R.choice(["hello", "Rust", "abc def", "ok"])])
family(key="first_char", names=["first_char", "initial", "first_letter"], types=["&str"],
       does="returns the first character of {a}, or None if it is empty", params=[("a", "&str")], ret="Option<char>",
       body="{a}.chars().next()", bugs=["{a}.chars().last()", "{a}.chars().nth(1)"],
       py=lambda a: a[0] if a else None, gen=lambda t: [R.choice(["", "rust", "élan", "ab", "z"])])
family(key="char_count", names=["char_count", "letters", "length_in_chars"], types=["&str"],
       does="counts the characters in {a}", params=[("a", "&str")], ret="usize",
       body="{a}.chars().count()", bugs=["{a}.len()", "{a}.chars().count() - 1"],
       py=lambda a: len(a), gen=lambda t: [R.choice(["café", "rust", "naïve", "ab", "über"])])
family(key="safe_div", names=["safe_divide", "checked_div", "divide"], types=INTS,
       does="returns {a} divided by {b}, or None when {b} is zero", params=[("a", "{T}"), ("b", "{T}")], ret="Option<{T}>",
       body="if {b} == 0 {{\n        None\n    }} else {{\n        Some({a} / {b})\n    }}",
       bugs=["if {a} == 0 {{\n        None\n    }} else {{\n        Some({a} / {b})\n    }}",
             "if {b} == 0 {{\n        None\n    }} else {{\n        Some({b} / {a})\n    }}"],
       py=lambda a, b: None if b == 0 else int(a / b), gen=lambda t: [R.randint(1, 40), R.choice([0, R.randint(1, 9)])])
family(key="parse", names=["parse_number", "to_number", "read_number"], types=["&str"],
       does="reads a whole number from {a}, ignoring spaces around it, or returns None", params=[("a", "&str")], ret="Option<i32>",
       body="{a}.trim().parse().ok()", bugs=["{a}.parse().ok()", "{a}.trim().parse().ok().map(|n: i32| n + 1)"],
       py=lambda a: int(a.strip()) if re.fullmatch(r"[+-]?\d+", a.strip()) else None, gen=lambda t: [R.choice([" 42", "7", "x", " -3 ", "12 ", "1a"])])

PARAM_NAMES = {"a": ["a", "x", "value", "n", "first"], "b": ["b", "y", "other", "m", "second"], "c": ["c", "z", "high", "top", "third"]}
SLICE_NAMES = ["values", "numbers", "items", "list", "v"]
TEXT_NAMES = ["text", "s", "word", "input", "line"]

ASK_WRITE = [
    "Write a Rust function `{name}` that {does}.",
    "Write a function in Rust called `{name}` that {does}.",
    "I need a Rust function named `{name}`. It {does}.",
    "Implement `{name}` in Rust: it {does}.",
    "Can you write `{name}` in Rust? It {does}.",
    "Rust: write `{name}`, which {does}.",
]
ASK_EXPLAIN = [
    "What does this Rust function do?\n\n```rust\n{code}```",
    "Explain this function in one sentence.\n\n```rust\n{code}```",
    "What is `{name}` for?\n\n```rust\n{code}```",
]
SAY_WRITE = ["", "Here it is:\n\n", "Here is `{name}`:\n\n", ""]

CHAT = [
    ("Hi", "Hello! I write and fix small Rust functions. What do you need?"),
    ("Hello", "Hello! Ask me for a small Rust function, or show me one with a bug."),
    ("Who are you?", "I am Langrad Tiny, a very small model made by Langrad. I write and fix short Rust functions."),
    ("What can you do?", "I can write short Rust functions and fix simple bugs in them. I am small, so check what I write."),
    ("What is your name?", "Langrad Tiny."),
    ("Thanks", "You are welcome."),
    ("Thank you!", "Glad to help."),
    ("Who made you?", "Langrad made me, from nothing, with its own trainer."),
    ("Are you good at Rust?", "At small functions, yes. For larger work, use a bigger model."),
]


def instance(f, t):
    """One concrete function: names chosen, types filled in."""
    names = {}
    for p, ty in f["params"]:
        ty = ty.replace("{T}", t)
        pool = SLICE_NAMES if ty.startswith("&[") else TEXT_NAMES if ty == "&str" else PARAM_NAMES[p]
        names[p] = R.choice([n for n in pool if n not in names.values()])
    params = [(names[p], ty.replace("{T}", t)) for p, ty in f["params"]]
    fill = dict(names)
    zero = "0.0" if t == "f64" else "0"
    fill.update(zero=zero, suffix=".0" if t == "f64" else "")
    ret = f["ret"].replace("{T}", t)
    name = R.choice(f["names"])
    does = f["does"].format(**{k: f"`{v}`" for k, v in names.items()})
    sig = f"pub fn {name}({', '.join(f'{n}: {ty}' for n, ty in params)}) -> {ret}"

    def code(body):
        body = body.format(**fill)
        doc = does[0].upper() + does[1:]
        return f"/// {doc}.\n{sig} {{\n    {body}\n}}\n"

    return dict(family=f["key"], name=name, type=t, params=params, ret=ret, does=does,
                code=code(f["body"]), bugs=[code(b) for b in f["bugs"]], f=f)


def tests_for(inst):
    """Asserts on several inputs, with results from the Python model."""
    f, seen, out = inst["f"], set(), []
    for _ in range(40):
        args = f["gen"](inst["type"])
        key = json.dumps(args)
        if key in seen:
            continue
        seen.add(key)
        want = f["py"](*args)
        if inst["ret"] in ("u32", "u64", "usize") and isinstance(want, int) and want < 0:
            continue
        call = f"{inst['name']}({', '.join(arg_lit(a, t) for a, (_, t) in zip(args, inst['params']))})"
        out.append(f"assert_eq!({call}, {lit(want, inst['ret'])});")
        if len(out) == 8:
            break
    return out


def check(jobs):
    """Run every (code, asserts) job; return, for each, which asserts pass."""
    with tempfile.TemporaryDirectory() as tmp:
        src = []
        for i, (code, asserts) in enumerate(jobs):
            src.append(f"#[allow(dead_code, unused)]\nmod m{i} {{\n{code}\n")
            for j, a in enumerate(asserts):
                src.append(f"#[test]\nfn t{j}() {{\n    {a}\n}}\n")
            src.append("}\n")
        path = os.path.join(tmp, "all.rs")
        open(path, "w").write("".join(src))
        exe = os.path.join(tmp, "all")
        r = subprocess.run(["rustc", "--edition", "2024", "--test", "-A", "warnings", "-o", exe, path],
                           capture_output=True, text=True)
        if r.returncode:
            raise SystemExit("generated code does not compile:\n" + r.stderr[:3000])
        try:
            r = subprocess.run([exe, "--test-threads", "8"], capture_output=True, text=True, timeout=300)
        except subprocess.TimeoutExpired:
            raise SystemExit("a generated test did not finish; every loop must end")
        passed = set(re.findall(r"^test m(\d+)::t(\d+) \.\.\. ok$", r.stdout, re.M))
    return [[(str(i), str(j)) in passed for j in range(len(a))] for i, (_, a) in enumerate(jobs)]


def bugs_of(insts, most):
    """Bug tasks from these functions, at most so many."""
    exam = []
    for k, i in enumerate(insts):
        for n, (b, shown) in enumerate(i["usable"]):
            hidden = "\n".join(f"    {a}" for a in i["tests"] if a != shown)
            tests = f"#[test]\nfn visible() {{\n    {shown}\n}}\n\n#[test]\nfn hidden() {{\n{hidden}\n}}\n"
            exam.append({"name": f"{i['name']}-{k}-{n}", "buggy": b, "fixed": i["code"], "tests": tests})
    # Enough to measure, short enough to run often.
    R.shuffle(exam)
    return sorted(exam[:most], key=lambda x: x["name"])


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    insts = []
    for f in F:
        for t in f["types"]:
            for _ in range(36):
                insts.append(instance(f, t))
    # The same function twice would put exam answers into training.
    unique = {}
    for i in insts:
        unique.setdefault(i["code"], i)
    insts = list(unique.values())
    for i in insts:
        i["tests"] = tests_for(i)
    insts = [i for i in insts if len(i["tests"]) >= 3]

    def batched(jobs, size=400):
        parts = [jobs[k:k + size] for k in range(0, len(jobs), size)]
        with ThreadPoolExecutor(4) as pool:
            return [x for part in pool.map(check, parts) for x in part]

    good = batched([(i["code"], i["tests"]) for i in insts])
    insts = [i for i, ok in zip(insts, good) if all(ok)]
    jobs = [(b, i["tests"]) for i in insts for b in i["bugs"]]
    results = iter(batched(jobs))
    for i in insts:
        # A bug is usable with a test it fails, shown, and others kept hidden.
        i["usable"] = []
        for b in i["bugs"]:
            ok = next(results)
            failing = [i["tests"][j] for j, p in enumerate(ok) if not p]
            if failing:
                i["usable"].append((b, failing[0]))

    # A tenth of the functions, whole, is kept for the exam.
    R.shuffle(insts)
    unseen = [i for i in insts if i["family"] in UNSEEN]
    insts = [i for i in insts if i["family"] not in UNSEEN]
    cut = len(insts) // 10
    exam_part, train_part = insts[:cut], insts[cut:]
    exam, exam_new = bugs_of(exam_part, 200), bugs_of(unseen, 100)
    train = []
    for i in train_part:
        for _ in range(2):
            ask = R.choice(ASK_WRITE).format(name=i["name"], does=i["does"])
            say = R.choice(SAY_WRITE).format(name=i["name"])
            train.append({"question": ask, "answer": f"{say}```rust\n{i['code']}```"})
        q = R.choice(ASK_EXPLAIN).format(code=i["code"], name=i["name"])
        train.append({"question": q, "answer": f"`{i['name']}` {i['does']}."})
        for b, shown in i["usable"]:
            q = ("This Rust code has a bug.\n\n```rust\n" + b + "```\n\nThis test fails:\n\n```rust\n#[test]\nfn visible() {\n    "
                 + shown + "\n}\n```\n\nFix the bug. Reply with the complete corrected code in one ```rust block, without tests.")
            train.append({"question": q, "answer": f"```rust\n{i['code']}```"})
    for q, a in CHAT:
        for _ in range(6):
            train.append({"question": q, "answer": a})
    R.shuffle(train)
    with open(os.path.join(out, "train.jsonl"), "w") as w:
        for x in train:
            w.write(json.dumps(x, ensure_ascii=False) + "\n")
    for file, tasks in [("exam.jsonl", exam), ("exam-new.jsonl", exam_new)]:
        with open(os.path.join(out, file), "w") as w:
            for x in tasks:
                w.write(json.dumps(x, ensure_ascii=False) + "\n")
    print(f"{len(F)} kinds of function, {len(insts)} functions ({len(train_part)} for training, "
          f"{len(exam_part)} for the exam); {len(train)} training examples, {len(exam)} exam bugs, "
          f"{len(exam_new)} from {len(UNSEEN)} kinds never trained on")


if __name__ == "__main__":
    main()

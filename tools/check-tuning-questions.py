#!/usr/bin/env python3
"""Works out the answers of fixtures/other-skills-tuning.jsonl a second time.

usage: tools/check-tuning-questions.py    (needs node and sqlite3)

Sums and code are run. Translations and the Polish currency come from the
language data inside node. The rest cannot be computed and is listed at the end.
"""
import datetime, json, os, string, subprocess

here = os.path.dirname(os.path.abspath(__file__))
path = os.path.join(here, "../fixtures/other-skills-tuning.jsonl")
rows = [json.loads(line) for line in open(path, encoding="utf-8")]


def run(*command):
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout.strip()


def node(expression):
    return run("node", "-e", f"console.log({expression})")


def date(language, part, day):
    return node(f"new Intl.DateTimeFormat('{language}', {{{part}: 'long', timeZone: 'UTC'}})"
                f".format(new Date('{day}'))")


def near(language, days):
    return node(f"new Intl.RelativeTimeFormat('{language}', {{numeric: 'auto'}}).format({days}, 'day')")


def roman(n):
    out = ""
    for value, text in [(50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")]:
        while n >= value:
            out, n = out + text, n - value
    return out


friday = datetime.date(2024, 3, 1)
assert friday.strftime("%A") == "Friday"
computed = {
    "38 + 56": 38 + 56,
    "82 - 29": 82 - 29,
    "13 * 6": 13 * 6,
    "three quarters": 120 * 3 // 4,
    "Lena": 12 + 5,
    "A car": 80 * 3,
    "Eggs": 66 // 6,
    "Yesterday was": (friday + datetime.timedelta(2)).strftime("%A"),
    "Poland": node("new Intl.DisplayNames('en', {type: 'currency'}).of('PLN')").split()[-1],
    "seconds": 5 * 60,
    "hours are in two days": 2 * 24,
    "Roman numerals": roman(40),
    "grams": 3 * 1000,
    "alphabet": len(string.ascii_lowercase),
    "tomorrow\"": near("de", 1),
    "yesterday\"": near("es", -1),
    "Monday\" into": date("fr", "weekday", "2024-01-01"),
    "August": date("it", "month", "2024-08-15"),
    "July": date("pt", "month", "2024-07-15"),
    "Sunday": date("ru", "weekday", "2024-01-07"),
    "plant": "plant"[::-1],
    "door": len("door"),
    "'x', 'y'": "-".join(["x", "y"]),
    "3 ** 3": 3**3,
    "planet'": "planet"[1:4],
    "[1, 2, 3]": [n * 2 for n in [1, 2, 3]],
    "JavaScript": node("'5' + 1"),
    "SQL": "SUM" if run("sqlite3", ":memory:", "SELECT SUM(a) FROM (SELECT 2 a UNION SELECT 5)") == "7" else "?",
    "hexadecimal": int("1F", 16),
}
used, by_hand = set(), []
for row in rows:
    keys = [k for k in computed if k in row["question"]]
    if not keys:
        by_hand.append(f"{row['question']} {row['accept']}")
        continue
    assert len(keys) == 1, (row["question"], keys)
    used.add(keys[0])
    answer = str(computed[keys[0]])
    assert answer.lower() in [a.lower() for a in row["accept"]], (row, answer)
assert used == set(computed), set(computed) - used
print(f"{len(used)} answers computed and right; {len(by_hand)} to check by hand:")
print("\n".join(by_hand))

//! Reads a person's own examples from a file: questions with right answers, in
//! the shapes that are common for training data.

use crate::workers;
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use engine::{Config, Tokenizer, chat, script, store::Store};
use learn::{Corrections, versions::Workers};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Larger files belong in a real training run, not beside daily work.
const MOST: usize = 5_000;
const BIGGEST: u64 = 20_000_000;
/// Longer ones need more memory than small computers have.
const LONGEST: usize = 1024;

#[derive(Subcommand)]
pub enum Command {
    /// Give a worker a file of questions with right answers to learn from. It
    /// may be .jsonl, .json or .csv
    Add { worker: String, file: PathBuf },
    /// Which files the workers learn from
    List,
    /// Erase the examples of a file for good
    Forget { worker: String, file: String },
}

const QUESTION: [&str; 7] = [
    "question",
    "prompt",
    "instruction",
    "user",
    "human",
    "query",
    "problem",
];
const ANSWER: [&str; 9] = [
    "answer",
    "completion",
    "response",
    "output",
    "right",
    "chosen",
    "assistant",
    "gpt",
    "solution",
];

/// What was found in a file, and why some of it cannot be used
#[derive(Default, Debug, PartialEq, Serialize)]
pub struct Read {
    #[serde(skip)]
    pub pairs: Vec<(String, String)>,
    /// Without a question or an answer
    pub incomplete: usize,
    /// Longer conversations, of which only the first exchange is used
    pub shortened: usize,
    pub too_long: usize,
    /// In a language that is not offered
    pub not_offered: usize,
}

pub fn read(name: &str, text: &str) -> Result<Read> {
    let text = text.trim_start_matches('\u{feff}');
    let kind = Path::new(name).extension().and_then(|e| e.to_str());
    let kind = kind.unwrap_or_default().to_lowercase();
    let mut out = Read::default();
    match kind.as_str() {
        "csv" | "tsv" => {
            let rows = table(text, if kind == "csv" { ',' } else { '\t' })?;
            let mut rows = rows.into_iter();
            let head = rows.next().context("the file is empty")?;
            let head: Vec<_> = head.iter().map(|h| h.trim().to_lowercase()).collect();
            let place =
                |names: &[&str]| names.iter().find_map(|n| head.iter().position(|h| h == n));
            let (Some(q), Some(a)) = (place(&QUESTION), place(&ANSWER)) else {
                bail!("the first line must name the columns, such as: question,answer")
            };
            for row in rows {
                let cell = |i: usize| row.get(i).cloned().unwrap_or_default();
                out.take(Some((cell(q), cell(a))));
            }
        }
        "jsonl" | "ndjson" | "json" => {
            // Some files called .json hold one object on each line.
            let all: Vec<Value> = match serde_json::from_str(text) {
                Ok(Value::Array(all)) => all,
                Ok(one) if kind == "json" && one["data"].is_array() => {
                    one["data"].as_array().cloned().unwrap_or_default()
                }
                _ => {
                    let lines = text.lines().enumerate();
                    lines
                        .filter(|(_, l)| !l.trim().is_empty())
                        .map(|(i, l)| {
                            serde_json::from_str(l)
                                .with_context(|| format!("line {} is not JSON", i + 1))
                        })
                        .collect::<Result<_>>()?
                }
            };
            for v in &all {
                let pair = out.pair(v);
                out.take(pair);
            }
        }
        _ => bail!("give a file that ends in .jsonl, .json or .csv"),
    }
    ensure!(
        !out.pairs.is_empty(),
        "no example with a question and an answer was found. Name them question and answer, \
         prompt and completion, or messages"
    );
    ensure!(
        out.pairs.len() <= MOST,
        "this file has {} examples; {MOST} at most",
        out.pairs.len()
    );
    Ok(out)
}

impl Read {
    fn take(&mut self, pair: Option<(String, String)>) {
        match pair.map(|(q, a)| (q.trim().to_string(), a.trim().to_string())) {
            Some((q, a)) if !q.is_empty() && !a.is_empty() => {
                // A question given again replaces its earlier answer.
                self.pairs.push((q, a));
            }
            _ => self.incomplete += 1,
        }
    }

    fn pair(&mut self, v: &Value) -> Option<(String, String)> {
        let list = ["messages", "conversations", "conversation"];
        if let Some(said) = list.iter().find_map(|k| v[k].as_array()) {
            return self.first_exchange(said);
        }
        let text = |names: &[&str]| {
            names
                .iter()
                .find_map(|n| v[n].as_str().filter(|t| !t.trim().is_empty()))
        };
        let (mut q, a) = (text(&QUESTION)?.to_string(), text(&ANSWER)?);
        // Beside an instruction, `input` holds what it is about.
        if let Some(input) = v["input"].as_str().filter(|t| !t.trim().is_empty()) {
            q = format!("{q}\n\n{input}");
        }
        Some((q, a.to_string()))
    }

    /// Later exchanges mean nothing without the ones before them.
    fn first_exchange(&mut self, said: &[Value]) -> Option<(String, String)> {
        let part = |m: &Value| -> Option<(String, String)> {
            let who = m["role"].as_str().or(m["from"].as_str())?;
            let what = m["content"].as_str().or(m["value"].as_str())?;
            Some((who.to_lowercase(), what.to_string()))
        };
        let all: Vec<_> = said.iter().map(part).collect::<Option<_>>()?;
        let mut talk = all.into_iter().filter(|(who, _)| who != "system");
        let (question, answer) = (talk.next()?, talk.next()?);
        let good = ["user", "human"].contains(&question.0.as_str())
            && ["assistant", "gpt", "model"].contains(&answer.0.as_str());
        if !good {
            return None;
        }
        self.shortened += usize::from(talk.next().is_some());
        Some((question.1, answer.1))
    }

    /// Leaves out what the model of the worker cannot learn.
    fn fit(&mut self, dir: &Path) -> Result<()> {
        let t = Tokenizer::load(&dir.join("tokenizer.json"))?;
        let most = Config::load(dir)?.max_position_embeddings.min(LONGEST);
        let mut kept = Vec::new();
        for (q, a) in std::mem::take(&mut self.pairs) {
            if !script::offered(&q) || !script::offered(&a) {
                self.not_offered += 1;
            } else if chat::example(&t, &q, &a)?.tokens.len() > most {
                self.too_long += 1;
            } else {
                kept.push((q, a));
            }
        }
        // The last answer to a question counts, as with corrections.
        let mut last = std::collections::HashMap::new();
        for (i, (q, _)) in kept.iter().enumerate() {
            last.insert(q.clone(), i);
        }
        let mut i = 0;
        kept.retain(|(q, _)| {
            i += 1;
            last[q] == i - 1
        });
        ensure!(
            !kept.is_empty(),
            "none of the examples can be used: {} are too long and {} are in a language that is not offered",
            self.too_long,
            self.not_offered
        );
        self.pairs = kept;
        Ok(())
    }
}

/// Rows of a table with cells between `between`. A cell in quotes may hold
/// anything, with its own quotes doubled.
fn table(text: &str, between: char) -> Result<Vec<Vec<String>>> {
    let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let (mut quoted, mut chars) = (false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            _ if quoted => cell.push(c),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c if c == between => row.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    ensure!(!quoted, "a quote in the file is never closed");
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    Ok(rows)
}

/// Save the examples in `text` for one worker, and say what was left out.
pub fn add(home: &Path, store: &Store, worker: &str, name: &str, text: &str) -> Result<Value> {
    ensure!(
        text.len() as u64 <= BIGGEST,
        "the file is larger than 20 MB"
    );
    ensure!(
        !name.is_empty() && name.len() <= 200 && !name.contains(char::is_control),
        "give the file a shorter name"
    );
    let active = workers::active(home, worker)?;
    let mut found = read(name, text)?;
    found.fit(&store.path(&active.model)?)?;
    let done = Corrections::open(home)?.add_examples(worker, name, &found.pairs)?;
    let first: Vec<_> = found.pairs.iter().take(3).collect();
    Ok(json!({"worker": worker, "file": name, "saved": done, "left_out": found, "first": first}))
}

pub fn add_file(home: &Path, store: &Store, worker: &str, file: &Path) -> Result<Value> {
    let size = fs::metadata(file)
        .with_context(|| format!("reading {}", file.display()))?
        .len();
    ensure!(size <= BIGGEST, "the file is larger than 20 MB");
    let raw = fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let text = String::from_utf8(raw).context("the file is not saved as UTF-8 text")?;
    let name = file.file_name().context("give a file")?.to_string_lossy();
    add(home, store, worker, &name, &text)
}

/// What `add` did, in words.
pub fn tell(r: &Value) {
    let n = |a: &str, b: &str| r[a][b].as_u64().unwrap_or(0);
    let worker = r["worker"].as_str().unwrap_or_default();
    println!(
        "{worker} may learn from {} new examples",
        n("saved", "added")
    );
    for (count, what) in [
        (
            n("saved", "aside"),
            "of them are kept out of training, to test it with",
        ),
        (n("saved", "known"), "were there already"),
        (
            n("left_out", "incomplete"),
            "left out: no question or no answer",
        ),
        (n("left_out", "too_long"), "left out: too long"),
        (
            n("left_out", "not_offered"),
            "left out: in a language that is not offered",
        ),
        (
            n("left_out", "shortened"),
            "longer conversations: only their first exchange is used",
        ),
        (
            n("saved", "secrets_removed"),
            "possible passwords or keys removed before saving",
        ),
    ] {
        if count > 0 {
            println!("  {count} {what}");
        }
    }
}

pub fn run(home: &Path, store: &Store, command: Command, as_json: bool) -> Result<()> {
    match command {
        Command::Add { worker, file } => {
            let r = add_file(home, store, &worker, &file)?;
            if as_json {
                println!("{r}");
            } else {
                tell(&r);
                println!("  langrad teach {worker}");
            }
        }
        Command::List => {
            let all = Corrections::open(home)?.files()?;
            if as_json {
                println!("{}", json!(all));
            } else if all.is_empty() {
                println!("no worker has a file of examples yet");
            }
            for f in all.iter().filter(|_| !as_json) {
                println!(
                    "{}\t{}\t{} examples, {} kept out of training",
                    f.worker, f.file, f.examples, f.aside
                );
            }
        }
        Command::Forget { worker, file } => {
            Workers::open(home)?.model(&worker)?;
            let (n, runs) = Corrections::open(home)?.forget_file(&worker, &file)?;
            if as_json {
                println!("{}", json!({"forgotten": n, "used_by": runs}));
            } else {
                println!("{n} examples erased");
                for r in runs {
                    println!("{r} was trained with them; teach again to remove their influence");
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(name: &str, text: &str) -> Vec<(String, String)> {
        read(name, text).unwrap().pairs
    }

    fn one(q: &str, a: &str) -> Vec<(String, String)> {
        vec![(q.into(), a.into())]
    }

    #[test]
    fn common_shapes_are_understood() {
        for (text, q) in [
            (r#"{"question": "q", "answer": "a"}"#, "q"),
            (r#"{"prompt": "q", "completion": " a"}"#, "q"),
            (
                r#"{"instruction": "q", "input": "about", "output": "a"}"#,
                "q\n\nabout",
            ),
            (r#"{"instruction": "q", "input": "", "output": "a"}"#, "q"),
            (
                r#"{"messages": [{"role": "system", "content": "s"}, {"role": "user", "content": "q"}, {"role": "assistant", "content": "a"}]}"#,
                "q",
            ),
            (
                r#"{"conversations": [{"from": "human", "value": "q"}, {"from": "gpt", "value": "a"}]}"#,
                "q",
            ),
        ] {
            assert_eq!(pairs("x.jsonl", text), one(q, "a"), "{text}");
            assert_eq!(pairs("x.json", &format!("[{text}]")), one(q, "a"), "{text}");
        }
        assert_eq!(
            pairs(
                "x.CSV",
                "\u{feff}Id,Question,Answer\r\n1,\"a, \"\"b\"\"\nc\",a\r\n\r\n"
            ),
            one("a, \"b\"\nc", "a")
        );
        assert_eq!(pairs("x.tsv", "prompt\tresponse\nq\ta"), one("q", "a"));
    }

    #[test]
    fn what_is_left_out_is_counted_and_the_rest_refused() {
        let long = r#"{"messages": [{"role": "user", "content": "q"}, {"role": "assistant", "content": "a"}, {"role": "user", "content": "more"}]}"#;
        let r = read("x.jsonl", &format!("{long}\n{{\"question\": \"only\"}}\n")).unwrap();
        assert_eq!((r.pairs.len(), r.shortened, r.incomplete), (1, 1, 1));
        for (name, text) in [
            (
                "x.jsonl",
                "{\"question\": \"q\", \"answer\": \"a\"}\nnot json",
            ),
            ("x.jsonl", ""),
            ("x.json", "{}"),
            ("x.csv", "one,two\nq,a"),
            ("x.csv", "question,answer\n\"q,a"),
            ("x.pdf", "question,answer\nq,a"),
        ] {
            assert!(read(name, text).is_err(), "{name}: {text}");
        }
    }
}

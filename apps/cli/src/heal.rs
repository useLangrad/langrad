//! A smaller copy of a model answers differently from the original. This
//! counts how often, teaches the copy the original's own answers, and counts
//! again: `langrad models heal`.

use crate::training::{Job, Lessons, Recipe};
use anyhow::{Context, Result, ensure};
use clap::Args;
use engine::{Chat, Device, SamplerConfig, store::Store};
use serde_json::{Value, json};
use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
};

/// Questions the original answers for the copy to learn. None of them is a
/// question of `CHECK` or of `EVERYDAY`; a test checks that.
const LESSONS: &str = include_str!("../../../fixtures/heal-lessons.jsonl");
/// Short questions with known answers. Never learned from.
const CHECK: &str = include_str!("../../../fixtures/other-skills.jsonl");
/// Everyday questions with long answers, of other kinds than the lessons.
const EVERYDAY: &str = include_str!("../../../fixtures/ordinary.jsonl");

/// Tokens an answer may have when it is compared, as in the other-skills test.
const COMPARED: usize = 60;
/// Tokens the original may use for a lesson. One that does not end by then is
/// left out: the copy would learn to stop in the middle of a sentence.
const LESSON: usize = 120;

#[derive(Args)]
pub struct HealArgs {
    /// The installed model in full, such as qwen3-1.7b
    name: String,
    /// Bits of the smaller copy: 8 or 4. It is made if it is not installed
    #[arg(long, default_value_t = 4)]
    bits: u32,
    /// Folder for the answers, the add-on and the receipt
    #[arg(long)]
    out: PathBuf,
    /// Only count how the copy differs; teach nothing
    #[arg(long)]
    only_count: bool,
    #[command(flatten)]
    recipe: Recipe,
}

fn questions(file: &str) -> Result<Vec<Value>> {
    file.lines()
        .map(|l| serde_json::from_str(l).context("a damaged question"))
        .collect()
}

/// The most likely answer to each question, each in a new conversation.
/// `None` where it did not end within `most` tokens.
fn answers(
    dir: &Path,
    adapter: Option<&Path>,
    device: Device,
    asked: &[Value],
    most: usize,
) -> Result<Vec<(String, bool)>> {
    let mut chat = Chat::load(dir, device, 2048, adapter)?;
    let sampling = SamplerConfig {
        temperature: 0.0,
        top_p: 1.0,
        top_k: 1,
        seed: 0,
    };
    asked
        .iter()
        .map(|row| {
            let question = row["question"].as_str().context("no question")?;
            let a = chat.ask(question, most, sampling, |_| ControlFlow::Continue(()))?;
            Ok((a.text, a.finish == "stop"))
        })
        .collect()
}

/// Whether an answer holds one of the accepted ones as a word of its own, by
/// the rule of docs/other-skills-test.md.
pub(crate) fn right(row: &Value, answer: &str) -> bool {
    let question = row["question"].as_str().unwrap_or_default();
    let exact = question.contains("capital letters") || question.contains(".upper()");
    let fold = |s: &str| {
        if exact {
            s.to_string()
        } else {
            s.to_lowercase()
        }
    };
    let answer = fold(answer);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    row["accept"].as_array().is_some_and(|all| {
        all.iter().filter_map(Value::as_str).any(|accept| {
            let accept = fold(accept);
            answer.match_indices(&accept).any(|(at, _)| {
                !answer[..at].chars().next_back().is_some_and(word)
                    && !answer[at + accept.len()..].chars().next().is_some_and(word)
            })
        })
    })
}

fn same(a: &[(String, bool)], b: &[(String, bool)]) -> usize {
    a.iter()
        .zip(b)
        .filter(|(a, b)| a.0.trim() == b.0.trim())
        .count()
}

fn bytes(store: &Store, name: &str) -> Result<u64> {
    let all = store.list()?;
    let m = all
        .iter()
        .find(|m| m.name == name)
        .context("not installed")?;
    Ok(m.files.iter().map(|f| f.size).sum())
}

fn keep(out: &Path, name: &str, asked: &[Value], said: &[(String, bool)]) -> Result<()> {
    let lines: String = asked
        .iter()
        .zip(said)
        .map(|(row, (answer, ended))| {
            let mut row = row.clone();
            row["answer"] = json!(answer);
            row["ended"] = json!(ended);
            format!("{row}\n")
        })
        .collect();
    Ok(std::fs::write(out.join(format!("{name}.jsonl")), lines)?)
}

pub fn run(home: &Path, store: &Store, a: &HealArgs, as_json: bool) -> Result<()> {
    ensure!(a.bits == 8 || a.bits == 4, "choose 8 or 4 bits");
    let small = format!("{}-{}bit", a.name, a.bits);
    let full_dir = store.path(&a.name)?;
    if store.path(&small).is_err() {
        eprintln!("making {small}");
        store.shrink(&a.name, a.bits)?;
    }
    let small_dir = store.path(&small)?;
    std::fs::create_dir_all(&a.out)?;
    let device = a.recipe.device;
    let (lessons, check, everyday) = (questions(LESSONS)?, questions(CHECK)?, questions(EVERYDAY)?);

    eprintln!("asking {}", a.name);
    let full_check = answers(&full_dir, None, device, &check, COMPARED)?;
    let full_everyday = answers(&full_dir, None, device, &everyday, COMPARED)?;
    let taught = if a.only_count {
        Vec::new()
    } else {
        answers(&full_dir, None, device, &lessons, LESSON)?
    };
    keep(&a.out, "check-full", &check, &full_check)?;
    keep(&a.out, "everyday-full", &everyday, &full_everyday)?;
    eprintln!("asking {small}");
    let small_check = answers(&small_dir, None, device, &check, COMPARED)?;
    let small_everyday = answers(&small_dir, None, device, &everyday, COMPARED)?;
    keep(&a.out, "check-small", &check, &small_check)?;
    keep(&a.out, "everyday-small", &everyday, &small_everyday)?;
    let rights = |said: &[(String, bool)]| {
        check
            .iter()
            .zip(said)
            .filter(|(q, s)| right(q, &s.0))
            .count()
    };
    let mut receipt = json!({
        "model": a.name, "copy": small, "bits": a.bits,
        "bytes": {"full": bytes(store, &a.name)?, "copy": bytes(store, &small)?},
        "check": {"questions": check.len(), "right_full": rights(&full_check), "right_copy": rights(&small_check),
                  "same_copy": same(&full_check, &small_check)},
        "everyday": {"questions": everyday.len(), "same_copy": same(&full_everyday, &small_everyday)},
    });

    if !a.only_count {
        keep(&a.out, "lessons-full", &lessons, &taught)?;
        let pairs: Vec<(String, String)> = lessons
            .iter()
            .zip(&taught)
            .filter(|(_, (answer, ended))| {
                *ended && !answer.trim().is_empty() && engine::script::offered(answer)
            })
            .map(|(q, (answer, _))| {
                (
                    q["question"].as_str().unwrap_or_default().to_string(),
                    answer.clone(),
                )
            })
            .collect();
        ensure!(!pairs.is_empty(), "the model gave no answer to learn from");
        let count = pairs.len();
        // The copy learns the original's answers and nothing holds it to its
        // own: its own answers are what is being corrected.
        let mut recipe = a.recipe.clone();
        recipe.rehearse = 0;
        let job = Job::new(
            store,
            &small,
            Lessons {
                pairs,
                corrections: Vec::new(),
                own: false,
                unseen: Vec::new(),
            },
            &recipe,
        )?;
        let start = std::time::Instant::now();
        let progress = job.run(home, &a.out, |_| None)?;
        let adapter = progress.state.map_err(anyhow::Error::msg)?;
        let seconds = start.elapsed().as_secs_f64();
        eprintln!("asking {small} with what it learned");
        let healed_check = answers(&small_dir, Some(&adapter), device, &check, COMPARED)?;
        let healed_everyday = answers(&small_dir, Some(&adapter), device, &everyday, COMPARED)?;
        keep(&a.out, "check-healed", &check, &healed_check)?;
        keep(&a.out, "everyday-healed", &everyday, &healed_everyday)?;
        receipt["bytes"]["add_on"] = json!(std::fs::metadata(&adapter)?.len());
        receipt["check"]["right_healed"] = json!(rights(&healed_check));
        receipt["check"]["same_healed"] = json!(same(&full_check, &healed_check));
        receipt["everyday"]["same_healed"] = json!(same(&full_everyday, &healed_everyday));
        receipt["healing"] = json!({"lessons": count, "left_out": lessons.len() - count, "updates": progress.updates,
            "seconds": seconds.round(), "device": progress.device, "seed": recipe.seed,
            "add_on": adapter.file_name().map(|n| n.to_string_lossy().into_owned())});
    }
    std::fs::write(
        a.out.join("receipt.json"),
        serde_json::to_string_pretty(&receipt)?,
    )?;
    if as_json {
        println!("{receipt}");
        return Ok(());
    }
    let gb = |k: &str| receipt["bytes"][k].as_u64().unwrap_or(0) as f64 / 1e9;
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let c = &receipt["check"];
    println!(
        "{}: {:.1} GB. {small}: {:.1} GB.",
        a.name,
        gb("full"),
        gb("copy")
    );
    println!(
        "Of {} short questions, the copy answers {} word for word as the original; right answers: {} and {}.",
        n(&c["questions"]),
        n(&c["same_copy"]),
        n(&c["right_copy"]),
        n(&c["right_full"])
    );
    if !a.only_count {
        println!(
            "After learning {} of the original's answers: {} word for word, {} right. The add-on has {:.0} MB.",
            n(&receipt["healing"]["lessons"]),
            n(&c["same_healed"]),
            n(&c["right_healed"]),
            gb("add_on") * 1000.0
        );
    }
    println!("The receipt and every answer are in {}.", a.out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_lesson_is_a_question_of_a_check() {
        let asked = |file| -> HashSet<String> {
            questions(file)
                .unwrap()
                .iter()
                .map(|q| q["question"].as_str().unwrap().to_string())
                .collect()
        };
        let lessons = asked(LESSONS);
        assert!(lessons.len() > 200);
        assert!(lessons.is_disjoint(&asked(CHECK)));
        assert!(lessons.is_disjoint(&asked(EVERYDAY)));
    }

    #[test]
    fn an_answer_is_right_as_a_word_of_its_own() {
        let row = json!({"question": "What is 17 + 25?", "accept": ["42"]});
        assert!(right(&row, "17 + 25 = 42"));
        assert!(right(&row, "42."));
        assert!(!right(&row, "142"));
        assert!(!right(&row, "420"));
        let exact = json!({"question": "Write the word \"river\" in capital letters.", "accept": ["RIVER"]});
        assert!(right(&exact, "RIVER") && !right(&exact, "river"));
        assert!(right(
            &json!({"question": "capital of France?", "accept": ["Paris"]}),
            "It is paris."
        ));
    }
}

//! General questions with short answers, to notice when training on one thing
//! makes a model worse at others. Rules: docs/other-skills-test.md

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Question {
    pub kind: String,
    pub question: String,
    pub accept: Vec<String>,
}

const BUILT_IN: &str = include_str!("../../../fixtures/other-skills.jsonl");

pub fn questions() -> Vec<Question> {
    read(BUILT_IN)
}

fn read(text: &str) -> Vec<Question> {
    let parse = |l| serde_json::from_str(l).expect("the built-in questions are valid");
    text.lines().map(parse).collect()
}

impl Question {
    /// Whether the answer contains an accepted one as a whole word or phrase.
    pub fn correct(&self, answer: &str) -> bool {
        // Capital letters matter only where the question is about them.
        let exact = ["capital letters", ".upper()"]
            .iter()
            .any(|w| self.question.contains(w));
        let form = |s: &str| {
            if exact {
                s.to_string()
            } else {
                s.to_lowercase()
            }
        };
        let answer = form(answer);
        let inside = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        self.accept.iter().map(|a| form(a)).any(|a| {
            // Every place, also overlapping ones.
            answer.char_indices().any(|(i, _)| {
                answer[i..].starts_with(&a)
                    && !inside(answer[..i].chars().next_back())
                    && !inside(answer[i + a.len()..].chars().next())
            })
        })
    }
}

/// Whether the loss counts as damage: too large, or too one-sided for luck.
/// `luck` is the chance of a loss like this if nothing had really changed.
pub fn damaged(lost: usize, gained: usize, total: usize, luck: f64) -> bool {
    luck < 0.05 || 100 * lost > 100 * gained + 5 * total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn scores_like_the_published_test() {
        let all = questions();
        assert_eq!(all.len(), 100);
        for (name, right) in [
            ("untrained", 91),
            ("trained-1", 87),
            ("trained-2", 81),
            ("trained-3", 83),
        ] {
            let file = format!(
                "{}/../../docs/evidence/2026-12-28-other-skills-{name}.jsonl",
                env!("CARGO_MANIFEST_DIR")
            );
            let text = std::fs::read_to_string(file).unwrap();
            let count = text
                .lines()
                .zip(&all)
                .filter(|(l, q)| {
                    let row: serde_json::Value = serde_json::from_str(l).unwrap();
                    assert_eq!(row["question"], q.question);
                    q.correct(row["answer"].as_str().unwrap())
                })
                .count();
            assert_eq!(count, right, "{name}");
        }
    }

    /// Words of a question, without the request that ends all of them.
    fn words(q: &Question) -> HashSet<String> {
        let ending = "Reply with only the answer.";
        let text = q.question.strip_suffix(ending).expect(ending);
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    }

    /// No answer may be accepted in both sets, and no two questions may share
    /// half or more of their rare words: those in at most two questions.
    #[test]
    fn tuning_questions_are_not_test_questions() {
        let test = questions();
        let tuning = read(include_str!("../../../fixtures/other-skills-tuning.jsonl"));
        assert_eq!(tuning.len(), 40);
        let mut count: HashMap<String, usize> = HashMap::new();
        for w in test.iter().chain(&tuning).flat_map(words) {
            *count.entry(w).or_default() += 1;
        }
        let rare = |q: &Question| -> HashSet<String> {
            words(q).into_iter().filter(|w| count[w] <= 2).collect()
        };
        for q in &tuning {
            assert!(q.accept.iter().all(|a| q.correct(a)), "{}", q.question);
            for t in &test {
                let both = format!("{} ~ {}", q.question, t.question);
                let known: Vec<_> = t.accept.iter().map(|a| a.to_lowercase()).collect();
                let new = |a: &String| !known.contains(&a.to_lowercase());
                assert!(q.accept.iter().all(new), "{both}");
                let (a, b) = (rare(q), rare(t));
                let shared = a.intersection(&b).count();
                assert!(shared == 0 || 4 * shared < a.len() + b.len(), "{both}");
            }
        }
    }

    /// Rehearsing a test question would hide the damage the test looks for.
    #[test]
    fn rehearsed_conversations_are_not_test_questions() {
        let plain = |s: &str| {
            let s = s.replace("Reply with only the answer.", "").to_lowercase();
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        };
        let mut tests = questions();
        tests.extend(read(include_str!(
            "../../../fixtures/other-skills-tuning.jsonl"
        )));
        let all = include_str!("../../../fixtures/ordinary.jsonl");
        assert_eq!(all.lines().count(), 48);
        for line in all.lines() {
            let said: serde_json::Value = serde_json::from_str(line).unwrap();
            let (question, answer) = (said["question"].as_str(), said["answer"].as_str());
            for t in &tests {
                assert_ne!(plain(question.unwrap()), plain(&t.question));
                // Only short answers can give a whole test answer away.
                if answer.unwrap().len() < 20 {
                    assert!(!t.correct(answer.unwrap()), "{line} ~ {}", t.question);
                }
            }
        }
    }

    #[test]
    fn small_losses_are_not_damage() {
        assert!(!damaged(6, 2, 100, 0.145));
        assert!(damaged(10, 0, 100, 0.001));
        assert!(!damaged(7, 2, 100, 0.09) && damaged(8, 2, 100, 0.06));
    }
}

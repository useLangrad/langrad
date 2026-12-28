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
    let parse = |l| serde_json::from_str(l).expect("the built-in questions are valid");
    BUILT_IN.lines().map(parse).collect()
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

    #[test]
    fn small_losses_are_not_damage() {
        assert!(!damaged(6, 2, 100, 0.145));
        assert!(damaged(10, 0, 100, 0.001));
        assert!(!damaged(7, 2, 100, 0.09) && damaged(8, 2, 100, 0.06));
    }
}

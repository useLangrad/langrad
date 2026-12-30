//! The skills that come with Langrad. Each one is in the program only if the
//! test in `docs/skills-test.md` showed that it helps.

use crate::{
    format::{Skill, fingerprint, parse},
    store::{Maker, Stored},
};

const TEXTS: &[&str] = &[
    include_str!("../ours/clear-emails/SKILL.md"),
    include_str!("../ours/crypto-words/SKILL.md"),
    include_str!("../ours/explain-simply/SKILL.md"),
    include_str!("../ours/invoice-check/SKILL.md"),
    include_str!("../ours/rust-helper/SKILL.md"),
];

pub fn all() -> Vec<Stored> {
    TEXTS
        .iter()
        .map(|text| Stored {
            skill: parse(text).expect("checked by a test"),
            text: text.to_string(),
            fingerprint: fingerprint(text),
            made_by: Maker::Langrad,
            programs: false,
            changed: false,
            source: String::new(),
            came_with: Vec::new(),
        })
        .collect()
}

pub fn get(name: &str) -> Option<Stored> {
    all().into_iter().find(|s| s.skill.name == name)
}

/// A name as the eye reads it: without case, signs and spaces, and with the
/// letters of other alphabets that look like Latin ones as those.
pub fn as_read(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| {
            Some(match c {
                'а' | 'α' => 'a',
                'в' | 'β' => 'b',
                'с' | 'ϲ' => 'c',
                'ԁ' => 'd',
                'е' | 'ε' | 'ё' => 'e',
                'һ' => 'h',
                'і' | 'ι' | 'ӏ' | 'ı' => 'i',
                'ј' => 'j',
                'к' | 'κ' => 'k',
                'м' => 'm',
                'н' => 'h',
                'о' | 'ο' | '0' => 'o',
                'р' | 'ρ' => 'p',
                'ѕ' => 's',
                'т' | 'τ' => 't',
                'υ' | 'ц' => 'u',
                'ν' => 'v',
                'ԝ' | 'ω' => 'w',
                'х' | 'χ' => 'x',
                'у' | 'γ' => 'y',
                '1' | '|' => 'l',
                c if c.is_alphanumeric() => c,
                _ => return None,
            })
        })
        .collect()
}

/// Whether a skill from elsewhere reads like one of Langrad's own.
pub fn imitates(skill: &Skill) -> bool {
    let (name, title) = (as_read(&skill.name), as_read(skill.title()));
    all().iter().any(|ours| {
        let mine = [as_read(&ours.skill.name), as_read(ours.skill.title())];
        mine.contains(&name) || mine.contains(&title)
    }) || ["langrad", "bylangrad", "fromlangrad"]
        .iter()
        .any(|l| title.starts_with(l) || name.starts_with(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_skills_are_in_the_format_and_small() {
        let all = all();
        assert!(all.len() <= 5);
        for s in &all {
            assert_eq!(s.skill.metadata["made-by"], "Langrad");
            assert!(s.skill.ignored.is_empty(), "{}", s.skill.name);
            assert_eq!(s.skill.license.as_deref(), Some("Apache-2.0"));
            // About four characters make a token: far below the warning.
            assert!(s.text.len() < 3000, "{}", s.skill.name);
            assert_eq!(
                all.iter().filter(|o| o.skill.name == s.skill.name).count(),
                1
            );
            // A skill is instructions, not training.
            assert!(!s.text.contains("learn"), "{}", s.skill.name);
        }
    }
}

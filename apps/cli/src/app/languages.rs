//! The texts of the window. Each file has one text on each line, in the same
//! order as the English one.

use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

macro_rules! languages {
    ($($code:literal $name:literal),* $(,)?) => {
        /// Code, name in the language itself, and texts
        const ALL: &[(&str, &str, &str)] =
            &[$(($code, $name, include_str!(concat!("languages/", $code, ".txt")))),*];
    };
}

languages! {
    "en" "English", "ar" "العربية", "de" "Deutsch", "es" "Español",
    "fr" "Français", "ha" "Hausa", "id" "Bahasa Indonesia", "it" "Italiano", "ja" "日本語",
    "ko" "한국어", "nl" "Nederlands", "pl" "Polski", "pt" "Português", "sw" "Kiswahili",
    "am" "አማርኛ", "yo" "Yorùbá", "zh" "中文",
}

fn find(code: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    ALL.iter().find(|l| l.0 == code)
}

/// The language the user chose, or else the first one the browser asks for
/// that exists.
pub fn texts(home: &Path, wanted: &[String]) -> Value {
    let chosen = fs::read_to_string(home.join("language")).unwrap_or_default();
    let (code, _, words) = find(chosen.trim())
        .or_else(|| {
            wanted
                .iter()
                .find_map(|w| find(&w.split('-').next()?.to_lowercase()))
        })
        .unwrap_or(&ALL[0]);
    let texts: BTreeMap<&str, &str> = ALL[0].2.lines().zip(words.lines()).collect();
    let all: Vec<_> = ALL.iter().map(|l| (l.0, l.1)).collect();
    json!({"code": code, "texts": texts, "all": all})
}

pub fn choose(home: &Path, code: &str) -> Result<()> {
    ensure!(find(code).is_some(), "there is no language {code:?}");
    fs::create_dir_all(home)?;
    Ok(fs::write(home.join("language"), code)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(text: &str) -> Vec<&str> {
        let mut all: Vec<_> = text
            .split('{')
            .skip(1)
            .map(|p| p.split('}').next().unwrap())
            .collect();
        all.sort();
        all
    }

    #[test]
    fn no_text_is_missing_in_any_language() {
        let english: Vec<_> = ALL[0].2.lines().collect();
        for (code, _, words) in ALL {
            let words: Vec<_> = words.lines().collect();
            assert_eq!(words.len(), english.len(), "{code}");
            for (e, w) in english.iter().zip(words) {
                assert!(!w.trim().is_empty(), "{code}: {e}");
                assert_eq!(places(e), places(w), "{code}: {e}");
            }
        }
        // Every text the window shows is in the list.
        let mut used = 0;
        for script in [include_str!("app.js"), include_str!("connectors.js")] {
            for (at, _) in script.match_indices("t(\"") {
                if script[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let text = script[at + 3..].split('"').next().unwrap();
                assert!(english.contains(&text), "not in en.txt: {text}");
                used += 1;
            }
        }
        assert!(used > 100, "{used}");
        let page = include_str!("index.html");
        for part in page.split("data-t").skip(1) {
            let text = part.split(['>', '<']).nth(1).unwrap();
            assert!(english.contains(&text), "not in en.txt: {text}");
        }
        for name in ["placeholder=\"", "aria-label=\""] {
            for part in page.split(name).skip(1) {
                let text = part.split('"').next().unwrap();
                assert!(english.contains(&text), "not in en.txt: {text}");
            }
        }
    }

    #[test]
    fn follows_the_browser_until_the_user_chooses() {
        let home = std::env::temp_dir().join(format!("langrad-words-{}", std::process::id()));
        let like = |all: &[&str]| {
            let all: Vec<_> = all.iter().map(|s| s.to_string()).collect();
            texts(&home, &all)["code"].as_str().unwrap().to_string()
        };
        assert_eq!(like(&["xx", "pt-BR", "en"]), "pt");
        assert_eq!(like(&[]), "en");
        assert!(choose(&home, "../x").is_err());
        choose(&home, "ja").unwrap();
        assert_eq!(like(&["pt-BR"]), "ja");
        assert_eq!(texts(&home, &[])["texts"]["Send"], "送信");
        fs::remove_dir_all(&home).unwrap();
    }
}

//! Removes things that look like passwords and keys before text is saved.
//! It catches common shapes only, so people still review every correction.

use regex::Regex;
use std::sync::LazyLock;

static WHOLE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
        r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b",
        r"\bgh[pousr]_[A-Za-z0-9]{30,}",
        r"\bgithub_pat_[A-Za-z0-9_]{30,}",
        r"\b(?:sk|pk|rk)[-_](?:[A-Za-z0-9]+[-_])*[A-Za-z0-9]{16,}",
        r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
        r"\bAIza[A-Za-z0-9_-]{35}",
        r"\bglpat-[A-Za-z0-9_-]{20,}",
        r"\b(?:npm|hf)_[A-Za-z0-9]{30,}",
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("fixed pattern"))
    .collect()
});

/// `name = "value"`, where only the value is removed.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([a-z0-9_-]*(?:password|passwd|passphrase|secret|api[_-]?key|access[_-]?key|access[_-]?token|auth[_-]?token|private[_-]?key)["']?\s*(?::\s*&?(?:'static\s+)?(?:str|String)\s*)?[:=]\s*)("[^"\n]{4,}"|'[^'\n]{4,}'|[^\s"',;(){}<>&]{8,})"#,
    )
    .expect("fixed pattern")
});

/// The same with the value inside a call or written as raw text, such as
/// `String::from("value")`.
static WRAPPED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([a-z0-9_-]*(?:password|passwd|passphrase|secret|api[_-]?key|access[_-]?key|access[_-]?token|auth[_-]?token|private[_-]?key)\s*(?::\s*&?(?:'static\s+)?(?:str|String)\s*)?[:=]\s*(?:(?:String::from|str::to_string|to_string|Some)\(\s*)?b?r?#*)("[^"\n]{4,}")"#,
    )
    .expect("fixed pattern")
});

/// `token = "value"`, only for long values without spaces: programs that read
/// text have harmless tokens too.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([a-z0-9_-]*token["']?\s*(?::\s*&?(?:'static\s+)?(?:str|String)\s*)?[:=]\s*)("[a-z0-9_+/=.~-]{16,}"|'[a-z0-9_+/=.~-]{16,}')"#,
    )
    .expect("fixed pattern")
});

/// `scheme://user:password@host` and `Bearer value`.
static CARRIED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(://[^\s:/@]+:|\bbearer\s+)([^\s@'\x22]{6,})").expect("fixed pattern")
});

const GONE: &str = "[removed secret]";

/// The cleaned text and how many secrets were removed.
pub fn remove(text: &str) -> (String, usize) {
    let mut count = 0;
    let mut out = text.to_string();
    for r in WHOLE.iter() {
        count += r.find_iter(&out).count();
        out = r.replace_all(&out, GONE).into_owned();
    }
    for r in [&*WRAPPED, &*NAMED, &*TOKEN, &*CARRIED] {
        let next = r.replace_all(&out, |c: &regex::Captures| {
            if c[2].contains(GONE) || c[2].starts_with("[removed") {
                return c[0].to_string();
            }
            // The name of a function that is called here is not a secret.
            let end = c.get(0).map_or(0, |m| m.end());
            if !c[2].starts_with(['"', '\'']) && out[end..].starts_with('(') {
                return c[0].to_string();
            }
            count += 1;
            let quote = match c[2].chars().next() {
                Some(q @ ('"' | '\'')) => q.to_string(),
                _ => String::new(),
            };
            format!("{}{quote}{GONE}{quote}", &c[1])
        });
        out = next.into_owned();
    }
    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_secrets_are_removed() {
        // Built from parts so this file holds nothing that looks like a key.
        let tail = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8";
        for (text, secret) in [
            (format!("token ghp_{tail} here"), tail.to_string()),
            (format!("sk-proj-{tail}"), tail.to_string()),
            (format!("AKIA{}", "ABCDEFGHIJ234567"), "ABCDEFGHIJ".into()),
            ("let password = \"hunter22\";".into(), "hunter22".into()),
            ("DB_PASSWORD=correcthorse".into(), "correcthorse".into()),
            ("{\"api_key\": \"abcd1234\"}".into(), "abcd1234".into()),
            (
                "const API_KEY: &str = \"zxcv9876\";".into(),
                "zxcv9876".into(),
            ),
            (
                "let password = String::from(\"hunter2222\");".into(),
                "hunter2222".into(),
            ),
            (
                "let secret = r#\"hunter2222\"#;".into(),
                "hunter2222".into(),
            ),
            (format!("aws_secret_access_key = {tail}"), tail.into()),
            (format!("let token = \"{tail}\";"), tail.into()),
            (format!("npm_{tail}"), tail.into()),
            (format!("glpat-{tail}"), tail.into()),
            ("postgres://bob:s3cretpw@db/x".into(), "s3cretpw".into()),
            (format!("Authorization: Bearer {tail}"), tail.into()),
            (
                format!(
                    "-----BEGIN {} KEY-----\nabc\n-----END {0} KEY-----",
                    "PRIVATE"
                ),
                "abc".into(),
            ),
        ] {
            let (clean, n) = remove(&text);
            assert!(n >= 1 && !clean.contains(&secret), "{text} -> {clean}");
            assert_eq!(
                remove(&clean),
                (clean.clone(), 0),
                "cleaning twice changes it"
            );
        }
    }

    #[test]
    fn ordinary_code_is_untouched() {
        for text in [
            "pub fn strong_password(s: &str) -> bool {\n    s.len() >= 8\n}\n",
            "let token = tokens.next();",
            "assert_eq!(token, \"identifier\"); let token = \"identifier\";",
            "let password = read_password(\"abc\", 1)?;",
            "assert_eq!(field(\"a, b\", 1), Some(\"b\"));",
            "fn check(password: &str, secret: String) {}",
            "https://example.com/a:b",
        ] {
            assert_eq!(remove(text), (text.to_string(), 0));
        }
    }
}

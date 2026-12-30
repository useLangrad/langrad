//! Reading and writing `SKILL.md`: a few fields between two lines `---`, then
//! the instructions. Only the forms of YAML that these fields need are read,
//! by hand, so that no text of a skill can reach a larger parser.

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    /// Also the name of its folder
    pub name: String,
    /// What it does and when to use it
    pub description: String,
    pub license: Option<String>,
    pub compatibility: Option<String>,
    pub metadata: BTreeMap<String, String>,
    /// Fields that Langrad does not use, such as `allowed-tools`
    pub ignored: Vec<String>,
    /// The instructions
    pub body: String,
}

impl Skill {
    /// The name the person gave it, if it was made here, else its name.
    pub fn title(&self) -> &str {
        match self.metadata.get("title") {
            Some(title) if !title.trim().is_empty() => title.trim(),
            _ => &self.name,
        }
    }
}

/// SHA-256 of the file as it is
pub fn fingerprint(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// The rules of the format for a name.
pub fn check_name(name: &str) -> Result<()> {
    let count = name.chars().count();
    ensure!(
        (1..=64).contains(&count),
        "the name of a skill has 1 to 64 characters, not {count}"
    );
    ensure!(
        name.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "the name of a skill may hold only a-z, 0-9 and hyphens: {name:?}"
    );
    ensure!(
        !name.starts_with('-') && !name.ends_with('-') && !name.contains("--"),
        "the name of a skill may not begin or end with a hyphen, or hold two in a row: {name:?}"
    );
    Ok(())
}

/// A name in the format, made from what a person typed. Other alphabets have
/// no letters the format allows, so they get a name from their fingerprint.
pub fn name_from(title: &str) -> String {
    let mut name = String::new();
    for c in title.trim().chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let name: String = name.chars().take(64).collect();
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        format!("skill-{}", &fingerprint(title.trim())[..8])
    } else {
        name.to_string()
    }
}

/// The fields whose text Langrad uses
const KNOWN: [&str; 4] = ["name", "description", "license", "compatibility"];

enum Value {
    Text(String),
    Map(BTreeMap<String, String>),
    /// A list or something nested deeper, which no field here needs
    Other,
}

fn quoted(text: &str, line: usize) -> Result<String> {
    let mut out = String::new();
    let mut chars = text.chars();
    let quote = chars.next().expect("starts with a quote");
    loop {
        let c = chars
            .next()
            .with_context(|| format!("line {line}: the quote is not closed"))?;
        match c {
            '\\' if quote == '"' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => bail!("line {line}: the quote is not closed"),
            },
            '\'' if quote == '\'' && chars.as_str().starts_with('\'') => {
                chars.next();
                out.push('\'');
            }
            c if c == quote => break,
            c => out.push(c),
        }
    }
    let rest = chars.as_str().trim();
    ensure!(
        rest.is_empty() || rest.starts_with('#'),
        "line {line}: there is text after the closing quote"
    );
    Ok(out)
}

fn scalar(text: &str, line: usize) -> Result<Value> {
    let text = text.trim();
    if text.starts_with(['"', '\'']) {
        return quoted(text, line).map(Value::Text);
    }
    if text.starts_with(['[', '{', '&', '*', '!']) {
        return Ok(Value::Other);
    }
    let text = match text.find(" #") {
        Some(at) => text[..at].trim_end(),
        None => text,
    };
    Ok(Value::Text(text.to_string()))
}

/// The lines of a `|` or `>` text, without their common indentation.
fn block(nested: &[&str], folded: bool) -> String {
    let indent = nested
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = nested
        .iter()
        .map(|l| {
            if l.trim().is_empty() {
                ""
            } else {
                &l[indent..]
            }
        })
        .collect();
    let text = if folded {
        let mut text = String::new();
        for l in lines {
            match (l.is_empty(), text.is_empty() || text.ends_with('\n')) {
                (true, _) => text.push('\n'),
                (false, true) => text.push_str(l),
                (false, false) => {
                    text.push(' ');
                    text.push_str(l);
                }
            }
        }
        text
    } else {
        lines.join("\n")
    };
    text.trim_end().to_string()
}

fn key_of(line: &str, number: usize) -> Result<(&str, &str)> {
    let (key, rest) = line
        .split_once(':')
        .with_context(|| format!("line {number}: expected `name: value`"))?;
    ensure!(
        rest.is_empty() || rest.starts_with([' ', '\t']),
        "line {number}: expected a space after the colon"
    );
    let key = key.trim().trim_matches(['"', '\'']);
    ensure!(!key.is_empty(), "line {number}: the name is missing");
    Ok((key, rest.trim()))
}

fn fields(lines: &[&str]) -> Result<Vec<(String, Value)>> {
    let mut all: Vec<(String, Value)> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let (line, number) = (lines[at], at + 2);
        at += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        ensure!(
            !line.starts_with([' ', '\t']),
            "line {number}: a field may not be indented"
        );
        let (key, rest) = key_of(line, number)?;
        let from = at;
        while at < lines.len()
            && (lines[at].trim().is_empty() || lines[at].starts_with([' ', '\t']))
        {
            at += 1;
        }
        let nested = &lines[from..at];
        let inside: Vec<&str> = nested
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let value = if rest.starts_with(['|', '>']) {
            Value::Text(block(nested, rest.starts_with('>')))
        } else if rest.is_empty() && inside.iter().any(|l| l.starts_with('-')) {
            Value::Other
        } else if rest.is_empty() && !inside.is_empty() {
            let mut map = BTreeMap::new();
            let mut plain = true;
            for l in &inside {
                match key_of(l, number).and_then(|(k, v)| Ok((k, scalar(v, number)?))) {
                    Ok((k, Value::Text(v))) => {
                        map.insert(k.to_string(), v);
                    }
                    _ => plain = false,
                }
            }
            if plain { Value::Map(map) } else { Value::Other }
        } else {
            // A long text may go on in the next lines.
            let mut whole = rest.to_string();
            for l in &inside {
                whole.push(' ');
                whole.push_str(l);
            }
            match scalar(&whole, number) {
                Ok(value) => value,
                // What Langrad does not use need not be well written.
                Err(_) if !KNOWN.contains(&key) => Value::Other,
                Err(e) => return Err(e),
            }
        };
        ensure!(
            all.iter().all(|(k, _)| k != key),
            "line {number}: the field {key} is there twice"
        );
        all.push((key.to_string(), value));
    }
    Ok(all)
}

/// Read a `SKILL.md` and check it against the rules of the format.
pub fn parse(text: &str) -> Result<Skill> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    ensure!(
        lines.next().map(str::trim_end) == Some("---"),
        "a SKILL.md begins with a line `---`, then its name and description"
    );
    let mut front = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        front.push(line);
    }
    ensure!(
        closed,
        "the second line `---`, which ends the fields, is missing"
    );
    let body = lines.collect::<Vec<_>>().join("\n").trim().to_string();

    let mut skill = Skill {
        name: String::new(),
        description: String::new(),
        license: None,
        compatibility: None,
        metadata: BTreeMap::new(),
        ignored: Vec::new(),
        body,
    };
    let (mut named, mut described) = (false, false);
    for (key, value) in fields(&front)? {
        let text = |value: Value| match value {
            Value::Text(t) => Ok(t),
            _ => bail!("the field {key} must be one text"),
        };
        match key.as_str() {
            "name" => (skill.name, named) = (text(value)?, true),
            "description" => (skill.description, described) = (text(value)?, true),
            "license" => skill.license = Some(text(value)?),
            "compatibility" => skill.compatibility = Some(text(value)?),
            "metadata" => match value {
                Value::Map(map) => skill.metadata = map,
                _ => skill.ignored.push(key),
            },
            // `allowed-tools` too: a skill cannot give itself rights.
            _ => skill.ignored.push(key),
        }
    }
    ensure!(named, "the field name is missing");
    ensure!(described, "the field description is missing");
    check_name(&skill.name)?;
    let count = skill.description.chars().count();
    ensure!(
        !skill.description.trim().is_empty(),
        "the description is empty"
    );
    ensure!(
        count <= 1024,
        "the description has {count} characters; the format allows 1024"
    );
    if let Some(c) = &skill.compatibility {
        let count = c.chars().count();
        ensure!(
            (1..=500).contains(&count),
            "the field compatibility has {count} characters; the format allows 1 to 500"
        );
    }
    Ok(skill)
}

fn in_quotes(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' => out.push(' '),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `SKILL.md` of a skill that a person made here.
pub fn written(title: &str, when: &str, what: &str) -> Result<String> {
    let (title, when, what) = (title.trim(), when.trim(), what.trim());
    ensure!(!title.is_empty(), "give the skill a name");
    ensure!(
        title.chars().count() <= 60,
        "the name is too long; at most 60 characters"
    );
    ensure!(!when.is_empty(), "say when the skill should be used");
    ensure!(!what.is_empty(), "say what the model should do");
    let text = format!(
        "---\nname: {}\ndescription: {}\nmetadata:\n  title: {}\n---\n\n{what}\n",
        name_from(title),
        in_quotes(when),
        in_quotes(title),
    );
    // What is written is read back the same, or it is not written.
    let read = parse(&text)?;
    ensure!(
        read.title() == title && read.body == what,
        "this text cannot be kept as a skill"
    );
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(front: &str) -> Result<Skill> {
        parse(&format!("---\n{front}\n---\nDo the work.\n"))
    }

    #[test]
    fn names_follow_the_format() {
        for good in ["a", "pdf-processing", "data2", "a-b-c", &"a".repeat(64)] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "PDF",
            "-pdf",
            "pdf-",
            "pdf--tools",
            "pdf tools",
            "pdf_tools",
            "../pdf",
            "pdf/x",
            "päd",
            ".",
            &"a".repeat(65),
        ] {
            assert!(check_name(bad).is_err(), "{bad}");
            assert!(
                with(&format!("name: {bad}\ndescription: d")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_typed_name_becomes_one_the_format_allows() {
        assert_eq!(name_from("Clear emails"), "clear-emails");
        assert_eq!(name_from("  Rust -- helper!  "), "rust-helper");
        assert_eq!(name_from("../../etc/passwd"), "etc-passwd");
        assert_eq!(name_from(&"Ab ".repeat(40)).len(), 64);
        for other in ["メール", "---", "رسائل"] {
            let name = name_from(other);
            assert!(name.starts_with("skill-"), "{name}");
            check_name(&name).unwrap();
        }
        assert_ne!(name_from("メール"), name_from("رسائل"));
    }

    #[test]
    fn reads_the_fields_of_the_format() {
        let s = parse(
            "---\nname: pdf-processing\ndescription: Extract text from PDF files. Use when\n  the user mentions PDFs.\nlicense: Apache-2.0\ncompatibility: \"Needs git: and jq\"\nmetadata:\n  author: example-org\n  version: \"1.0\"\n# a note\nallowed-tools: Bash(git:*) Read\n---\n\n# PDF\n\nStep 1\n",
        )
        .unwrap();
        assert_eq!(s.name, "pdf-processing");
        assert_eq!(
            s.description,
            "Extract text from PDF files. Use when the user mentions PDFs."
        );
        assert_eq!(s.license.as_deref(), Some("Apache-2.0"));
        assert_eq!(s.compatibility.as_deref(), Some("Needs git: and jq"));
        assert_eq!(s.metadata["author"], "example-org");
        assert_eq!(s.metadata["version"], "1.0");
        assert_eq!(s.body, "# PDF\n\nStep 1");
        assert_eq!(s.title(), "pdf-processing");
        // Windows line ends and a text over several lines
        let s = parse(
            "---\r\nname: a\r\ndescription: >\r\n  one\r\n  two\r\n\r\n  three\r\n---\r\nBody\r\n",
        )
        .unwrap();
        assert_eq!(s.description, "one two\nthree");
        let s = with("name: a\ndescription: |\n  one\n  two").unwrap();
        assert_eq!(s.description, "one\ntwo");
        let s = with("name: a\ndescription: 'it''s # fine' # really").unwrap();
        assert_eq!(s.description, "it's # fine");
    }

    #[test]
    fn allowed_tools_grants_nothing() {
        let s =
            with("name: a\ndescription: d\nallowed-tools: Bash(rm:*) Write\nhooks:\n  - run: x")
                .unwrap();
        assert_eq!(s.ignored, ["allowed-tools", "hooks"]);
        // Nothing of it reaches the model.
        let read = crate::instructions(&[s]);
        assert!(
            !read.contains("Bash") && !read.contains("allowed"),
            "{read}"
        );
    }

    #[test]
    fn missing_and_wrong_fields_are_refused() {
        for (front, why) in [
            ("description: d", "name is missing"),
            ("name: a", "description is missing"),
            ("name: a\ndescription:", "description is empty"),
            ("name: a\ndescription: \"  \"", "description is empty"),
            ("name: a\ndescription: d\nname: b", "twice"),
            ("name: [a]\ndescription: d", "must be one text"),
            ("name: a\ndescription:\n  - d", "must be one text"),
            ("name: a\ndescription: \"d", "not closed"),
            ("name: a\n  description: d", "description is missing"),
            (" name: a\ndescription: d", "may not be indented"),
            ("name: a\ndescription: d\ncompatibility: \"\"", "1 to 500"),
            ("just words", "expected"),
        ] {
            let e = with(front).unwrap_err().to_string();
            assert!(e.contains(why), "{front}: {e}");
        }
        let long = with(&format!("name: a\ndescription: {}", "d".repeat(1025))).unwrap_err();
        assert!(long.to_string().contains("1025"), "{long}");
        assert!(with(&format!("name: a\ndescription: {}", "d".repeat(1024))).is_ok());
        let long = with(&format!(
            "name: a\ndescription: d\ncompatibility: {}",
            "c".repeat(501)
        ));
        assert!(long.is_err());
        for text in [
            "",
            "name: a\ndescription: d\n",
            "---\nname: a\ndescription: d\n",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn what_a_person_types_is_kept_word_for_word() {
        let what = "Answer in three short sentences.\n\n- Say \"please\"\n- Use C:\\path --- as it is\n---\nname: other";
        let text = written(
            " Clear \"emails\" ",
            "When I ask for an email:\nalways",
            what,
        )
        .unwrap();
        let s = parse(&text).unwrap();
        assert_eq!(s.name, "clear-emails");
        assert_eq!(s.title(), "Clear \"emails\"");
        assert_eq!(s.description, "When I ask for an email: always");
        assert_eq!(s.body, what);
        assert!(s.ignored.is_empty());
        assert_eq!(fingerprint(&text).len(), 64);
        assert_ne!(fingerprint(&text), fingerprint(&format!("{text} ")));
        for (title, when, what) in [("", "w", "x"), ("t", " ", "x"), ("t", "w", "\n")] {
            assert!(written(title, when, what).is_err());
        }
        assert!(written("t", &"w".repeat(1025), "x").is_err());
        assert!(written(&"t".repeat(61), "w", "x").is_err());
    }
}

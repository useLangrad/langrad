//! Texts, numbers and dates in the language of the reader. Texts are written
//! in English in the pages; the files in `apps/cli/src/app/languages` hold one
//! text on each line, in the same order in every language.

use crate::api::{self, Problem};
use serde::Deserialize;
use serde_json::json;
use std::{cell::RefCell, collections::HashMap, fmt::Display};
use wasm_bindgen::{JsCast, JsValue, prelude::wasm_bindgen};
use wasm_bindgen_futures::JsFuture;

pub const ALL: &[(&str, &str)] = &[
    ("en", "English"),
    ("ar", "العربية"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("ha", "Hausa"),
    ("id", "Bahasa Indonesia"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("sw", "Kiswahili"),
    ("am", "አማርኛ"),
    ("yo", "Yorùbá"),
    ("zh", "中文"),
];

const ENGLISH: &str = include_str!("../../cli/src/app/languages/en.txt");

#[derive(Default)]
struct Words {
    code: String,
    texts: HashMap<String, String>,
    no_repairs: bool,
}

thread_local! {
    static WORDS: RefCell<Words> = RefCell::default();
}

pub fn language() -> String {
    WORDS.with_borrow(|w| {
        if w.code.is_empty() {
            "en".into()
        } else {
            w.code.clone()
        }
    })
}

/// Whether this computer can run code in a closed copy. Without that, nothing
/// that needs it is offered.
pub fn repairs() -> bool {
    WORDS.with_borrow(|w| !w.no_repairs)
}

fn right_to_left() -> bool {
    WORDS.with_borrow(|w| w.code == "ar")
}

/// A text in the language of the reader. The argument is the English text.
pub fn t(text: &str) -> String {
    WORDS.with_borrow(|w| w.texts.get(text).cloned().unwrap_or_else(|| text.into()))
}

/// Like `t`, for a text with places: `tf("Version {n}", &[("n", &3)])`.
pub fn tf(text: &str, values: &[(&str, &dyn Display)]) -> String {
    let translated = t(text);
    let mut out = String::new();
    let mut rest = translated.as_str();
    while let Some((before, after)) = rest.split_once('{') {
        out += before;
        let Some((name, after)) = after.split_once('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        match values.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => out += &apart(&value.to_string()),
            None => out += &format!("{{{name}}}"),
        }
        rest = after;
    }
    out + rest
}

/// Marks an English text that is translated later, where `t` cannot be called.
pub const fn mark(text: &'static str) -> &'static str {
    text
}

/// Names and paths keep their own direction inside a right-to-left text.
pub fn apart(value: &str) -> String {
    if right_to_left() {
        format!("\u{2068}{value}\u{2069}")
    } else {
        value.into()
    }
}

#[derive(Deserialize)]
struct Sent {
    code: String,
    texts: HashMap<String, String>,
    repairs: Option<bool>,
}

/// Read the texts before the first page is drawn. Langrad on this computer
/// remembers the choice; without one the browser does, and the texts come from
/// the files next to the page. English is shown if neither works.
pub async fn load() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let like: Vec<String> = window
        .navigator()
        .languages()
        .iter()
        .filter_map(|l| l.as_string())
        .collect();
    let mut words = Words::default();
    if api::connected()
        && let Ok(sent) = api::call::<Sent>("language", json!({ "like": like })).await
    {
        words = Words {
            code: sent.code,
            texts: sent.texts,
            no_repairs: sent.repairs == Some(false),
        };
    } else if let Some(code) = wanted(chosen().as_deref(), &like)
        && let Some(texts) = file(code).await
    {
        words = Words {
            code: code.into(),
            texts,
            ..Words::default()
        };
    }
    if let Some(root) = window.document().and_then(|d| d.document_element()) {
        let code = if words.code.is_empty() {
            "en"
        } else {
            &words.code
        };
        let _ = root.set_attribute("lang", code);
        let _ = root.set_attribute("dir", if code == "ar" { "rtl" } else { "ltr" });
    }
    WORDS.set(words);
}

fn wanted(chosen: Option<&str>, like: &[String]) -> Option<&'static str> {
    let find = |code: &str| ALL.iter().find(|l| l.0 == code).map(|l| l.0);
    chosen.and_then(find).or_else(|| {
        like.iter()
            .find_map(|l| find(&l.split('-').next()?.to_lowercase()))
    })
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn chosen() -> Option<String> {
    storage()?.get_item("langrad-language").ok()?
}

/// The build writes the names of the files into the page.
async fn file(code: &str) -> Option<HashMap<String, String>> {
    let window = web_sys::window()?;
    let names = window.document()?.body()?.get_attribute("data-words")?;
    let name = names
        .split(' ')
        .find_map(|n| n.strip_prefix(code)?.strip_prefix('='))?;
    let reply = JsFuture::from(window.fetch_with_str(name)).await.ok()?;
    let reply: web_sys::Response = reply.dyn_into().ok()?;
    if !reply.ok() {
        return None;
    }
    let text = JsFuture::from(reply.text().ok()?).await.ok()?.as_string()?;
    Some(pairs(&text))
}

fn pairs(text: &str) -> HashMap<String, String> {
    let own = |s: &str| s.to_string();
    ENGLISH
        .lines()
        .map(own)
        .zip(text.lines().map(own))
        .collect()
}

/// Remember another language. The page must be loaded again to show it.
pub async fn choose(code: &str) -> Result<(), Problem> {
    if api::connected() {
        return api::tell("language", json!({ "choose": code })).await;
    }
    if let Some(s) = storage() {
        let _ = s.set_item("langrad-language", code);
    }
    Ok(())
}

// ---- numbers and dates

#[wasm_bindgen]
extern "C" {
    type Shown;
    #[wasm_bindgen(method, js_name = toLocaleString)]
    fn shown(this: &Shown, language: &str, options: &JsValue) -> String;
}

fn options(all: &[(&str, JsValue)]) -> JsValue {
    let o = js_sys::Object::new();
    for (name, value) in all {
        let _ = js_sys::Reflect::set(&o, &(*name).into(), value);
    }
    o.into()
}

/// A number with this many digits after the point.
pub fn number(n: f64, digits: u32) -> String {
    let digits = JsValue::from(digits);
    let o = options(&[
        ("minimumFractionDigits", digits.clone()),
        ("maximumFractionDigits", digits),
    ]);
    JsValue::from_f64(n)
        .unchecked_into::<Shown>()
        .shown(&language(), &o)
}

pub fn percent(part: f64) -> String {
    let o = options(&[
        ("style", "percent".into()),
        ("maximumFractionDigits", 0.into()),
    ]);
    JsValue::from_f64(part)
        .unchecked_into::<Shown>()
        .shown(&language(), &o)
}

/// 1500000000 as "1.5 GB".
pub fn size(bytes: u64) -> String {
    let (n, unit, digits) = match bytes {
        0..1_000 => (bytes as f64, "B", 0),
        1_000..1_000_000 => (bytes as f64 / 1e3, "KB", 0),
        1_000_000..1_000_000_000 => (bytes as f64 / 1e6, "MB", 0),
        _ => (bytes as f64 / 1e9, "GB", 1),
    };
    format!("{} {unit}", number(n, digits))
}

/// A day and time from seconds since 1970.
pub fn when(seconds: i64) -> String {
    let o = options(&[
        ("dateStyle", "medium".into()),
        ("timeStyle", "short".into()),
    ]);
    js_sys::Date::new(&JsValue::from_f64(seconds as f64 * 1000.0))
        .to_locale_string(&language(), &o)
        .into()
}

/// An exact decimal amount. It can have 18 places after the point; the first
/// four that matter are enough. Other text is returned as it is.
pub fn amount(exact: &str) -> String {
    let Some((sign, whole, rest)) = brief(exact) else {
        return exact.into();
    };
    // Whole numbers of any length stay exact.
    let o = options(&[("numberingSystem", "latn".into())]);
    let Ok(big) = js_sys::BigInt::new(&JsValue::from_str(whole)) else {
        return exact.into();
    };
    let whole = JsValue::from(big)
        .unchecked_into::<Shown>()
        .shown(&language(), &o);
    if rest.is_empty() {
        return format!("{sign}{whole}");
    }
    let half = JsValue::from_f64(1.5)
        .unchecked_into::<Shown>()
        .shown(&language(), &o);
    let point = half.chars().find(|c| !c.is_numeric()).unwrap_or('.');
    format!("{sign}{whole}{point}{rest}")
}

/// Sign, whole part and the digits after the point that are shown.
fn brief(exact: &str) -> Option<(&str, &str, &str)> {
    let digits = exact.trim_start_matches(['+', '-']);
    let sign = &exact[..exact.len() - digits.len()];
    let (whole, rest) = digits.split_once('.').unwrap_or((digits, ""));
    let all = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if sign.len() > 1 || whole.is_empty() || !all(whole) || !all(rest) {
        return None;
    }
    let zeros = rest.len() - rest.trim_start_matches('0').len();
    let places = if whole == "0" { zeros + 4 } else { 4 };
    let rest = rest[..places.min(rest.len())].trim_end_matches('0');
    Some((sign, whole, rest))
}

// ---- messages of the programs behind the page

/// Messages that most people meet, and what is shown instead. `{name}` stands
/// for any text and `{n}` for a number; a leading `*` for any start. All other
/// messages are shown as they are, in English.
#[rustfmt::skip]
const KNOWN: &[(&str, &str)] = &[
    ("not copied (links or possible secrets): {files}", mark("Not copied, because they are links or may hold secrets: {files}")),
    ("running the project's tests in a closed copy", mark("Running the tests in a closed copy")),
    ("trying to repair `{name}` in {file}", mark("Trying to repair {name} in {file}")),
    ("yes: the tests improved", mark("That helped: the tests improved")),
    ("no: the tests did not improve", mark("No, the tests did not improve")),
    ("no: it does not build or finish", mark("No, it does not build or does not finish")),
    ("no: the answer ", mark("No, the answer could not be used")),
    ("no: the corrected file ", mark("No, the answer could not be used")),
    ("tried {n} answers, the most allowed", mark("all {n} allowed answers were tried")),
    ("the time limit was reached", mark("the time limit was reached")),
    ("found no function in `src`", mark("no function in src was found that the failing tests use")),
    ("no answer made the tests pass", mark("no answer made the tests pass")),
    ("give the whole path of the folder", mark("Give the whole path of the folder, starting with /")),
    ("opening {path}: No such file or directory", mark("{path} was not found.")),
    ("{path} is not a Rust project", mark("{path} is not a Rust project: it has no Cargo.toml.")),
    ("the project is larger than 500 MB", mark("The project is larger than 500 MB.")),
    ("model {name} is not installed", mark("The model {name} is not installed.")),
    ("choose a worker or a model", mark("Choose a worker or a model first.")),
    ("Your worker is still busy", mark("Your worker is still busy with something else.")),
    ("This page is from an earlier start", mark("This page is from an earlier start. Open the address shown in the terminal.")),
    ("{file} was edited since this change was made;", mark("{file} was edited after this change was made. Nothing was changed.")),
    ("{file} was edited after this change;", mark("{file} was edited after this change was made. Nothing was changed.")),
    ("change {n} was already", mark("This change was already decided. Open the page again.")),
    ("change {n} is not in use", mark("This change was already decided. Open the page again.")),
    ("`{name}` was renamed, removed or added since", mark("{name} was renamed, removed or added since, so the versions cannot be compared.")),
    ("`{name}` is still the version with the problem", mark("{name} still has the problem. Correct it in the project first.")),
    ("the corrected answer is empty", mark("The corrected answer is empty.")),
    ("the corrected answer is the same", mark("The corrected answer is the same as the wrong one.")),
    ("a worker name may use", mark("A worker name may use letters, digits, - and _")),
    ("worker {name} already exists", mark("There is already a worker named {name}.")),
    ("version {n} is in use, or undo", mark("This version is in use, or undo could return to it. Undo first.")),
    ("version {n} is missing or damaged", mark("This version is missing or damaged. Nothing was changed.")),
    ("*does not match its pinned digest", mark("The downloaded file does not match the original. Nothing was installed.")),
    ("*No space left on device", mark("There is not enough free space on this computer.")),
    ("the question is {n} tokens", mark("The message is too long for this model.")),
    ("this looks like a private key", mark("This looks like a private key or a recovery phrase. Never give it to anyone, not even here.")),
    ("this is not an address", mark("This is not an address. An address is 0x and 40 letters or digits.")),
    ("this address has a typing mistake", mark("This address has a typing mistake.")),
    ("this address is already watched", mark("This address is already watched.")),
    ("*the chain service did not answer", mark("The chain service did not answer. The next check continues from here.")),
    ("*the chain service broke off", mark("The chain service did not answer. The next check continues from here.")),
    ("*the chain service is asked too often", mark("The chain service did not answer. The next check continues from here.")),
    ("*the chain service gave no usable", mark("The chain service did not answer. The next check continues from here.")),
    ("`{name}` no longer uses {calls}. Was that", mark("{name} no longer uses {calls}. Was that part of the problem, or a safeguard?")),
    ("`{name}` now uses {calls}, which can end the program", mark("{name} now uses {calls}, which can end the program")),
];

/// The parts of `text` that stand at the names in `form`, if it begins so.
fn found<'a>(form: &'a str, text: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    if let Some(inside) = form.strip_prefix('*') {
        return text.contains(inside).then(Vec::new);
    }
    let mut values = Vec::new();
    let (first, mut form) = form.split_at(form.find('{').unwrap_or(form.len()));
    let mut text = text.strip_prefix(first)?;
    while let Some(after) = form.strip_prefix('{') {
        let (name, after) = after.split_once('}')?;
        let (literal, next) = after.split_at(after.find('{').unwrap_or(after.len()));
        let line = &text[..text.find('\n').unwrap_or(text.len())];
        let end = if literal.is_empty() {
            line.len()
        } else {
            line.find(literal)?
        };
        let value = &text[..end];
        if value.is_empty() || name == "n" && !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        values.push((name, value));
        text = &text[end + literal.len()..];
        form = next;
    }
    Some(values)
}

/// A message of the programs behind the page in the language of the reader.
pub fn plain(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("the project's tests could not run in the closed copy") {
        let log = rest.find('\n').map(|at| &rest[at..]).unwrap_or_default();
        return tf(
            "The tests could not run in the closed copy. If a library is missing, run {command} in the project first.",
            &[("command", &"cargo fetch")],
        ) + log;
    }
    if text.starts_with("Rust is needed for this") {
        return tf(
            "Rust is needed for this. Install it from {url}",
            &[("url", &"https://rustup.rs")],
        );
    }
    if text.starts_with("https:")
        && text
            .split_once(": ")
            .is_some_and(|(_, why)| !why.starts_with("http status"))
    {
        return t("The download did not work. Check the internet connection.");
    }
    for (form, words) in KNOWN {
        if let Some(values) = found(form, text) {
            let values: Vec<(&str, &dyn Display)> = values
                .iter()
                .map(|(n, v)| (*n, v as &dyn Display))
                .collect();
            return tf(words, &values);
        }
    }
    text.into()
}

/// A worker as it is named in a change, with its version.
pub fn worker_name(worker: &str) -> String {
    let Some((name, version)) = worker.strip_suffix(')').and_then(|w| w.rsplit_once(" (")) else {
        return worker.into();
    };
    if version == "the untrained model" {
        return format!("{name} ({})", t("Untrained model"));
    }
    match version.strip_prefix("version ") {
        Some(n) => format!("{name} ({})", tf("Version {n}", &[("n", &n)])),
        None => worker.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, fs, path::Path};

    /// The first string of Rust source in `rest`, if it starts with one.
    fn literal(rest: &str) -> Option<String> {
        let mut chars = rest.trim_start().strip_prefix('"')?.chars();
        let mut out = String::new();
        loop {
            match chars.next()? {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    '\n' => chars = chars.as_str().trim_start().chars(),
                    'n' => out.push('\n'),
                    'u' => return None,
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
    }

    fn used(folder: &Path, all: &mut BTreeSet<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                used(&path, all);
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            let source = source.split("#[cfg(test)]").next().unwrap();
            for call in ["t(", "tf(", "mark("] {
                for (at, _) in source.match_indices(call) {
                    let before = source[..at].chars().next_back().unwrap_or(' ');
                    if !before.is_alphanumeric() && before != '_' && before != '.' {
                        all.extend(literal(&source[at + call.len()..]));
                    }
                }
            }
        }
    }

    #[test]
    fn every_text_of_the_pages_is_in_the_list() {
        let mut all = BTreeSet::new();
        used(
            Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            &mut all,
        );
        all.extend(crate::shell::Page::ALL.iter().map(|p| p.title()));
        assert!(all.len() > 100, "{}", all.len());
        let known: BTreeSet<_> = ENGLISH.lines().map(String::from).collect();
        let missing: Vec<_> = all.difference(&known).cloned().collect();
        assert!(missing.is_empty(), "not in en.txt:\n{}", missing.join("\n"));
    }

    #[test]
    fn every_language_has_every_text() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../cli/src/app/languages");
        assert_eq!(fs::read_dir(folder).unwrap().count(), ALL.len());
        for (code, _) in ALL {
            let text = fs::read_to_string(format!("{folder}/{code}.txt")).unwrap();
            assert_eq!(text.lines().count(), ENGLISH.lines().count(), "{code}");
            assert!(text.lines().all(|l| !l.trim().is_empty()), "{code}");
        }
    }

    #[test]
    fn known_messages_are_translated_and_others_kept() {
        for (from, to) in [
            (
                "trying to repair `a::b` in src/lib.rs",
                "Trying to repair a::b in src/lib.rs",
            ),
            (
                "opening /x y: No such file or directory (os error 2)",
                "/x y was not found.",
            ),
            (
                "tried 8 answers, the most allowed",
                "all 8 allowed answers were tried",
            ),
            (
                "tried some answers, the most allowed",
                "tried some answers, the most allowed",
            ),
            (
                "model.safetensors does not match its pinned digest",
                "The downloaded file does not match the original. Nothing was installed.",
            ),
            (
                "https://x: timed out",
                "The download did not work. Check the internet connection.",
            ),
            ("https://x: http status: 404", "https://x: http status: 404"),
            ("something new", "something new"),
            ("", ""),
        ] {
            assert_eq!(plain(from), to);
        }
        let log = plain("the project's tests could not run in the closed copy:\nline {n}\nmore");
        assert!(log.contains("cargo fetch") && log.ends_with("\nline {n}\nmore"));
        assert_eq!(worker_name("dev (version 3)"), "dev (Version 3)");
        assert_eq!(
            worker_name("dev (the untrained model)"),
            "dev (Untrained model)"
        );
        assert_eq!(worker_name("x (y)"), "x (y)");
    }

    #[test]
    fn values_are_put_in_once() {
        assert_eq!(tf("{a} and {b}", &[("a", &"{b}"), ("b", &2)]), "{b} and 2");
        assert_eq!(tf("{a} {", &[]), "{a} {");
        WORDS.set(Words {
            code: "ar".into(),
            texts: HashMap::from([("{a}!".into(), "؟{a}".into())]),
            ..Words::default()
        });
        assert_eq!(tf("{a}!", &[("a", &"x")]), "؟\u{2068}x\u{2069}");
        WORDS.take();
    }

    #[test]
    fn amounts_keep_the_digits_that_matter() {
        assert_eq!(brief("0.000012345678"), Some(("", "0", "00001234")));
        assert_eq!(brief("-12.50"), Some(("-", "12", "5")));
        assert_eq!(brief("+7"), Some(("+", "7", "")));
        for other in ["", "all", "1.2.3", "--1", ".5"] {
            assert_eq!(brief(other), None, "{other}");
        }
    }

    #[test]
    fn the_choice_of_the_user_comes_first() {
        let like = ["xx".to_string(), "pt-BR".into()];
        assert_eq!(wanted(Some("ja"), &like), Some("ja"));
        assert_eq!(wanted(Some("../x"), &like), Some("pt"));
        assert_eq!(wanted(None, &[]), None);
    }
}

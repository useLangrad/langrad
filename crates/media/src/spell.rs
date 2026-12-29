//! Writes text down in the signs of the phonetic alphabet the speaking model
//! was trained on. English comes from an open dictionary with rules for the
//! rest; Hindi is written as it is spoken, so rules are enough.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

#[derive(Clone, Copy, PartialEq)]
pub enum Tongue {
    English,
    Hindi,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    One(String),
    /// Depends on the use: VERB, NOUN, ADJ, VBD and so on
    Many(HashMap<String, Option<String>>),
}

pub struct Speller {
    words: HashMap<String, Entry>,
}

/// A piece of text: a word, a number, or a sign.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Token<'a> {
    Word(&'a str),
    Number(&'a str),
    Hindi(&'a str),
    Space,
    Sign(char),
}

const VOWELS: &str = "AIOQWYaiuæɑɒɔəɛɜɪʊʌᵻᵊ";
const PAUSES: &str = ";:,.!?—…";
/// After these a `t` between vowels is spoken as a quick d.
const TAPS: &str = "AIOWYiuæɑəɛɪɹʊʌ";

fn devanagari(c: char) -> bool {
    matches!(c, '\u{900}'..='\u{963}' | '\u{970}'..='\u{97f}' | '\u{200c}' | '\u{200d}')
}

fn digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{966}'..='\u{96f}')
}

fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut out: Vec<Token> = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let end = |ok: &dyn Fn(char, Option<char>) -> bool| {
            rest.char_indices()
                .find(|(i, c)| !ok(*c, rest[i + c.len_utf8()..].chars().next()))
                .map_or(rest.len(), |(i, _)| i)
        };
        let after = |d: Option<char>, f: fn(char) -> bool| d.is_some_and(f);
        let len = if devanagari(c) {
            let n = end(&|c, _| devanagari(c));
            out.push(Token::Hindi(&rest[..n]));
            n
        } else if c.is_alphabetic() {
            let n = end(&|c, next| {
                c.is_alphabetic() && !devanagari(c)
                    || matches!(c, '\'' | '’') && after(next, char::is_alphabetic)
            });
            out.push(Token::Word(&rest[..n]));
            n
        } else if digit(c) {
            let n = end(&|c, next| digit(c) || matches!(c, '.' | ',') && after(next, digit));
            out.push(Token::Number(&rest[..n]));
            n
        } else {
            out.push(match c {
                c if c.is_whitespace() => Token::Space,
                '।' | '॥' => Token::Sign('.'),
                '–' => Token::Sign('—'),
                c => Token::Sign(c),
            });
            c.len_utf8()
        };
        rest = &rest[len..];
    }
    out
}

impl Speller {
    pub fn load(dir: &Path) -> Result<Self> {
        let mut words = HashMap::new();
        // The second list is checked by people and replaces the first.
        for name in ["us_silver.json", "us_gold.json"] {
            let raw = std::fs::read(dir.join(name))
                .with_context(|| format!("the speaking model has no {name}"))?;
            words.extend(serde_json::from_slice::<HashMap<String, Entry>>(&raw)?);
        }
        Ok(Self { words })
    }

    pub fn spell(&self, text: &str, tongue: Tongue) -> String {
        let all = tokens(text);
        // Backwards, because "the" and "to" depend on the sound after them.
        let mut parts: Vec<String> = Vec::new();
        let mut next: Option<bool> = None;
        for (i, t) in all.iter().enumerate().rev() {
            let before = i.checked_sub(1).map(|i| all[i]);
            let after = all.get(i + 1).copied();
            let part = match *t {
                Token::Hindi(w) => hindi(w),
                Token::Word(w) => self.english(w, &all, i, next),
                Token::Number(n) => {
                    let plain: String = n
                        .chars()
                        .map(|c| match c {
                            '\u{966}'..='\u{96f}' => {
                                char::from(b'0' + (u32::from(c) - 0x966) as u8)
                            }
                            c => c,
                        })
                        .collect();
                    self.number(&plain, before, after, tongue)
                }
                Token::Space => " ".to_string(),
                Token::Sign(c) => {
                    let name = match (c, tongue) {
                        ('%', Tongue::English) => " percent ",
                        ('&', Tongue::English) => " and ",
                        ('+', Tongue::English) => " plus ",
                        ('@', Tongue::English) => " at ",
                        ('=', Tongue::English) => " equals ",
                        ('%', Tongue::Hindi) => " प्रतिशत ",
                        ('&' | '+', Tongue::Hindi) => " और ",
                        ('=', Tongue::Hindi) => " बराबर ",
                        _ => "",
                    };
                    let title = matches!(before, Some(Token::Word(w))
                        if c == '.' && ["Mr", "Mrs", "Ms", "Dr", "St", "vs", "Prof"].contains(&w));
                    if !name.is_empty() {
                        self.spell(name, tongue)
                    } else if title || (c == ':' && matches!(after, Some(Token::Number(_)))) {
                        " ".to_string()
                    } else if PAUSES.contains(c) || "\"“”()".contains(c) {
                        c.to_string()
                    } else if c == '-'
                        && matches!((before, after), (Some(Token::Space), Some(Token::Space)))
                    {
                        "—".to_string()
                    } else if "/_-".contains(c) {
                        " ".to_string()
                    } else {
                        String::new()
                    }
                }
            };
            if let Some(c) = part.chars().find(|c| {
                VOWELS.contains(*c)
                    || PAUSES.contains(*c)
                    || c.is_alphabetic() && !"ˈˌ".contains(*c)
            }) {
                next = (!PAUSES.contains(c)).then(|| VOWELS.contains(c));
            }
            parts.push(part);
        }
        let mut out = String::new();
        for c in parts.iter().rev().flat_map(|p| p.chars()) {
            if ";:,.!?…)".contains(c) {
                out.truncate(out.trim_end().len());
            }
            if c != ' ' || !(out.is_empty() || out.ends_with(' ')) {
                out.push(c);
            }
        }
        out.trim_end().to_string()
    }

    fn entry(&self, word: &str, usage: &[&str]) -> Option<String> {
        match self.words.get(word)? {
            Entry::One(s) => Some(s.clone()),
            Entry::Many(m) => {
                let special = usage.iter().find_map(|u| m.get(*u));
                special.or_else(|| m.get("DEFAULT"))?.clone()
            }
        }
    }

    /// Letter by letter, with the weight on the last one.
    fn letters(&self, word: &str) -> String {
        let all: Vec<String> = word
            .chars()
            .filter_map(|c| self.entry(&c.to_uppercase().to_string(), &[]))
            .map(|s| s.replace(['ˈ', 'ˌ'], ""))
            .collect();
        all.iter()
            .enumerate()
            .map(|(i, s)| {
                let mark = if i + 1 == all.len() { 'ˈ' } else { 'ˌ' };
                stressed(s, mark)
            })
            .collect()
    }

    fn known(&self, word: &str, usage: &[&str]) -> Option<String> {
        if let Some(s) = self.entry(word, usage) {
            return Some(s);
        }
        let mut c = word.chars();
        let first = c.next()?;
        let capital: String = first.to_uppercase().chain(c).collect();
        self.entry(&capital, usage)
    }

    /// A word that is a known word with an ending.
    fn ending(&self, word: &str, usage: &[&str]) -> Option<String> {
        let find = |stem: &str| (stem.len() > 1).then(|| self.known(stem, usage)).flatten();
        let last = |s: &str| s.chars().last().unwrap_or(' ');
        let tapped = |s: &str| {
            let short = s.strip_suffix('t')?;
            TAPS.contains(last(short)).then(|| format!("{short}ɾ"))
        };
        // "stopped" and "stopping" double the last letter.
        let single = |stem: &str| {
            let b = stem.as_bytes();
            let n = b.len();
            (n > 2 && b[n - 1] == b[n - 2])
                .then(|| find(&stem[..n - 1]))
                .flatten()
        };
        if let Some(stem) = word.strip_suffix('s') {
            let short = stem.strip_suffix('\'');
            let s = short
                .and_then(find)
                .or_else(|| find(stem))
                .or_else(|| stem.strip_suffix('e').and_then(find))
                .or_else(|| find(&format!("{}y", stem.strip_suffix("ie")?)));
            if let Some(s) = s {
                let end = match last(&s) {
                    'p' | 't' | 'k' | 'f' | 'θ' => "s",
                    's' | 'z' | 'ʃ' | 'ʒ' | 'ʧ' | 'ʤ' => "ᵻz",
                    _ => "z",
                };
                return Some(s + end);
            }
        }
        if let Some(stem) = word.strip_suffix("ed") {
            let s = find(&format!("{stem}e"))
                .or_else(|| find(stem))
                .or_else(|| single(stem))
                .or_else(|| find(&format!("{}y", stem.strip_suffix('i')?)));
            if let Some(s) = s {
                return Some(match last(&s) {
                    'p' | 'k' | 'f' | 'θ' | 'ʃ' | 's' | 'ʧ' => s + "t",
                    'd' => s + "ᵻd",
                    't' => tapped(&s).unwrap_or(s) + "ᵻd",
                    _ => s + "d",
                });
            }
        }
        if let Some(stem) = word.strip_suffix("ing") {
            let s = find(stem)
                .or_else(|| find(&format!("{stem}e")))
                .or_else(|| single(stem));
            if let Some(s) = s {
                return Some(tapped(&s).unwrap_or(s) + "ɪŋ");
            }
        }
        for (end, sound) in [("ly", "li"), ("ness", "nəs"), ("less", "ləs"), ("er", "əɹ")] {
            if let Some(s) = word.strip_suffix(end).and_then(|stem| {
                let e = (end == "er").then(|| find(&format!("{stem}e"))).flatten();
                e.or_else(|| find(stem)).or_else(|| single(stem))
            }) {
                return Some(s + sound);
            }
        }
        None
    }

    fn plain(&self, word: &str, usage: &[&str]) -> String {
        if let Some(s) = self.known(word, usage).or_else(|| self.ending(word, usage)) {
            return s;
        }
        // Two known words in one, such as "keyframe"
        let cut = (3..word.len().saturating_sub(2))
            .filter(|i| word.is_char_boundary(*i))
            .filter_map(|i| {
                let a = self.known(&word[..i], &["NOUN"])?;
                let b = self
                    .known(&word[i..], &["NOUN"])
                    .or_else(|| self.ending(&word[i..], &["NOUN"]))?;
                Some((
                    i.min(word.len() - i),
                    a + &b.replace('ˌ', "").replace('ˈ', "ˌ"),
                ))
            })
            .max_by_key(|(balance, _)| *balance);
        match cut {
            Some((_, s)) => s,
            None if word.contains(['a', 'e', 'i', 'o', 'u', 'y']) || !word.is_ascii() => {
                guess(word)
            }
            None => self.letters(word),
        }
    }

    fn english(&self, word: &str, all: &[Token], i: usize, next: Option<bool>) -> String {
        let straight = word.replace('’', "'");
        let word = straight.as_str();
        let low = word.to_lowercase();
        let neighbour = |t: Option<&Token>| match t {
            Some(Token::Word(w)) => w.to_lowercase().replace('’', "'"),
            _ => String::new(),
        };
        let before = |n: usize| neighbour(i.checked_sub(2 * n).and_then(|i| all.get(i)));
        let (left, right) = (before(1), neighbour(all.get(i + 2)));
        let upper = |w: &str| w.chars().all(|c| c.is_uppercase() || c == '\'');
        // Inside a sentence written in capitals they mean nothing.
        let shouting = all
            .iter()
            .filter(|t| matches!(t, Token::Word(w) if w.len() > 1))
            .all(|t| matches!(t, Token::Word(w) if upper(w)));
        if matches!(i.checked_sub(1).map(|i| all[i]), Some(Token::Number(_)))
            && matches!(low.as_str(), "st" | "nd" | "rd" | "th")
        {
            return String::new(); // Spoken as part of the number
        }
        match low.as_str() {
            "a" if word == "a" || i == 0 || right.is_empty() => {
                return if right.is_empty() { "ˈA" } else { "ɐ" }.into();
            }
            "an" => return "ɐn".into(),
            "i" => return "ˌI".into(),
            "am" if next.is_some() && word == "am" => return "ɐm".into(),
            "the" => return if next == Some(true) { "ði" } else { "ðə" }.into(),
            "to" => {
                return match next {
                    None => self.entry("to", &[]).unwrap_or_else(|| "tˈu".into()),
                    Some(true) => "tʊ".into(),
                    Some(false) => "tə".into(),
                };
            }
            "in" => return if next.is_none() { "ˈɪn" } else { "ɪn" }.into(),
            "vs" => return self.plain("versus", &[]),
            _ => {}
        }
        if word.chars().count() > 1 && upper(word) && !shouting {
            let count = word.chars().count();
            // "NASA" is a word; "US" and "GPU" are letters.
            if let Some(s) = self.entry(word, &[]) {
                return finish(&s);
            }
            if count <= 3 || (count <= 5 && self.known(&low, &[]).is_none()) {
                return finish(&self.letters(word));
            }
        }
        // Mixed writing such as "iPhone" or "GitHub" is several words.
        let hump = word
            .char_indices()
            .skip(1)
            .find(|(j, c)| c.is_uppercase() && word[..*j].ends_with(char::is_lowercase));
        if let Some((j, _)) = hump
            && self.known(&low, &[]).is_none()
        {
            let (a, b) = word.split_at(j);
            let a = if a.len() == 1 {
                self.letters(a)
            } else {
                self.english(a, &[Token::Word("x")], 0, None)
            };
            return a + &self
                .english(b, &[Token::Word("x")], 0, None)
                .replace('ˈ', "ˌ");
        }
        let is = |w: &str, list: &str| !w.is_empty() && list.split(' ').any(|l| l == w);
        const HELPERS: &str = "to will would can could should must may might shall do does did don't \
            doesn't didn't won't can't let's please not i you we they who";
        const MARKERS: &str = "a an the this that my your his her its our their some any no each \
            every of in on at for with from by new old good more first";
        let usage: &[&str] = if low == "used" {
            if right == "to" { &["VBD"] } else { &[] }
        } else if is(&left, "have has had was were been be is are being")
            || is(&before(2), "have has had")
        {
            &["VBN", "VBD", "ADJ", "JJ"]
        } else if is(&left, HELPERS) {
            &["VERB", "VBP", "VB"]
        } else if is(&left, MARKERS) {
            &["NOUN", "ADJ"]
        } else if next.is_none() && right.is_empty() {
            &["None"]
        } else {
            &[]
        };
        finish(&if self.words.contains_key(word) {
            self.entry(word, usage)
                .unwrap_or_else(|| self.letters(word))
        } else {
            self.plain(&low, usage)
        })
    }

    fn number(
        &self,
        n: &str,
        before: Option<Token>,
        after: Option<Token>,
        tongue: Tongue,
    ) -> String {
        // "1,234" and "1.5", but "1.2.3" is read part by part.
        let commas: Vec<&str> = n.split(',').collect();
        let grouped = commas[1..]
            .iter()
            .all(|g| g.len() >= 2 && g[..2].parse::<u8>().is_ok());
        let joined = n.replace(',', if grouped { "" } else { "." });
        let parts: Vec<&str> = joined.split('.').collect();
        let digits = |s: &str| -> Vec<String> {
            s.bytes()
                .map(|b| count(u64::from(b - b'0'), tongue))
                .collect()
        };
        let whole = |s: &str| match s.parse::<u64>() {
            Ok(v) if s.len() <= 15 && (s.len() == 1 || !s.starts_with('0')) => {
                vec![count(v, tongue)]
            }
            _ => digits(s),
        };
        let point = if tongue == Tongue::Hindi {
            "दशमलव"
        } else {
            "point"
        };
        let mut words = match parts.as_slice() {
            [one] => {
                let year = one.len() == 4 && !n.contains(',') && one.starts_with(['1', '2']);
                match one.parse::<u64>() {
                    Ok(v) if year && tongue == Tongue::English => vec![self::year(v)],
                    _ => whole(one),
                }
            }
            [a, b] => [whole(a), vec![point.to_string()], digits(b)].concat(),
            all => {
                let mut out = whole(all[0]);
                for p in &all[1..] {
                    out.push(point.to_string());
                    out.extend(whole(p));
                }
                out
            }
        };
        if let Some(Token::Word(end)) = after {
            let small = joined.parse::<u64>().ok();
            if let (Some(v), "st" | "nd" | "rd" | "th") = (small, end) {
                words = vec![ordinal(&count(v, tongue))];
            }
        }
        if let Some(Token::Sign(s)) = before {
            let one = joined == "1";
            let name = match (s, tongue) {
                ('$', Tongue::English) => ["dollar", "dollars"],
                ('£', Tongue::English) => ["pound", "pounds"],
                ('€', Tongue::English) => ["euro", "euros"],
                ('₹', Tongue::English) => ["rupee", "rupees"],
                ('$', Tongue::Hindi) => ["डॉलर", "डॉलर"],
                ('₹', Tongue::Hindi) => ["रुपया", "रुपये"],
                ('€', Tongue::Hindi) => ["यूरो", "यूरो"],
                ('£', Tongue::Hindi) => ["पाउंड", "पाउंड"],
                ('-' | '−', Tongue::English) => {
                    words.insert(0, "minus".into());
                    [""; 2]
                }
                _ => [""; 2],
            };
            words.push(name[usize::from(!one)].to_string());
        }
        let text = words.join(" ");
        let mut out = String::from(" ");
        for w in text.split_whitespace() {
            out += &match tongue {
                Tongue::Hindi => hindi(w),
                Tongue::English => finish(&self.plain(w, &[])),
            };
            out.push(' ');
        }
        out
    }
}

/// The signs this version of the voice was trained with.
fn finish(s: &str) -> String {
    s.replace('ɾ', "T").replace('ʔ', "t")
}

/// Put a stress mark before the first vowel.
fn stressed(s: &str, mark: char) -> String {
    match s.char_indices().find(|(_, c)| VOWELS.contains(*c)) {
        Some((i, _)) => format!("{}{mark}{}", &s[..i], &s[i..]),
        None => s.to_string(),
    }
}

/// English spelling rules for words no list knows.
fn guess(word: &str) -> String {
    const RULES: &[(&str, &str)] = &[
        ("tion", "ʃən"),
        ("sion", "ʒən"),
        ("ture", "ʧəɹ"),
        ("ough", "O"),
        ("augh", "ɔ"),
        ("eigh", "A"),
        ("igh", "I"),
        ("tch", "ʧ"),
        ("dge", "ʤ"),
        ("sch", "sk"),
        ("eau", "O"),
        ("ch", "ʧ"),
        ("sh", "ʃ"),
        ("th", "θ"),
        ("ph", "f"),
        ("gh", "ɡ"),
        ("wh", "w"),
        ("ck", "k"),
        ("ng", "ŋ"),
        ("nk", "ŋk"),
        ("qu", "kw"),
        ("kn", "n"),
        ("wr", "ɹ"),
        ("ai", "A"),
        ("ay", "A"),
        ("ea", "i"),
        ("ee", "i"),
        ("ei", "A"),
        ("ey", "i"),
        ("ie", "i"),
        ("oa", "O"),
        ("oi", "Y"),
        ("oy", "Y"),
        ("oo", "u"),
        ("ou", "W"),
        ("ow", "W"),
        ("au", "ɔ"),
        ("aw", "ɔ"),
        ("ew", "u"),
        ("ue", "u"),
        ("ar", "ɑɹ"),
        ("er", "əɹ"),
        ("ir", "ɜɹ"),
        ("or", "ɔɹ"),
        ("ur", "ɜɹ"),
        ("aa", "ɑ"),
        ("b", "b"),
        ("c", "k"),
        ("d", "d"),
        ("f", "f"),
        ("g", "ɡ"),
        ("h", "h"),
        ("j", "ʤ"),
        ("k", "k"),
        ("l", "l"),
        ("m", "m"),
        ("n", "n"),
        ("p", "p"),
        ("q", "k"),
        ("r", "ɹ"),
        ("s", "s"),
        ("t", "t"),
        ("v", "v"),
        ("w", "w"),
        ("x", "ks"),
        ("y", "j"),
        ("z", "z"),
    ];
    const LONG: [(char, &str, &str); 6] = [
        ('a', "A", "æ"),
        ('e', "i", "ɛ"),
        ('i', "I", "ɪ"),
        ('o', "O", "ɑ"),
        ('u', "u", "ʌ"),
        ('y', "I", "ɪ"),
    ];
    // Letters with marks are read like the plain ones.
    let plain: String = word
        .chars()
        .filter_map(|c| match c {
            'à'..='å' => Some('a'),
            'ç' => Some('s'),
            'è'..='ë' => Some('e'),
            'ì'..='ï' => Some('i'),
            'ñ' => Some('n'),
            'ò'..='ö' | 'ø' => Some('o'),
            'ù'..='ü' => Some('u'),
            c => c.is_ascii_alphabetic().then_some(c),
        })
        .collect();
    let vowel = |i: usize| plain[i..].starts_with(['a', 'e', 'i', 'o', 'u', 'y']);
    let mut out = String::new();
    let mut i = 0;
    while i < plain.len() {
        let rest = &plain[i..];
        let c = char::from(plain.as_bytes()[i]);
        let last = i + 1 == plain.len();
        let soft = rest[1..].starts_with(['e', 'i', 'y']);
        // Double letters sound once, and an e at the end not at all.
        let doubled = i > 0 && plain[i - 1..].starts_with(c) && !vowel(i);
        let (len, sound) = if doubled || last && c == 'e' && i > 1 {
            (1, "")
        } else if last && c == 'y' && i > 0 {
            (1, "i")
        } else if last && c == 'a' && i > 0 {
            (1, "ə")
        } else if last && c == 'o' {
            (1, "O")
        } else if c == 'c' && soft {
            (1, "s")
        } else if c == 'g' && soft {
            (1, "ʤ")
        } else if c == 'y' && i == 0 {
            (1, "j")
        } else if let Some((r, s)) = RULES.iter().find(|(r, _)| {
            rest.starts_with(r)
                && c != 'y'
                && !(r.ends_with('r') && r.len() == 2 && i + 2 < plain.len() && vowel(i + 2))
        }) {
            (r.len(), *s)
        } else {
            let (_, long, short) = LONG.iter().find(|(v, ..)| *v == c).unwrap_or(&LONG[0]);
            // "ake": a vowel, one consonant and a silent e at the end
            let silent = rest.len() == 3 && rest.ends_with('e') && !vowel(i + 1);
            (1, if silent { *long } else { *short })
        };
        out += sound;
        i += len;
    }
    stressed(&out, 'ˈ')
}

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const HINDI: &str = "शून्य एक दो तीन चार पाँच छह सात आठ नौ दस ग्यारह बारह तेरह चौदह पंद्रह सोलह सत्रह अठारह \
उन्नीस बीस इक्कीस बाईस तेईस चौबीस पच्चीस छब्बीस सत्ताईस अट्ठाईस उनतीस तीस इकतीस बत्तीस तैंतीस चौंतीस पैंतीस छत्तीस \
सैंतीस अड़तीस उनतालीस चालीस इकतालीस बयालीस तैंतालीस चौवालीस पैंतालीस छियालीस सैंतालीस अड़तालीस उनचास पचास इक्यावन बावन \
तिरपन चौवन पचपन छप्पन सत्तावन अट्ठावन उनसठ साठ इकसठ बासठ तिरसठ चौंसठ पैंसठ छियासठ सड़सठ अड़सठ उनहत्तर सत्तर इकहत्तर \
बहत्तर तिहत्तर चौहत्तर पचहत्तर छिहत्तर सतहत्तर अठहत्तर उन्यासी अस्सी इक्यासी बयासी तिरासी चौरासी पचासी छियासी सत्तासी \
अट्ठासी नवासी नब्बे इक्यानवे बानवे तिरानवे चौरानवे पचानवे छियानवे सत्तानवे अट्ठानवे निन्यानवे";

fn count(n: u64, tongue: Tongue) -> String {
    let big: &[(u64, &str)] = match tongue {
        Tongue::Hindi if n < 100 => {
            return HINDI
                .split_whitespace()
                .nth(n as usize)
                .unwrap_or("")
                .into();
        }
        Tongue::Hindi => &[
            (10_000_000, "करोड़"),
            (100_000, "लाख"),
            (1000, "हज़ार"),
            (100, "सौ"),
        ],
        Tongue::English if n < 20 => return ONES[n as usize].into(),
        Tongue::English if n < 100 => {
            let (a, b) = (TENS[n as usize / 10], n % 10);
            return if b == 0 {
                a.into()
            } else {
                format!("{a} {}", ONES[b as usize])
            };
        }
        Tongue::English => &[
            (1_000_000_000_000, "trillion"),
            (1_000_000_000, "billion"),
            (1_000_000, "million"),
            (1000, "thousand"),
            (100, "hundred"),
        ],
    };
    let (size, name) = big.iter().find(|(s, _)| n >= *s).unwrap_or(&(100, ""));
    let head = format!("{} {name}", count(n / size, tongue));
    if n.is_multiple_of(*size) {
        head
    } else {
        format!("{head} {}", count(n % size, tongue))
    }
}

fn year(n: u64) -> String {
    let (a, b) = (n / 100, n % 100);
    let e = |n| count(n, Tongue::English);
    match (a % 10, b) {
        (0, 0..=9) => e(n),
        (_, 0) => format!("{} hundred", e(a)),
        (_, 1..=9) => format!("{} oh {}", e(a), e(b)),
        _ => format!("{} {}", e(a), e(b)),
    }
}

fn ordinal(words: &str) -> String {
    let (head, last) = words.rsplit_once(' ').map_or(("", words), |(h, l)| (h, l));
    let last = match last {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        l => l
            .strip_suffix('y')
            .map_or(format!("{l}th"), |l| format!("{l}ieth")),
    };
    format!("{head} {last}")
}

/// One spoken unit of Hindi: consonants, then a vowel.
#[derive(Default, Debug)]
struct Unit {
    before: Vec<&'static str>,
    vowel: &'static str,
    nasal: bool,
    /// Written with a moon and a dot
    moon: bool,
    /// The vowel is the one that is not written.
    silent: bool,
    after: &'static str,
}

fn consonant(c: char, dotted: bool) -> Option<&'static str> {
    Some(match (c, dotted) {
        ('क', true) | ('\u{958}', _) => "q",
        ('ख', true) | ('\u{959}', _) => "x",
        ('ग', true) | ('\u{95a}', _) => "ɣ",
        ('ज', true) | ('\u{95b}', _) => "z",
        ('ड', true) | ('\u{95c}', _) => "r.",
        ('ढ', true) | ('\u{95d}', _) => "r.h",
        ('फ', true) | ('\u{95e}', _) => "f",
        ('क', _) => "k",
        ('ख', _) => "kʰ",
        ('ग', _) => "ɡ",
        ('घ', _) => "ɡʰ",
        ('ङ', _) => "ŋ",
        ('च', _) => "c",
        ('छ', _) => "cʰ",
        ('ज', _) => "ɟ",
        ('झ', _) => "ɟʰ",
        ('ञ', _) => "ɲ",
        ('ट', _) => "ʈ",
        ('ठ', _) => "ʈʰ",
        ('ड', _) => "ɖ",
        ('ढ', _) => "ɖʰ",
        ('ण', _) => "ɳ",
        ('त', _) => "t",
        ('थ', _) => "tʰ",
        ('द', _) => "d",
        ('ध', _) => "dʰ",
        ('न' | 'ऩ', _) => "n",
        ('प', _) => "p",
        ('फ', _) => "pʰ",
        ('ब', _) => "b",
        ('भ', _) => "bʰ",
        ('म', _) => "m",
        ('य' | '\u{95f}', _) => "j",
        ('र' | 'ऱ', _) => "ɾ",
        ('ल' | 'ळ' | 'ऴ', _) => "l",
        ('व', _) => "ʋ",
        ('श', _) => "ʃ",
        ('ष', _) => "ʂ",
        ('स', _) => "s",
        ('ह', _) => "h",
        _ => return None,
    })
}

fn vowel(c: char) -> Option<&'static str> {
    Some(match c {
        'अ' => "ə",
        'आ' | 'ा' => "aː",
        'इ' | 'ि' => "ɪ",
        'ई' | 'ी' => "iː",
        'उ' | 'ु' => "ʊ",
        'ऊ' | 'ू' => "uː",
        'ऋ' | 'ृ' => "ɾɪ",
        'ए' | 'े' | 'ऎ' | 'ॆ' => "eː",
        'ऐ' | 'ै' | 'ऍ' | 'ॅ' => "ɛː",
        'ओ' | 'ो' | 'ऒ' | 'ॊ' => "oː",
        'औ' | 'ौ' => "ɔː",
        'ऑ' | 'ॉ' => "ɔ",
        _ => return None,
    })
}

/// How a Hindi word is spoken.
fn hindi(word: &str) -> String {
    let c: Vec<char> = word
        .chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}'))
        .collect();
    let mut units: Vec<Unit> = Vec::new();
    let mut open: Vec<&'static str> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let dotted = c.get(i + 1) == Some(&'\u{93c}');
        if let Some(s) = consonant(c[i], dotted) {
            i += 1 + usize::from(dotted);
            // ज्ञ is spoken like gy.
            if s == "ɲ" && open.last() == Some(&"ɟ") {
                open.pop();
                open.extend(["ɡ", "j"]);
            } else {
                open.push(s);
            }
            if c.get(i) == Some(&'्') {
                i += 1;
                continue;
            }
            let written = c
                .get(i)
                .filter(|c| !matches!(c, 'अ'..='औ'))
                .and_then(|c| vowel(*c));
            i += usize::from(written.is_some());
            units.push(Unit {
                before: std::mem::take(&mut open),
                vowel: written.unwrap_or("ə"),
                silent: written.is_none(),
                ..Unit::default()
            });
            continue;
        }
        if let Some(v) = vowel(c[i]) {
            units.push(Unit {
                before: std::mem::take(&mut open),
                vowel: v,
                ..Unit::default()
            });
        } else if let Some(u) = units.last_mut() {
            match c[i] {
                'ं' | 'ँ' => (u.nasal, u.silent, u.moon) = (true, false, c[i] == 'ँ'),
                'ः' => (u.after, u.silent) = ("h", false),
                _ => {}
            }
        }
        i += 1;
    }
    if units.is_empty() {
        return open.concat();
    }
    // The unwritten vowel is dropped at the end of a word, except where the
    // consonants before it could not be spoken without it.
    let n = units.len();
    if n > 1 && units[n - 1].silent {
        let b = &units[n - 1].before;
        let hard = b.len() > 1
            && matches!(b[b.len() - 1], "j" | "ɾ" | "n" | "m" | "ʋ" | "l")
            && !matches!(b[b.len() - 2], "ɾ" | "n" | "m" | "l")
            && b[b.len() - 1] != b[b.len() - 2];
        if !hard {
            units[n - 1].vowel = "";
        }
    }
    // And between single consonants with vowels on both sides.
    for i in (1..n.saturating_sub(1)).rev() {
        let single = |u: &Unit| u.before.len() == 1;
        if units[i].silent
            && single(&units[i])
            && units[i].before[0] != "h"
            && single(&units[i + 1])
            && !units[i + 1].vowel.is_empty()
            && !units[i - 1].vowel.is_empty()
        {
            units[i].vowel = "";
        }
    }
    let spoken: Vec<usize> = (0..n).filter(|i| !units[*i].vowel.is_empty()).collect();
    // Consonants that close the syllable of each vowel
    let coda = |s: usize| -> usize {
        let from = spoken[s] + 1;
        let to = spoken.get(s + 1).copied();
        let silent: usize = (from..to.unwrap_or(n)).map(|i| units[i].before.len()).sum();
        silent + to.map_or(0, |t| units[t].before.len().saturating_sub(1))
    };
    let long = |s: usize| {
        let u = &units[spoken[s]];
        u.vowel.ends_with('ː') || (u.nasal && u.vowel != "ə")
    };
    let weight = |s: usize| {
        let own = usize::from(units[spoken[s]].nasal && units[spoken[s]].vowel == "ə");
        1 + usize::from(long(s)) + (coda(s) + own).min(2)
    };
    let count = spoken.len();
    let stress = if count > 1 && weight(count - 1) > 2 {
        count - 1
    } else {
        (0..count - 1).rev().find(|s| weight(*s) > 1).unwrap_or(0)
    };
    let mark = match word {
        "है" | "हैं" | "का" | "के" | "की" | "को" | "था" | "थे" | "थी" | "ये" | "वे" | "मैं" | "और" | "से"
        | "भी" | "तो" | "ही" | "में" | "क्या" => "",
        "यह" | "वह" | "आप" | "मेरा" | "मेरी" | "मेरे" | "हम" | "तुम" | "मुझे" | "उसका" | "उसकी"
        | "उसके" | "रहा" | "रहे" | "रही" => "ˌ",
        _ => "ˈ",
    };
    let mut out = String::new();
    let mut syllable = 0;
    for (i, u) in units.iter().enumerate() {
        let next = units.get(i + 1);
        for (j, b) in u.before.iter().enumerate() {
            let closes = j + 1 < u.before.len();
            let double = j > 0 && u.before[j - 1] == *b;
            if double && !matches!(*b, "l" | "n" | "m" | "b" | "s") {
                out.push('ː');
            } else if closes && *b == "ɾ" {
                out.push('r'); // Rolled before another consonant
            } else if *b == "ʂ" && j > 0 && u.before[j - 1] == "k" {
                out.push('ʃ');
            } else if closes
                && matches!(
                    (*b, u.before[j + 1]),
                    ("c", "cʰ") | ("ʈ", "ʈʰ") | ("t", "tʰ")
                )
            {
                out += u.before[j + 1];
            } else {
                out += b;
            }
        }
        if u.vowel.is_empty() {
            continue;
        }
        let stressed = syllable == stress && !mark.is_empty();
        // The mark stands before the vowel, as in the training data.
        let (head, vowel) = match u.vowel.strip_prefix('ɾ') {
            Some(v) => ("ɾ", v),
            None => ("", u.vowel),
        };
        out += head;
        if stressed {
            out += mark;
        }
        syllable += 1;
        let end = next.is_none() && u.after.is_empty();
        let vowel = match vowel {
            "ə" if stressed && mark == "ˈ" => "ʌ",
            "ə" if next.is_some_and(|n| n.before == ["j"] && n.vowel.is_empty()) => "ɛ",
            "iː" | "ɪ" if u.nasal => "i",
            "uː" | "ʊ" if u.nasal => "u",
            "iː" if end => "i",
            "uː" if end => "u",
            "aː" if u.nasal => "a",
            "ɛː" if u.nasal => "ɛ",
            "oː" if u.nasal => "o",
            v => v,
        };
        let following = next.and_then(|n| n.before.first()).copied();
        match (u.nasal, u.vowel, following) {
            (false, ..) => out += vowel,
            (true, "ə", Some(f)) => {
                out += vowel;
                out += match f.trim_end_matches('ʰ') {
                    "k" | "ɡ" | "q" | "x" | "ɣ" => "ŋ",
                    "c" | "ɟ" => "ɲ",
                    "ʈ" | "ɖ" | "r." => "ɳ",
                    "p" | "b" | "m" | "f" | "ʋ" => "m",
                    _ => "n",
                };
            }
            _ => {
                let (v, length) = vowel.strip_suffix('ː').map_or((vowel, ""), |v| (v, "ː"));
                out += v;
                out.push('\u{303}');
                out += length;
                // The moon and dot is followed by a light n: "chaand".
                if u.moon && following.is_some() && length.is_empty() {
                    out.push('n');
                }
            }
        }
        out += u.after;
    }
    out + &open.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hindi_words() {
        for (word, spoken) in [
            ("नमस्ते", "nəmˈʌsteː"),
            ("भारत", "bʰˈaːɾət"),
            ("लड़की", "lˈʌr.ki"),
            ("समझ", "sˈʌməɟʰ"),
            ("कमला", "kˈʌmlaː"),
            ("किताब", "kɪtˈaːb"),
            ("धर्म", "dʰˈʌrm"),
            ("मित्र", "mˈɪtɾə"),
            ("ज्ञान", "ɡjˈaːn"),
            ("हिंदी", "hˈi\u{303}di"),
            ("चाँद", "cˈa\u{303}nd"),
            ("परीक्षा", "pəɾˈiːkʃaː"),
            ("गंगा", "ɡˈʌŋɡaː"),
            ("हैं", "hɛ\u{303}"),
            ("पहला", "pˈʌhəlaː"),
            ("राजनीति", "ɾaːɟnˈiːtɪ"),
        ] {
            assert_eq!(hindi(word), spoken, "{word}");
        }
    }

    #[test]
    fn numbers_in_words() {
        let e = |n| count(n, Tongue::English);
        assert_eq!(
            e(1_234_567),
            "one million two hundred thirty four thousand five hundred sixty seven"
        );
        assert_eq!(e(100), "one hundred");
        assert_eq!(year(2026), "twenty twenty six");
        assert_eq!(year(2005), "two thousand five");
        assert_eq!(year(1905), "nineteen oh five");
        assert_eq!(ordinal(&e(21)), "twenty first");
        assert_eq!(ordinal(&e(30)), " thirtieth");
        assert_eq!(HINDI.split_whitespace().count(), 100);
        assert_eq!(count(125_000, Tongue::Hindi), "एक लाख पच्चीस हज़ार");
    }

    #[test]
    fn text_is_cut_into_tokens() {
        use Token::*;
        assert_eq!(
            tokens("It’s 1,000.5, ok।"),
            [
                Word("It’s"),
                Space,
                Number("1,000.5"),
                Sign(','),
                Space,
                Word("ok"),
                Sign('.')
            ]
        );
        assert_eq!(tokens("भारत 5"), [Hindi("भारत"), Space, Number("5")]);
    }

    #[test]
    fn unknown_words_can_be_spoken() {
        assert_eq!(guess("langrad"), "lˈæŋɹæd");
        assert_eq!(guess("bake"), "bˈAk");
        for w in ["", "x", "zzz", "çà", "qwrtp"] {
            guess(w);
        }
    }
}

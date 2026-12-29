//! The text of simple PDF files, page by page. It reads text only: no
//! scripts, no pictures, nothing from outside. Everything is limited, so a
//! small file cannot fill the memory. What cannot be read is reported.

use anyhow::{Context, Result, bail, ensure};
use flate2::read::ZlibDecoder;
use serde::Serialize;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    io::Read,
    rc::Rc,
};

const LARGEST: usize = 20_000_000;
/// All unpacked streams together, and one of them
const MOST_UNPACKED: usize = 100_000_000;
const LARGEST_STREAM: usize = 30_000_000;
/// Bytes looked at, however often the file refers to them
const MOST_WORK: usize = 400_000_000;
const MOST_VALUES: usize = 3_000_000;
const MOST_PAGES: usize = 2_000;
const MOST_TEXT: usize = 20_000_000;
const DEEPEST: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    /// From 1
    pub number: usize,
    /// Columns of a table are separated by two spaces or more.
    pub text: String,
    /// What is wrong with this page, if anything
    pub note: Option<String>,
}

type Dict = HashMap<String, Value>;

#[derive(Debug, Clone)]
enum Value {
    Null,
    Number(f64),
    Text(Vec<u8>),
    Name(String),
    List(Vec<Value>),
    Dict(Dict),
    Ref(u32),
    /// An operator or another bare word
    Word(Vec<u8>),
}

impl Value {
    fn number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }
    fn name(&self) -> Option<&str> {
        match self {
            Self::Name(n) => Some(n),
            _ => None,
        }
    }
}

/// What may still be spent on one file
struct Budget {
    unpacked: Cell<usize>,
    work: Cell<usize>,
    values: Cell<usize>,
}

impl Budget {
    fn spend(what: &Cell<usize>, n: usize) -> Result<()> {
        let left = what.get().checked_sub(n).context(
            "this PDF unpacks to far more than its size, or is too complicated. It was not read",
        )?;
        what.set(left);
        Ok(())
    }
}

fn space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn sign(b: u8) -> bool {
    b"()<>[]{}/%".contains(&b)
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    budget: &'a Budget,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.data.get(self.at).copied()
    }

    fn skip(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'%' {
                while self.peek().is_some_and(|b| b != b'\n' && b != b'\r') {
                    self.at += 1;
                }
            } else if space(b) {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> &[u8] {
        let start = self.at;
        while self.peek().is_some_and(|b| !space(b) && !sign(b)) {
            self.at += 1;
        }
        &self.data[start..self.at]
    }

    /// The next value, or None at the end
    fn next(&mut self, depth: usize) -> Result<Option<Value>> {
        let start = self.at;
        let v = self.value(depth);
        // Lists count their own values again; that is harmless.
        Budget::spend(&self.budget.work, self.at - start)?;
        Budget::spend(&self.budget.values, 1)?;
        v
    }

    fn value(&mut self, depth: usize) -> Result<Option<Value>> {
        ensure!(
            depth < DEEPEST,
            "this PDF is nested too deeply. It was not read"
        );
        self.skip();
        let Some(b) = self.peek() else {
            return Ok(None);
        };
        Ok(Some(match b {
            b'/' => {
                self.at += 1;
                let raw = self.word().to_vec();
                let mut name = Vec::new();
                let mut i = 0;
                while i < raw.len() {
                    let code = raw
                        .get(i + 1..i + 3)
                        .filter(|_| raw[i] == b'#')
                        .and_then(|h| std::str::from_utf8(h).ok())
                        .and_then(|h| u8::from_str_radix(h, 16).ok());
                    name.push(code.unwrap_or(raw[i]));
                    i += if code.is_some() { 3 } else { 1 };
                }
                Value::Name(String::from_utf8_lossy(&name).into_owned())
            }
            b'(' => Value::Text(self.text()),
            b'<' if self.data.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                let mut d = Dict::new();
                loop {
                    self.skip();
                    if self.data[self.at..].starts_with(b">>") {
                        self.at += 2;
                        break;
                    }
                    match self.next(depth + 1)? {
                        Some(Value::Name(k)) => {
                            self.skip();
                            if self.data[self.at..].starts_with(b">>") {
                                continue;
                            }
                            let Some(v) = self.next(depth + 1)? else {
                                break;
                            };
                            d.insert(k, v);
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
                Value::Dict(d)
            }
            b'<' => {
                self.at += 1;
                let mut digits = Vec::new();
                while let Some(b) = self.peek() {
                    self.at += 1;
                    if b == b'>' {
                        break;
                    }
                    digits.extend((b as char).to_digit(16).map(|d| d as u8));
                }
                if digits.len() % 2 == 1 {
                    digits.push(0);
                }
                Value::Text(digits.chunks(2).map(|c| c[0] * 16 + c[1]).collect())
            }
            b'[' => {
                self.at += 1;
                let mut list = Vec::new();
                loop {
                    self.skip();
                    if self.peek() == Some(b']') {
                        self.at += 1;
                        break;
                    }
                    let Some(v) = self.next(depth + 1)? else {
                        break;
                    };
                    list.push(v);
                }
                Value::List(list)
            }
            b if sign(b) => {
                self.at += 1;
                Value::Null
            }
            _ => {
                let word = self.word().to_vec();
                let number = std::str::from_utf8(&word)
                    .ok()
                    .filter(|_| b"+-.0123456789".contains(&word[0]))
                    .and_then(|w| w.parse::<f64>().ok())
                    .filter(|n| n.is_finite());
                match number {
                    Some(n) => self.reference(n).unwrap_or(Value::Number(n)),
                    None if word == b"null" => Value::Null,
                    None => Value::Word(word),
                }
            }
        }))
    }

    /// `12 0 R`, when `12` was just read
    fn reference(&mut self, n: f64) -> Option<Value> {
        if n < 0.0 || n.fract() != 0.0 || n > 1e9 {
            return None;
        }
        let rest = &self.data[self.at..self.data.len().min(self.at + 12)];
        let mut words = rest.split(|b| space(*b)).filter(|w| !w.is_empty());
        let (generation, r) = (words.next()?, words.next()?);
        let end = r.len() == 1 || r.get(1).is_some_and(|b| sign(*b));
        if !generation.iter().all(u8::is_ascii_digit) || r[0] != b'R' || !end {
            return None;
        }
        self.at += rest.iter().position(|b| *b == b'R')? + 1;
        Some(Value::Ref(n as u32))
    }

    fn text(&mut self) -> Vec<u8> {
        self.at += 1;
        let (mut out, mut open) = (Vec::new(), 1);
        while let Some(b) = self.peek() {
            self.at += 1;
            match b {
                b'(' => open += 1,
                b')' => {
                    open -= 1;
                    if open == 0 {
                        break;
                    }
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.at += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' | b'f' => {}
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut n = u32::from(e - b'0');
                            for _ in 0..2 {
                                if let Some(d @ b'0'..=b'7') = self.peek() {
                                    n = n * 8 + u32::from(d - b'0');
                                    self.at += 1;
                                }
                            }
                            out.push(n as u8);
                        }
                        e => out.push(e),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(b);
        }
        out
    }
}

struct Object {
    value: Value,
    /// Where its stream is in the file
    stream: Option<(usize, usize)>,
}

struct Pdf<'a> {
    data: &'a [u8],
    budget: &'a Budget,
    objects: HashMap<u32, Object>,
    root: Option<Value>,
}

fn search(data: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    let rest = data.get(from..)?;
    rest.windows(what.len())
        .position(|w| w == what)
        .map(|i| i + from)
}

/// The number in `12 0 ` right before `end`
fn object_number(data: &[u8], end: usize) -> Option<u32> {
    let before = &data[end.saturating_sub(24)..end];
    let mut words = before.rsplit(|b| space(*b)).filter(|w| !w.is_empty());
    let generation = words.next()?;
    let number = words.next()?;
    let digits = number.iter().rev().take_while(|b| b.is_ascii_digit());
    let number = &number[number.len() - digits.count()..];
    if !generation.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(number).ok()?.parse().ok()
}

impl<'a> Pdf<'a> {
    fn open(data: &'a [u8], budget: &'a Budget) -> Result<Self> {
        let mut pdf = Self {
            data,
            budget,
            objects: HashMap::new(),
            root: None,
        };
        // The table of contents of a PDF is often wrong, so all objects are
        // looked up in the order of the file. Later ones replace earlier ones.
        let mut at = 0;
        while at < data.len() {
            let rest = &data[at..];
            if rest.starts_with(b"trailer") {
                let mut r = pdf.reader(data, at + 7);
                let v = r.next(0)?;
                at = r.at.max(at + 7);
                if let Some(Value::Dict(d)) = v {
                    pdf.trailer(&d)?;
                }
            } else if rest.starts_with(b"obj")
                && let Some(number) = object_number(data, at)
            {
                at = pdf.object(number, at + 3)?;
            } else {
                at += 1;
            }
        }
        Ok(pdf)
    }

    fn reader<'b>(&self, data: &'b [u8], at: usize) -> Reader<'b>
    where
        'a: 'b,
    {
        Reader {
            data,
            at,
            budget: self.budget,
        }
    }

    fn trailer(&mut self, d: &Dict) -> Result<()> {
        ensure!(
            !d.contains_key("Encrypt"),
            "this PDF is protected. Save a copy without protection first"
        );
        if let Some(r) = d.get("Root") {
            self.root = Some(r.clone());
        }
        Ok(())
    }

    /// Read the object that starts at `at`, and return where it ends
    fn object(&mut self, number: u32, at: usize) -> Result<usize> {
        let data = self.data;
        let mut r = self.reader(data, at);
        let Some(value) = r.next(0)? else {
            return Ok(data.len());
        };
        r.skip();
        let mut end = r.at.max(at);
        let mut stream = None;
        if data[end..].starts_with(b"stream")
            && let Value::Dict(d) = &value
        {
            let mut start = end + 6;
            if data[start..].starts_with(b"\r\n") {
                start += 2;
            } else if data[start..].starts_with(b"\n") {
                start += 1;
            }
            let told = d.get("Length").and_then(Value::number);
            let told = told
                .map(|n| start.saturating_add(n.max(0.0) as usize))
                .filter(|e| {
                    data.get(*e..(*e + 12).min(data.len()))
                        .is_some_and(|t| search(t, 0, b"end").is_some())
                });
            let stop = told
                .or_else(|| search(data, start, b"endstream"))
                .unwrap_or(data.len());
            stream = Some((start, stop));
            end = stop;
            match d.get("Type").and_then(Value::name) {
                Some("XRef") => self.trailer(d)?,
                Some("ObjStm") => {
                    let d = d.clone();
                    self.packed(&d, (start, stop))?;
                }
                _ => {}
            }
        }
        self.objects.insert(number, Object { value, stream });
        Ok(end)
    }

    /// Objects inside a compressed stream
    fn packed(&mut self, d: &Dict, stream: (usize, usize)) -> Result<()> {
        let Ok((data, _)) = self.unpack(d, stream) else {
            return Ok(());
        };
        let whole = |k: &str| d.get(k).and_then(Value::number).unwrap_or(0.0).max(0.0) as usize;
        let (count, first) = (whole("N"), whole("First"));
        let mut places = Vec::new();
        let mut head = self.reader(&data, 0);
        while places.len() < count {
            let (Some(Value::Number(n)), Some(Value::Number(o))) = (head.next(0)?, head.next(0)?)
            else {
                break;
            };
            places.push((n.max(0.0) as u32, o.max(0.0) as usize));
        }
        for (n, offset) in places {
            let Some(at) = first.checked_add(offset).filter(|a| *a < data.len()) else {
                continue;
            };
            if let Some(value) = self.reader(&data, at).next(0)? {
                let object = Object {
                    value,
                    stream: None,
                };
                self.objects.insert(n, object);
            }
        }
        Ok(())
    }

    fn get<'b>(&'b self, mut v: &'b Value) -> &'b Value {
        for _ in 0..10 {
            let Value::Ref(n) = v else { return v };
            match self.objects.get(n) {
                Some(o) => v = &o.value,
                None => return &Value::Null,
            }
        }
        &Value::Null
    }

    fn dict<'b>(&'b self, v: Option<&'b Value>) -> Option<&'b Dict> {
        match self.get(v?) {
            Value::Dict(d) => Some(d),
            _ => None,
        }
    }

    fn list<'b>(&'b self, v: Option<&'b Value>) -> &'b [Value] {
        match v.map(|v| self.get(v)) {
            Some(Value::List(l)) => l,
            _ => &[],
        }
    }

    /// The bytes of a stream, and whether it is damaged
    fn unpack(&self, d: &Dict, (start, end): (usize, usize)) -> Result<(Vec<u8>, bool)> {
        let raw = &self.data[start.min(end)..end];
        let filter = d.get("Filter").map(|f| self.get(f));
        let filters: Vec<&str> = match filter {
            None | Some(Value::Null) => vec![],
            Some(Value::Name(n)) => vec![n],
            Some(Value::List(l)) => l.iter().filter_map(|f| self.get(f).name()).collect(),
            _ => vec!["?"],
        };
        let parameters = match d.get("DecodeParms").map(|p| self.get(p)) {
            Some(Value::List(l)) => self.dict(l.first()),
            Some(Value::Dict(d)) => Some(d),
            _ => None,
        };
        let predictor = parameters
            .and_then(|p| p.get("Predictor"))
            .and_then(|p| self.get(p).number());
        match filters[..] {
            [] => {
                Budget::spend(&self.budget.unpacked, raw.len())?;
                Ok((raw.to_vec(), false))
            }
            ["FlateDecode" | "Fl"] if predictor.is_none_or(|p| p <= 1.0) => {
                let most = LARGEST_STREAM.min(self.budget.unpacked.get());
                let mut out = Vec::new();
                let result = ZlibDecoder::new(raw)
                    .take(most as u64 + 1)
                    .read_to_end(&mut out);
                ensure!(
                    out.len() <= most,
                    "this PDF unpacks to far more than its size, or is too complicated. It was not read"
                );
                Budget::spend(&self.budget.unpacked, out.len())?;
                Ok((out, result.is_err()))
            }
            _ => bail!("its text is packed in a way that is not supported yet"),
        }
    }

    fn stream(&self, v: &Value) -> Result<(Vec<u8>, bool)> {
        let Value::Ref(n) = v else {
            bail!("a part of it is missing");
        };
        match self.objects.get(n) {
            Some(Object {
                value: Value::Dict(d),
                stream: Some(s),
            }) => self.unpack(d, *s),
            _ => bail!("a part of it is missing"),
        }
    }

    /// The pages in order, each with the resources it uses
    fn pages(&self) -> Result<Vec<(&Dict, Option<&Dict>)>> {
        let catalog = self
            .dict(self.root.as_ref())
            .filter(|d| d.contains_key("Pages"))
            .or_else(|| {
                self.objects.values().find_map(|o| match &o.value {
                    Value::Dict(d) if d.get("Type")?.name()? == "Catalog" => Some(d),
                    _ => None,
                })
            })
            .context("this is not a complete PDF file")?;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut open = vec![(catalog.get("Pages"), None)];
        while let Some((node, from_above)) = open.pop() {
            if let Some(Value::Ref(n)) = node
                && !seen.insert(*n)
            {
                continue;
            }
            let Some(d) = self.dict(node) else { continue };
            let resources = self.dict(d.get("Resources")).or(from_above);
            if d.contains_key("Kids") {
                let kids = self.list(d.get("Kids"));
                open.extend(kids.iter().rev().map(|k| (Some(k), resources)));
            } else {
                out.push((d, resources));
            }
            ensure!(
                out.len() <= MOST_PAGES && open.len() <= 1_000_000,
                "this PDF has too many pages, at most {MOST_PAGES} are read"
            );
        }
        Ok(out)
    }
}

struct Font {
    /// Codes have two bytes.
    wide: bool,
    letters: HashMap<u32, String>,
    widths: HashMap<u32, f64>,
    usual: f64,
}

/// Widths of the letters from space to ~ in Helvetica, for files that leave
/// them out because every reader knows them
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// 0x80 to 0x9f in the Windows encoding
const WINDOWS: &str = "€\u{fffd}‚ƒ„…†‡ˆ‰Š‹Œ\u{fffd}Ž\u{fffd}\u{fffd}‘’“”•–—˜™š›œ\u{fffd}žŸ";
/// 0x80 to 0xff in the old Mac encoding
const MAC: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{a0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{fffd}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

fn glyph(name: &str) -> Option<char> {
    const NAMES: [(&str, char); 66] = [
        ("space", ' '),
        ("exclam", '!'),
        ("quotedbl", '"'),
        ("numbersign", '#'),
        ("dollar", '$'),
        ("percent", '%'),
        ("ampersand", '&'),
        ("quotesingle", '\''),
        ("quoteright", '’'),
        ("quoteleft", '‘'),
        ("parenleft", '('),
        ("parenright", ')'),
        ("asterisk", '*'),
        ("plus", '+'),
        ("comma", ','),
        ("hyphen", '-'),
        ("minus", '-'),
        ("period", '.'),
        ("slash", '/'),
        ("zero", '0'),
        ("one", '1'),
        ("two", '2'),
        ("three", '3'),
        ("four", '4'),
        ("five", '5'),
        ("six", '6'),
        ("seven", '7'),
        ("eight", '8'),
        ("nine", '9'),
        ("colon", ':'),
        ("semicolon", ';'),
        ("less", '<'),
        ("equal", '='),
        ("greater", '>'),
        ("question", '?'),
        ("at", '@'),
        ("bracketleft", '['),
        ("backslash", '\\'),
        ("bracketright", ']'),
        ("underscore", '_'),
        ("braceleft", '{'),
        ("bar", '|'),
        ("braceright", '}'),
        ("asciitilde", '~'),
        ("quotedblleft", '“'),
        ("quotedblright", '”'),
        ("endash", '–'),
        ("emdash", '—'),
        ("bullet", '•'),
        ("ellipsis", '…'),
        ("fi", 'ﬁ'),
        ("fl", 'ﬂ'),
        ("ff", 'ﬀ'),
        ("ffi", 'ﬃ'),
        ("ffl", 'ﬄ'),
        ("Euro", '€'),
        ("sterling", '£'),
        ("yen", '¥'),
        ("copyright", '©'),
        ("eacute", 'é'),
        ("egrave", 'è'),
        ("aacute", 'á'),
        ("adieresis", 'ä'),
        ("odieresis", 'ö'),
        ("udieresis", 'ü'),
        ("germandbls", 'ß'),
    ];
    let mut letters = name.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        return Some(c);
    }
    if let Some(n) = NAMES.iter().find(|n| n.0 == name) {
        return Some(n.1);
    }
    let hex = name.strip_prefix("uni").or(name.strip_prefix('u'))?;
    (4..=6)
        .contains(&hex.len())
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
        .and_then(char::from_u32)
}

fn code(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |n, b| n << 8 | u32::from(*b))
}

fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks(2)
        .map(|c| u16::from(c[0]) << 8 | u16::from(*c.get(1).unwrap_or(&0)))
        .collect();
    String::from_utf16_lossy(&units)
}

impl Pdf<'_> {
    /// The table that says which letters the codes of a font mean
    fn letters(&self, v: &Value) -> Result<HashMap<u32, String>> {
        const MOST: usize = 200_000;
        let (data, _) = self.stream(v)?;
        let mut r = self.reader(&data, 0);
        let mut out = HashMap::new();
        let mut kept: Vec<Value> = Vec::new();
        while let Some(v) = r.next(0)? {
            let Value::Word(w) = &v else {
                kept.push(v);
                continue;
            };
            match w.as_slice() {
                b"endbfchar" => {
                    for p in kept.chunks(2) {
                        if let [Value::Text(a), Value::Text(b)] = p {
                            out.insert(code(a), utf16(b));
                        }
                    }
                }
                b"endbfrange" => {
                    for p in kept.chunks(3) {
                        let [Value::Text(a), Value::Text(b), to] = p else {
                            continue;
                        };
                        let (a, b) = (code(a), code(b).min(code(a).saturating_add(65_535)));
                        for (i, c) in (a..=b).enumerate().take(MOST.saturating_sub(out.len())) {
                            let s = match to {
                                Value::List(l) => match l.get(i) {
                                    Some(Value::Text(t)) => utf16(t),
                                    _ => break,
                                },
                                Value::Text(t) if !t.is_empty() => {
                                    // Only the last unit counts up.
                                    let mut t = t.clone();
                                    let n = t.len();
                                    let low = code(&t[n.saturating_sub(2)..]) + i as u32;
                                    if n >= 2 {
                                        t[n - 2] = (low >> 8) as u8;
                                    }
                                    t[n - 1] = low as u8;
                                    utf16(&t)
                                }
                                _ => break,
                            };
                            out.insert(c, s);
                        }
                    }
                }
                _ => {}
            }
            kept.clear();
        }
        Ok(out)
    }

    fn font(&self, d: &Dict) -> Result<Font> {
        let name = |d: &Dict, k: &str| {
            d.get(k)
                .and_then(|v| self.get(v).name())
                .map(str::to_string)
        };
        let number = |d: &Dict, k: &str| d.get(k).and_then(|v| self.get(v).number());
        let known = match d.get("ToUnicode") {
            Some(v @ Value::Ref(_)) => self.letters(v)?,
            _ => HashMap::new(),
        };
        let mut widths = HashMap::new();
        if name(d, "Subtype").as_deref() == Some("Type0") {
            let below = self.dict(self.list(d.get("DescendantFonts")).first());
            let mut usual = 1000.0;
            if let Some(b) = below {
                usual = number(b, "DW").unwrap_or(usual);
                let w = self.list(b.get("W"));
                let mut i = 0;
                while let Some(from) = w.get(i).and_then(|v| self.get(v).number()) {
                    let from = from.max(0.0) as u32;
                    match w.get(i + 1).map(|v| self.get(v)) {
                        Some(Value::List(l)) => {
                            for (c, x) in (from..).zip(l) {
                                widths.insert(c, x.number().unwrap_or(usual));
                            }
                            i += 2;
                        }
                        Some(Value::Number(to)) => {
                            let x = w.get(i + 2).and_then(|v| self.get(v).number());
                            let to = (to.max(0.0) as u32).min(from.saturating_add(65_535));
                            if widths.len() < 200_000 {
                                widths.extend((from..=to).map(|c| (c, x.unwrap_or(usual))));
                            }
                            i += 3;
                        }
                        _ => break,
                    }
                }
            }
            return Ok(Font {
                wide: true,
                letters: known,
                widths,
                usual,
            });
        }

        let about = self.dict(d.get("FontDescriptor"));
        let embedded = about.is_some_and(|a| {
            ["FontFile", "FontFile2", "FontFile3"]
                .iter()
                .any(|k| a.contains_key(*k))
        });
        let symbols = about.and_then(|a| number(a, "Flags")).unwrap_or(0.0) as u32 & 4 != 0;
        let encoding = d.get("Encoding").map(|e| self.get(e));
        let (base, differences) = match encoding {
            Some(Value::Name(n)) => (Some(n.clone()), None),
            Some(Value::Dict(e)) => (name(e, "BaseEncoding"), e.get("Differences")),
            _ => (None, None),
        };
        // Without any table, the codes of an embedded symbol font can mean
        // anything.
        let ascii = base.is_some() || !(embedded && symbols);
        let mut letters: HashMap<u32, String> = HashMap::new();
        let special = |c: char| (c != '\u{fffd}').then(|| c.to_string());
        for c in 32u8..=255 {
            let s = match (base.as_deref(), c) {
                (_, 32..=126) if ascii => special(c as char),
                (Some("WinAnsiEncoding"), 128..=159) => {
                    WINDOWS.chars().nth(usize::from(c) - 128).and_then(special)
                }
                (Some("WinAnsiEncoding"), 160..) => special(c as char),
                (Some("MacRomanEncoding"), 128..) => {
                    MAC.chars().nth(usize::from(c) - 128).and_then(special)
                }
                _ => None,
            };
            letters.extend(s.map(|s| (u32::from(c), s)));
        }
        let mut c = 0;
        for v in self.list(differences) {
            match self.get(v) {
                Value::Number(n) => c = n.max(0.0) as u32,
                Value::Name(n) => {
                    match glyph(n) {
                        Some(g) => letters.insert(c, g.to_string()),
                        None => letters.remove(&c),
                    };
                    c = c.saturating_add(1);
                }
                _ => {}
            }
        }
        letters.extend(known);
        let first = number(d, "FirstChar").unwrap_or(0.0).max(0.0) as u32;
        for (c, w) in (first..).zip(self.list(d.get("Widths"))) {
            widths.extend(self.get(w).number().map(|w| (c, w)));
        }
        let fixed = name(d, "BaseFont").is_some_and(|n| n.contains("Courier"));
        if widths.is_empty() && !fixed {
            widths.extend((32..).zip(HELVETICA.map(f64::from)));
        }
        let usual = about.and_then(|a| number(a, "MissingWidth"));
        Ok(Font {
            wide: false,
            letters,
            widths,
            usual: usual.unwrap_or(if fixed { 600.0 } else { 556.0 }),
        })
    }
}

type Matrix = [f64; 6];
const ONE: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// First `a`, then `b`
fn both(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

#[derive(Clone)]
struct State {
    place: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    leading: f64,
    letter: f64,
    word: f64,
    stretch: f64,
}

struct Painter<'a> {
    pdf: &'a Pdf<'a>,
    fonts: HashMap<u32, Rc<Font>>,
    out: String,
    /// Where the last letter ended, and which way the line runs
    last: Option<([f64; 2], [f64; 2])>,
    unread: usize,
    damaged: bool,
    pictures: bool,
}

impl Painter<'_> {
    fn show(&mut self, s: &State, text: &mut Matrix, bytes: &[u8]) {
        let Some(font) = &s.font else {
            self.unread += bytes.len();
            return;
        };
        let now = both(text, &s.place);
        let start = [now[4], now[5]];
        let run = now[0].hypot(now[1]);
        let height = s.size.abs() * now[2].hypot(now[3]);
        let way = if run > 0.0 {
            [now[0] / run, now[1] / run]
        } else {
            [1.0, 0.0]
        };
        let mut shown = String::new();
        let mut far = 0.0;
        for c in bytes.chunks(if font.wide { 2 } else { 1 }) {
            let n = code(c);
            match font.letters.get(&n) {
                Some(l) => shown.push_str(l),
                None => {
                    shown.push('\u{fffd}');
                    self.unread += 1;
                }
            }
            let w = font.widths.get(&n).copied().unwrap_or(font.usual);
            far += w / 1000.0 * s.size + s.letter;
            if n == 32 && !font.wide {
                far += s.word;
            }
        }
        far *= s.stretch;
        *text = both(&[1.0, 0.0, 0.0, 1.0, far, 0.0], text);
        if shown.is_empty() {
            return;
        }
        if let Some((end, line)) = self.last {
            let step = [start[0] - end[0], start[1] - end[1]];
            let along = step[0] * line[0] + step[1] * line[1];
            let across = (step[0] * line[1] - step[1] * line[0]).abs();
            let turned = way[0] * line[0] + way[1] * line[1] < 0.9;
            if across > 2.2 * height || turned {
                self.out.push_str("\n\n");
            } else if across > 0.5 * height {
                self.out.push('\n');
            } else if along > 1.5 * height || along < -height {
                self.out.push_str("  ");
            } else if along > 0.15 * height && !self.out.ends_with(' ') && !shown.starts_with(' ') {
                self.out.push(' ');
            }
        }
        self.out.push_str(&shown);
        let after = both(text, &s.place);
        self.last = Some(([after[4], after[5]], way));
    }

    fn font(&mut self, resources: Option<&Dict>, name: &str) -> Result<Option<Rc<Font>>> {
        let fonts = self.pdf.dict(resources.and_then(|r| r.get("Font")));
        let Some(v) = fonts.and_then(|f| f.get(name)) else {
            return Ok(None);
        };
        if let Value::Ref(n) = v
            && let Some(f) = self.fonts.get(n)
        {
            return Ok(Some(f.clone()));
        }
        let Some(d) = self.pdf.dict(Some(v)) else {
            return Ok(None);
        };
        let font = Rc::new(self.pdf.font(d)?);
        if let Value::Ref(n) = v {
            self.fonts.insert(*n, font.clone());
        }
        Ok(Some(font))
    }

    fn run(
        &mut self,
        data: &[u8],
        resources: Option<&Dict>,
        place: Matrix,
        depth: usize,
    ) -> Result<()> {
        let mut s = State {
            place,
            font: None,
            size: 1.0,
            leading: 0.0,
            letter: 0.0,
            word: 0.0,
            stretch: 1.0,
        };
        let mut saved: Vec<State> = Vec::new();
        let (mut text, mut line) = (ONE, ONE);
        let mut kept: Vec<Value> = Vec::new();
        let mut r = self.pdf.reader(data, 0);
        while let Some(v) = r.next(0)? {
            let Value::Word(op) = v else {
                if kept.len() < 64 {
                    kept.push(v);
                }
                continue;
            };
            let n = |i: usize| kept.get(i).and_then(Value::number).unwrap_or(0.0);
            let six = || [n(0), n(1), n(2), n(3), n(4), n(5)];
            let mut next_line = |x: f64, y: f64, text: &mut Matrix| {
                line = both(&[1.0, 0.0, 0.0, 1.0, x, y], &line);
                *text = line;
            };
            match op.as_slice() {
                b"q" => {
                    ensure!(
                        saved.len() < 1_000,
                        "this PDF is nested too deeply. It was not read"
                    );
                    saved.push(s.clone());
                }
                b"Q" => {
                    if let Some(old) = saved.pop() {
                        s = old;
                    }
                }
                b"cm" => s.place = both(&six(), &s.place),
                b"BT" => (text, line) = (ONE, ONE),
                b"Tf" => {
                    s.size = n(1);
                    s.font = match kept.first().and_then(Value::name) {
                        Some(name) => self.font(resources, name)?,
                        None => None,
                    };
                }
                b"Tc" => s.letter = n(0),
                b"Tw" => s.word = n(0),
                b"Tz" => s.stretch = n(0) / 100.0,
                b"TL" => s.leading = n(0),
                b"Tm" => (text, line) = (six(), six()),
                b"Td" => next_line(n(0), n(1), &mut text),
                b"TD" => {
                    s.leading = -n(1);
                    next_line(n(0), n(1), &mut text);
                }
                b"T*" => next_line(0.0, -s.leading, &mut text),
                b"Tj" | b"'" | b"\"" => {
                    if op != b"Tj" {
                        if op == b"\"" {
                            (s.word, s.letter) = (n(0), n(1));
                        }
                        next_line(0.0, -s.leading, &mut text);
                    }
                    if let Some(Value::Text(t)) = kept.last() {
                        self.show(&s, &mut text, t);
                    }
                }
                b"TJ" => {
                    if let Some(Value::List(l)) = kept.first() {
                        for v in l {
                            match v {
                                Value::Text(t) => self.show(&s, &mut text, t),
                                Value::Number(k) => {
                                    let x = -k / 1000.0 * s.size * s.stretch;
                                    text = both(&[1.0, 0.0, 0.0, 1.0, x, 0.0], &text);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                b"Do" => {
                    let all = self.pdf.dict(resources.and_then(|r| r.get("XObject")));
                    let name = kept.first().and_then(Value::name);
                    if let Some(v) = name.and_then(|n| all?.get(n))
                        && let Some(d) = self.pdf.dict(Some(v))
                    {
                        let kind = d.get("Subtype").and_then(|k| self.pdf.get(k).name());
                        if kind == Some("Image") {
                            self.pictures = true;
                        } else if kind == Some("Form") && depth < 6 {
                            let (inner, bad) = self.pdf.stream(v)?;
                            self.damaged |= bad;
                            let m: Vec<f64> = self
                                .pdf
                                .list(d.get("Matrix"))
                                .iter()
                                .filter_map(Value::number)
                                .collect();
                            let m: Matrix = m.try_into().unwrap_or(ONE);
                            let own = self.pdf.dict(d.get("Resources")).or(resources);
                            self.run(&inner, own, both(&m, &s.place), depth + 1)?;
                        }
                    }
                }
                b"ID" => {
                    // A small picture stands here as raw bytes, up to EI.
                    self.pictures = true;
                    let mut at = r.at;
                    loop {
                        let Some(e) = search(data, at, b"EI") else {
                            r.at = data.len();
                            break;
                        };
                        let free = |i: Option<&u8>| i.is_none_or(|b| space(*b));
                        if e > 0 && free(data.get(e - 1)) && free(data.get(e + 2)) {
                            r.at = e + 2;
                            break;
                        }
                        at = e + 1;
                    }
                }
                _ => {}
            }
            kept.clear();
            ensure!(
                self.out.len() <= MOST_TEXT,
                "this PDF has too much text. It was not read"
            );
        }
        Ok(())
    }
}

/// The text of every page. Pages keep their numbers, even without text.
pub fn read(data: &[u8]) -> Result<Vec<Page>> {
    ensure!(
        data.len() <= LARGEST,
        "this PDF is too large, at most 20 MB are read"
    );
    let head = &data[..data.len().min(1024)];
    ensure!(
        search(head, 0, b"%PDF-").is_some(),
        "this is not a PDF file"
    );
    let budget = Budget {
        unpacked: Cell::new(MOST_UNPACKED),
        work: Cell::new(MOST_WORK),
        values: Cell::new(MOST_VALUES),
    };
    let pdf = Pdf::open(data, &budget)?;
    // Lists of values are kept only while a page is read, so each page may
    // have as many again. The work is still counted for the whole file.
    let mut out = Vec::new();
    let mut size = 0;
    let mut painter = Painter {
        pdf: &pdf,
        fonts: HashMap::new(),
        out: String::new(),
        last: None,
        unread: 0,
        damaged: false,
        pictures: false,
    };
    for (i, (page, resources)) in pdf.pages()?.into_iter().enumerate() {
        budget.values.set(MOST_VALUES);
        (painter.out, painter.last) = (String::new(), None);
        (painter.unread, painter.damaged, painter.pictures) = (0, false, false);
        let mut fault = None;
        let mut content = Vec::new();
        let parts = match page.get("Contents") {
            None => vec![],
            Some(v) => match pdf.get(v) {
                Value::List(l) => l.iter().collect(),
                _ => vec![v],
            },
        };
        for p in parts {
            match pdf.stream(p) {
                Ok((data, bad)) => {
                    painter.damaged |= bad;
                    content.extend(data);
                    content.push(b'\n');
                }
                Err(e) => fault = Some(e.to_string()),
            }
        }
        if let Err(e) = painter.run(&content, resources, ONE, 0) {
            fault = Some(e.to_string());
        }
        ensure!(
            budget.work.get() > 0 && budget.unpacked.get() > 0,
            "this PDF unpacks to far more than its size, or is too complicated. It was not read"
        );
        let text = painter
            .out
            .replace('ﬀ', "ff")
            .replace('ﬁ', "fi")
            .replace('ﬂ', "fl")
            .replace('ﬃ', "ffi")
            .replace('ﬄ', "ffl");
        let text = crate::text::clean(&text).trim().to_string();
        size += text.len();
        ensure!(
            size <= MOST_TEXT,
            "this PDF has too much text. It was not read"
        );
        let note = if fault.is_some() {
            fault
        } else if painter.unread > 0 {
            Some(format!(
                "{} characters could not be read, their font does not say what they mean",
                painter.unread
            ))
        } else if painter.damaged {
            Some("a part of it is damaged, text may be missing".into())
        } else if text.is_empty() && painter.pictures {
            Some("it is a picture without text, and reading pictures is not set up".into())
        } else if text.is_empty() {
            Some("there is no text on it".into())
        } else {
            None
        };
        out.push(Page {
            number: i + 1,
            text,
            note,
        });
    }
    ensure!(!out.is_empty(), "this PDF has no pages");
    Ok(out)
}

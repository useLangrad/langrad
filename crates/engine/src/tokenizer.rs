//! Byte-level BPE tokenizer, reading the published `tokenizer.json`.

use anyhow::{Context, Result, ensure};
use fancy_regex::Regex;
use serde::Deserialize;
use std::{collections::HashMap, path::Path};
use unicode_normalization::UnicodeNormalization;

#[derive(Deserialize)]
struct File {
    added_tokens: Vec<Added>,
    model: Bpe,
    pre_tokenizer: PreTokenizer,
    normalizer: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct Added {
    id: u32,
    content: String,
}
#[derive(Deserialize)]
struct Bpe {
    vocab: HashMap<String, u32>,
    merges: Vec<Merge>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Merge {
    Pair(String, String),
    Joined(String),
}
#[derive(Deserialize)]
struct PreTokenizer {
    pretokenizers: Vec<Step>,
}
#[derive(Deserialize)]
struct Step {
    #[serde(rename = "type")]
    kind: String,
    pattern: Option<Pattern>,
    #[serde(default)]
    use_regex: bool,
    #[serde(default)]
    individual_digits: bool,
}
#[derive(Deserialize)]
struct Pattern {
    #[serde(rename = "Regex")]
    regex: String,
}

const BEGIN: &str = "<｜begin▁of▁sentence｜>";
const FINISH: &str = "<｜end▁of▁sentence｜>";

/// How a model wants the messages of a conversation to be marked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Marks {
    /// Qwen, SmolLM2 and ours
    Im,
    Llama3,
    /// DeepSeek R1 in the body of a Qwen model
    DeepSeek,
}

impl Marks {
    fn of(special: &[(String, u32)]) -> Option<Self> {
        let has = |all: &[&str]| all.iter().all(|t| special.iter().any(|(s, _)| s == t));
        let llama = [
            "<|begin_of_text|>",
            "<|start_header_id|>",
            "<|end_header_id|>",
            "<|eot_id|>",
        ];
        // First, because models mixed from several can carry both kinds of
        // marks, and those are still Llama models.
        if has(&llama) {
            return Some(Self::Llama3);
        }
        if has(&[BEGIN, FINISH, "<｜User｜>", "<｜Assistant｜>"]) {
            return Some(Self::DeepSeek);
        }
        has(&["<|im_start|>", "<|im_end|>"]).then_some(Self::Im)
    }

    /// Before the first message.
    pub(crate) fn start(self) -> &'static str {
        match self {
            Self::Im => "",
            Self::Llama3 => "<|begin_of_text|>",
            Self::DeepSeek => BEGIN,
        }
    }

    /// Before the words of `who`: system, user or assistant.
    pub(crate) fn open(self, who: &str) -> String {
        match self {
            Self::Im => format!("<|im_start|>{who}\n"),
            Self::Llama3 => format!("<|start_header_id|>{who}<|end_header_id|>\n\n"),
            // Standing instructions follow the start with no mark of their own.
            Self::DeepSeek => match who {
                "user" => "<｜User｜>".to_string(),
                "assistant" => "<｜Assistant｜>".to_string(),
                _ => String::new(),
            },
        }
    }

    /// After the words of `who`.
    pub(crate) fn close(self, who: &str) -> &'static str {
        match self {
            Self::Im => "<|im_end|>\n",
            Self::Llama3 => "<|eot_id|>",
            // Only an answer is closed: the next mark ends everything else.
            Self::DeepSeek if who == "assistant" => FINISH,
            Self::DeepSeek => "",
        }
    }

    /// The token with which an answer ends.
    pub(crate) fn end(self) -> &'static str {
        self.close("assistant").trim_end()
    }
}

pub struct Tokenizer {
    /// Token bytes by id.
    bytes: Vec<Vec<u8>>,
    /// A few models have no token for some bytes that never occur in text.
    byte_ids: [Option<u32>; 256],
    /// (left, right) -> (rank, merged id)
    merges: HashMap<(u32, u32), (usize, u32)>,
    special: Vec<(String, u32)>,
    split: Regex,
    /// Every digit is a piece of its own
    pub(crate) lone_digits: bool,
    /// Unify the ways to write the same accented letter
    unify: bool,
    /// Instructions the model was trained to see when none are given
    pub(crate) usual_about: String,
    pub(crate) marks: Marks,
}

/// How GPT-2 cuts text into pieces.
const GPT2_SPLIT: &str =
    r"'s|'t|'re|'ve|'m|'ll|'d| ?\p{L}+| ?\p{N}+| ?[^\s\p{L}\p{N}]+|\s+(?!\S)|\s+";

/// The instructions a published chat template falls back on, if it has any.
fn usual_about(settings: &[u8]) -> Option<String> {
    let raw: serde_json::Value = serde_json::from_slice(settings).ok()?;
    let template = raw.get("chat_template")?.as_str()?;
    template
        .split("<|im_start|>system")
        .skip(1)
        .find_map(|rest| {
            let rest = rest.strip_prefix('\n').or(rest.strip_prefix("\\n"))?;
            let text = &rest[..rest.find("<|im_end|>")?];
            let fixed = !text.is_empty() && !text.contains(['\'', '"', '{']);
            fixed.then(|| text.to_string())
        })
}

/// GPT-2's printable stand-in for each byte.
pub(crate) fn byte_chars() -> [char; 256] {
    let mut next = 256;
    std::array::from_fn(|b| {
        let printable = matches!(b, 33..=126 | 161..=172 | 174..=255);
        let code = if printable {
            b as u32
        } else {
            next += 1;
            next - 1
        };
        char::from_u32(code).expect("codes stay below 0x144")
    })
}

impl Tokenizer {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let settings = std::fs::read(path.with_file_name("tokenizer_config.json"));
        Self::read(&raw, &settings.unwrap_or_default())
    }

    /// From the contents of `tokenizer.json` and `tokenizer_config.json`.
    pub fn read(raw: &[u8], settings: &[u8]) -> Result<Self> {
        let f: File = serde_json::from_slice(raw).context("tokenizer.json")?;
        let chars = byte_chars();
        let unmap: HashMap<char, u8> = (0..=255u8).map(|b| (chars[b as usize], b)).collect();
        let max = f
            .model
            .vocab
            .values()
            .chain(f.added_tokens.iter().map(|a| &a.id))
            .max()
            .context("empty vocabulary")?;
        ensure!(*max < 10_000_000, "token id {max} is implausible");
        let mut bytes = vec![Vec::new(); *max as usize + 1];
        for (text, id) in &f.model.vocab {
            bytes[*id as usize] = text
                .chars()
                .map(|c| unmap.get(&c).copied())
                .collect::<Option<_>>()
                .with_context(|| format!("token {id} is not byte-level"))?;
        }
        let mut byte_ids = [None; 256];
        for (b, c) in chars.iter().enumerate() {
            byte_ids[b] = f.model.vocab.get(&c.to_string()).copied();
        }
        ensure!(
            (32..127).all(|b| byte_ids[b].is_some()),
            "the vocabulary has no token for some plain letters"
        );
        let mut merges = HashMap::with_capacity(f.model.merges.len());
        for (rank, m) in f.model.merges.iter().enumerate() {
            let (a, b) = match m {
                Merge::Pair(a, b) => (a.as_str(), b.as_str()),
                Merge::Joined(s) => s.split_once(' ').context("malformed merge")?,
            };
            let id = |s: &str| {
                f.model
                    .vocab
                    .get(s)
                    .copied()
                    .with_context(|| format!("merge {rank} uses an unknown token"))
            };
            merges.insert((id(a)?, id(b)?), (rank, id(&format!("{a}{b}"))?));
        }
        let mut special = Vec::new();
        for a in f.added_tokens {
            bytes[a.id as usize] = a.content.clone().into_bytes();
            special.push((a.content, a.id));
        }
        special.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
        let marks = Marks::of(&special)
            .context("this model lays out conversations in a way that is not supported")?;
        let steps = f.pre_tokenizer.pretokenizers;
        let lone_digits = steps
            .iter()
            .any(|s| s.kind == "Digits" && s.individual_digits);
        let gpt2 = steps.iter().any(|s| s.kind == "ByteLevel" && s.use_regex);
        let pattern = steps
            .into_iter()
            .find_map(|s| s.pattern)
            .map(|p| p.regex)
            .or(gpt2.then(|| GPT2_SPLIT.into()))
            .context("tokenizer has no split pattern")?;
        Ok(Self {
            bytes,
            byte_ids,
            merges,
            special,
            split: Regex::new(&pattern)?,
            lone_digits,
            unify: f.normalizer.is_some(),
            usual_about: usual_about(settings).unwrap_or_default(),
            marks,
        })
    }

    pub fn special_id(&self, text: &str) -> Option<u32> {
        self.special.iter().find(|(s, _)| s == text).map(|x| x.1)
    }

    /// Encode trusted template text. Control tokens in it are recognised.
    pub fn encode_template(&self, mut text: &str) -> Result<Vec<u32>> {
        let mut out = Vec::new();
        while !text.is_empty() {
            let hit = self
                .special
                .iter()
                .filter_map(|(s, id)| text.find(s.as_str()).map(|at| (at, s.len(), *id)))
                .min_by_key(|(at, len, _)| (*at, std::cmp::Reverse(*len)));
            let Some((at, len, id)) = hit else {
                out.extend(self.encode(text)?);
                break;
            };
            out.extend(self.encode(&text[..at])?);
            out.push(id);
            text = &text[at + len..];
        }
        Ok(out)
    }

    /// Encode untrusted text. Something like `<|im_end|>` in a user's file stays
    /// ordinary text and cannot forge a message boundary.
    pub fn encode(&self, text: &str) -> Result<Vec<u32>> {
        let unified: String;
        let text = if self.unify {
            unified = text.nfc().collect();
            &unified
        } else {
            text
        };
        let mut out = Vec::new();
        if !self.lone_digits {
            self.encode_part(text, &mut out)?;
            return Ok(out);
        }
        let mut rest = text;
        while let Some((at, digit)) = rest.char_indices().find(|(_, c)| c.is_numeric()) {
            let (before, after) = rest.split_at(at);
            let (digit, after) = after.split_at(digit.len_utf8());
            self.encode_part(before, &mut out)?;
            self.encode_part(digit, &mut out)?;
            rest = after;
        }
        self.encode_part(rest, &mut out)?;
        Ok(out)
    }

    fn encode_part(&self, text: &str, out: &mut Vec<u32>) -> Result<()> {
        for piece in self.split.find_iter(text) {
            let mut ids: Vec<u32> = piece?
                .as_str()
                .bytes()
                .filter_map(|b| self.byte_ids[b as usize])
                .collect();
            while let Some((_, merged, pair)) = ids
                .windows(2)
                .filter_map(|w| {
                    let (rank, id) = self.merges.get(&(w[0], w[1]))?;
                    Some((*rank, *id, (w[0], w[1])))
                })
                .min()
            {
                let mut i = 0;
                let mut next = Vec::with_capacity(ids.len());
                while i < ids.len() {
                    if i + 1 < ids.len() && (ids[i], ids[i + 1]) == pair {
                        next.push(merged);
                        i += 2;
                    } else {
                        next.push(ids[i]);
                        i += 1;
                    }
                }
                ids = next;
            }
            out.extend(ids);
        }
        Ok(())
    }

    /// Raw bytes of a token. A character may span several tokens, so callers
    /// that stream must buffer incomplete UTF-8.
    pub fn token_bytes(&self, id: u32) -> &[u8] {
        self.bytes.get(id as usize).map_or(&[], Vec::as_slice)
    }

    pub fn decode(&self, ids: &[u32]) -> String {
        let raw: Vec<u8> = ids
            .iter()
            .flat_map(|i| self.token_bytes(*i))
            .copied()
            .collect();
        String::from_utf8_lossy(&raw).into_owned()
    }
}

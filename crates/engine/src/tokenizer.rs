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
    pattern: Option<Pattern>,
}
#[derive(Deserialize)]
struct Pattern {
    #[serde(rename = "Regex")]
    regex: String,
}

pub struct Tokenizer {
    /// Token bytes by id.
    bytes: Vec<Vec<u8>>,
    byte_ids: [u32; 256],
    /// (left, right) -> (rank, merged id)
    merges: HashMap<(u32, u32), (usize, u32)>,
    special: Vec<(String, u32)>,
    split: Regex,
}

/// GPT-2's printable stand-in for each byte.
fn byte_chars() -> [char; 256] {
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
        let f: File = serde_json::from_slice(&raw).context("tokenizer.json")?;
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
        let mut byte_ids = [0; 256];
        for (b, c) in chars.iter().enumerate() {
            byte_ids[b] = *f
                .model
                .vocab
                .get(&c.to_string())
                .with_context(|| format!("no token for byte {b}"))?;
        }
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
        let pattern = f
            .pre_tokenizer
            .pretokenizers
            .into_iter()
            .find_map(|s| s.pattern)
            .context("tokenizer has no split pattern")?;
        Ok(Self {
            bytes,
            byte_ids,
            merges,
            special,
            split: Regex::new(&pattern.regex)?,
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
        let text: String = text.nfc().collect();
        let mut out = Vec::new();
        for piece in self.split.find_iter(&text) {
            let mut ids: Vec<u32> = piece?
                .as_str()
                .bytes()
                .map(|b| self.byte_ids[b as usize])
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
        Ok(out)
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

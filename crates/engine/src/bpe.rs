//! Makes a new byte-level BPE vocabulary from text, and writes it as the
//! `tokenizer.json` that this engine and other programs read.

use anyhow::{Result, ensure};
use fancy_regex::Regex;
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// How text is cut into pieces before merging, the same as Qwen2.
pub const SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";

/// Control tokens, after the ordinary ones.
pub const SPECIAL: [&str; 3] = ["<|endoftext|>", "<|im_start|>", "<|im_end|>"];

/// The layout of a conversation, in the template language of Hugging Face.
pub const CHAT_TEMPLATE: &str = "{% for m in messages %}{{ '<|im_start|>' + m['role'] + '\\n' + m['content'] + '<|im_end|>\\n' }}{% endfor %}{% if add_generation_prompt %}{{ '<|im_start|>assistant\\n' }}{% endif %}";

/// The token ids of the merges, in the order they were learned.
pub struct Learned {
    /// Bytes of every ordinary token; the first 256 are the single bytes.
    pub tokens: Vec<Vec<u8>>,
    pub merges: Vec<(u32, u32)>,
}

/// Learn merges until the vocabulary, control tokens included, has `size` entries.
pub fn learn(texts: &[&str], size: usize) -> Result<Learned> {
    ensure!(
        size > 256 + SPECIAL.len(),
        "a vocabulary needs more than 259 entries"
    );
    let split = Regex::new(SPLIT)?;
    let mut counts: HashMap<&str, u64> = HashMap::new();
    for text in texts {
        for piece in split.find_iter(text) {
            *counts.entry(piece?.as_str()).or_default() += 1;
        }
    }
    // Sorted, so that the result never depends on the order of a hash map.
    let mut words: Vec<(Vec<u32>, u64)> = counts
        .into_iter()
        .map(|(w, n)| (w.bytes().map(u32::from).collect(), n))
        .collect();
    words.sort();
    let mut pairs: HashMap<(u32, u32), i64> = HashMap::new();
    let mut seen_in: HashMap<(u32, u32), HashSet<usize>> = HashMap::new();
    for (i, (w, n)) in words.iter().enumerate() {
        for p in w.windows(2) {
            *pairs.entry((p[0], p[1])).or_default() += *n as i64;
            seen_in.entry((p[0], p[1])).or_default().insert(i);
        }
    }
    let mut tokens: Vec<Vec<u8>> = (0..=255u8).map(|b| vec![b]).collect();
    let mut merges = Vec::new();
    while tokens.len() + SPECIAL.len() < size {
        // The most frequent pair; with a tie, the one with the smaller ids.
        let Some((&best, &n)) = pairs
            .iter()
            .filter(|(_, n)| **n > 0)
            .max_by_key(|(p, n)| (**n, std::cmp::Reverse(**p)))
        else {
            break;
        };
        if n < 2 {
            break;
        }
        let new = tokens.len() as u32;
        tokens.push(
            [
                tokens[best.0 as usize].clone(),
                tokens[best.1 as usize].clone(),
            ]
            .concat(),
        );
        merges.push(best);
        let mut places: Vec<usize> = seen_in
            .remove(&best)
            .unwrap_or_default()
            .into_iter()
            .collect();
        places.sort();
        for i in places {
            let (w, count) = &mut words[i];
            let count = *count as i64;
            if !w.windows(2).any(|p| (p[0], p[1]) == best) {
                continue;
            }
            for p in w.windows(2) {
                *pairs.entry((p[0], p[1])).or_default() -= count;
            }
            let mut merged = Vec::with_capacity(w.len());
            let mut at = 0;
            while at < w.len() {
                if at + 1 < w.len() && (w[at], w[at + 1]) == best {
                    merged.push(new);
                    at += 2;
                } else {
                    merged.push(w[at]);
                    at += 1;
                }
            }
            *w = merged;
            for p in w.windows(2) {
                *pairs.entry((p[0], p[1])).or_default() += count;
                seen_in.entry((p[0], p[1])).or_default().insert(i);
            }
        }
        pairs.remove(&best);
    }
    Ok(Learned { tokens, merges })
}

impl Learned {
    /// Id of the first control token; the others follow it.
    pub fn first_special(&self) -> u32 {
        self.tokens.len() as u32
    }

    pub fn size(&self) -> usize {
        self.tokens.len() + SPECIAL.len()
    }

    /// The contents of `tokenizer.json`.
    pub fn tokenizer_json(&self) -> serde_json::Value {
        let chars = crate::tokenizer::byte_chars();
        let shown = |t: &[u8]| t.iter().map(|b| chars[*b as usize]).collect::<String>();
        let vocab: serde_json::Map<String, serde_json::Value> = self
            .tokens
            .iter()
            .enumerate()
            .map(|(id, t)| (shown(t), json!(id)))
            .collect();
        let merges: Vec<[String; 2]> = self
            .merges
            .iter()
            .map(|(a, b)| {
                [
                    shown(&self.tokens[*a as usize]),
                    shown(&self.tokens[*b as usize]),
                ]
            })
            .collect();
        let added: Vec<serde_json::Value> = SPECIAL
            .iter()
            .enumerate()
            .map(|(i, s)| {
                json!({"id": self.first_special() as usize + i, "content": s, "single_word": false,
                       "lstrip": false, "rstrip": false, "normalized": false, "special": true})
            })
            .collect();
        let byte_level = json!({"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false});
        json!({
            "version": "1.0", "truncation": null, "padding": null, "added_tokens": added,
            "normalizer": null,
            "pre_tokenizer": {"type": "Sequence", "pretokenizers": [
                {"type": "Split", "pattern": {"Regex": SPLIT}, "behavior": "Isolated", "invert": false},
                byte_level]},
            "post_processor": null, "decoder": byte_level,
            "model": {"type": "BPE", "dropout": null, "unk_token": null, "continuing_subword_prefix": null,
                      "end_of_word_suffix": null, "fuse_unk": false, "byte_fallback": false,
                      "ignore_merges": false, "vocab": vocab, "merges": merges}
        })
    }

    /// The contents of `tokenizer_config.json`.
    pub fn settings_json(context: usize) -> serde_json::Value {
        json!({"chat_template": CHAT_TEMPLATE, "eos_token": "<|im_end|>", "pad_token": "<|endoftext|>",
               "bos_token": null, "model_max_length": context, "clean_up_tokenization_spaces": false,
               "tokenizer_class": "PreTrainedTokenizerFast"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tokenizer;

    #[test]
    fn learned_vocabularies_encode_and_decode() {
        let text = "fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\nfn sub(a: i32, b: i32) -> i32 {\n    a - b\n}\n";
        let mut all: Vec<String> = (0..300)
            .map(|i| {
                format!(
                    "fn value_{i}(count: usize, name: &str) -> String {{ name.repeat(count) }}\n"
                )
            })
            .collect();
        all.push(text.repeat(20));
        let texts: Vec<&str> = all.iter().map(String::as_str).collect();
        let l = learn(&texts, 300).unwrap();
        assert_eq!(l.size(), 300);
        // Learning again gives the same vocabulary.
        assert_eq!(learn(&texts, 300).unwrap().merges, l.merges);
        let raw = serde_json::to_vec(&l.tokenizer_json()).unwrap();
        let settings = serde_json::to_vec(&Learned::settings_json(64)).unwrap();
        let t = Tokenizer::read(&raw, &settings).unwrap();
        let ids = t.encode(text).unwrap();
        assert!(ids.len() < text.len() * 9 / 10, "{} tokens", ids.len());
        assert_eq!(t.decode(&ids), text);
        let odd = "naïve 🚀 x7";
        assert_eq!(t.decode(&t.encode(odd).unwrap()), odd);
        assert_eq!(t.special_id("<|im_end|>"), Some(299));
    }
}

//! Reads a model from one GGUF file, as Ollama, llama.cpp and LM Studio keep
//! it, and writes the files this engine runs and trains. Its weights become 16
//! bit numbers again; what fewer bits lost does not come back.

use crate::{
    Config, Tokenizer, bpe,
    quant::{self, Format, from_half},
};
use anyhow::{Context, Result, bail, ensure};
use memmap2::Mmap;
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{BufWriter, Write},
    ops::Range,
    path::Path,
};

/// How Llama 3 cuts text into pieces
const LLAMA3_SPLIT: &str = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}{1,3}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+";
/// Weights that share their scales in the formats of llama.cpp with a K
const LARGE: usize = 256;
/// Rows turned into 16 bits at once
const AT_ONCE: usize = 1024;

/// A described value at the start of the file.
#[derive(Debug)]
enum Fact {
    Whole(i128),
    Float(f64),
    Text(String),
    Texts(Vec<String>),
    Wholes(Vec<i64>),
    Other,
}

struct Reader<'a> {
    raw: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.raw.len());
        let end = end.context("this GGUF file ends too early")?;
        let part = &self.raw[self.at..end];
        self.at = end;
        Ok(part)
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into()?)
    }

    fn small(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }

    /// A length or a count
    fn size(&mut self) -> Result<usize> {
        Ok(usize::try_from(u64::from_le_bytes(self.bytes()?))?)
    }

    fn text(&mut self) -> Result<String> {
        let n = self.size()?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }

    fn fact(&mut self, kind: u32) -> Result<Fact> {
        Ok(match kind {
            0 | 7 => Fact::Whole(self.bytes::<1>()?[0].into()),
            1 => Fact::Whole(i8::from_le_bytes(self.bytes()?).into()),
            2 => Fact::Whole(u16::from_le_bytes(self.bytes()?).into()),
            3 => Fact::Whole(i16::from_le_bytes(self.bytes()?).into()),
            4 => Fact::Whole(self.small()?.into()),
            5 => Fact::Whole(i32::from_le_bytes(self.bytes()?).into()),
            6 => Fact::Float(f32::from_le_bytes(self.bytes()?).into()),
            8 => Fact::Text(self.text()?),
            9 => self.list()?,
            10 => Fact::Whole(u64::from_le_bytes(self.bytes()?).into()),
            11 => Fact::Whole(i64::from_le_bytes(self.bytes()?).into()),
            12 => Fact::Float(f64::from_le_bytes(self.bytes()?)),
            _ => bail!("this GGUF file holds a kind of value that is not known"),
        })
    }

    fn list(&mut self) -> Result<Fact> {
        let (kind, n) = (self.small()?, self.size()?);
        // Every entry takes at least a byte, so a wrong count ends here.
        ensure!(
            kind != 9 && n <= self.raw.len(),
            "this GGUF file is damaged"
        );
        if kind == 8 {
            return Ok(Fact::Texts(
                (0..n).map(|_| self.text()).collect::<Result<_>>()?,
            ));
        }
        let mut all = Vec::new();
        for _ in 0..n {
            match self.fact(kind)? {
                Fact::Whole(v) => all.push(i64::try_from(v)?),
                _ => all.clear(),
            }
        }
        Ok(if all.len() == n {
            Fact::Wholes(all)
        } else {
            Fact::Other
        })
    }
}

/// How the numbers of a tensor are stored
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    F32,
    F16,
    BF16,
    Q8,
    Q4,
    Q4K,
    Q5K,
    Q6K,
}

impl Kind {
    fn of(n: u32) -> Result<Self> {
        Ok(match n {
            0 => Self::F32,
            1 => Self::F16,
            2 => Self::Q4,
            8 => Self::Q8,
            12 => Self::Q4K,
            13 => Self::Q5K,
            14 => Self::Q6K,
            30 => Self::BF16,
            _ => bail!(
                "the weights of this GGUF file are stored in a way that is not read here. \
                 Take one with F16, BF16, Q8_0, Q6_K, Q5_K, Q4_K or Q4_0"
            ),
        })
    }

    /// Weights in a block, and its bytes
    fn block(self) -> (usize, usize) {
        match self {
            Self::F32 => (1, 4),
            Self::F16 | Self::BF16 => (1, 2),
            Self::Q8 => (32, 34),
            Self::Q4 => (32, 18),
            Self::Q4K => (LARGE, 144),
            Self::Q5K => (LARGE, 176),
            Self::Q6K => (LARGE, 210),
        }
    }

    fn row(self, raw: &[u8]) -> Vec<f32> {
        let two = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
        let blocks = raw.chunks_exact(self.block().1);
        match self {
            Self::F32 => blocks
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
            Self::F16 => blocks.map(|b| from_half(two(b))).collect(),
            Self::BF16 => blocks
                .map(|b| f32::from_bits(u32::from(two(b)) << 16))
                .collect(),
            Self::Q8 => quant::decode(raw, Format::Eight),
            Self::Q4 => quant::decode(raw, Format::Four),
            Self::Q4K => blocks
                .flat_map(|b| with_lows(b, |i| nibble(&b[16..], i)))
                .collect(),
            Self::Q5K => blocks
                .flat_map(|b| {
                    let high = |i: usize| (b[16 + i % 32] >> (i / 32)) & 1;
                    with_lows(b, |i| nibble(&b[48..], i) | high(i) << 4)
                })
                .collect(),
            Self::Q6K => blocks.flat_map(six_bits).collect(),
        }
    }
}

/// Weight `i` of a large block: 64 neighbours share 32 bytes, the first half
/// of them in the low four bits.
fn nibble(codes: &[u8], i: usize) -> u8 {
    let (group, i) = (i / 64, i % 64);
    (codes[group * 32 + i % 32] >> (i / 32 * 4)) & 15
}

/// Eight parts of 32 weights, each `scale * code - low`. The scales and lows
/// have six bits, packed into twelve bytes, and two common factors.
fn with_lows(b: &[u8], code: impl Fn(usize) -> u8) -> Vec<f32> {
    let factor = |at: usize| from_half(u16::from_le_bytes([b[at], b[at + 1]]));
    let (scale, low) = (factor(0), factor(2));
    let s = &b[4..16];
    let six = |part: usize, shift: usize| -> u8 {
        let first = shift * 4;
        if part < 4 {
            s[first + part] & 63
        } else {
            let rest = (s[8 + part - 4] >> (4 * shift)) & 15;
            rest | (s[first + part - 4] >> 6) << 4
        }
    };
    (0..LARGE)
        .map(|i| {
            let part = i / 32;
            scale * f32::from(six(part, 0)) * f32::from(code(i)) - low * f32::from(six(part, 1))
        })
        .collect()
}

fn six_bits(b: &[u8]) -> Vec<f32> {
    let scale = from_half(u16::from_le_bytes([b[208], b[209]]));
    (0..LARGE)
        .map(|i| {
            let (half, within) = (i / 128, i % 128);
            let low = (b[half * 64 + within % 64] >> (within / 64 * 4)) & 15;
            let high = (b[128 + half * 32 + within % 32] >> (within / 32 * 2)) & 3;
            let code = f32::from(low | high << 4) - 32.0;
            scale * f32::from(b[192 + i / 16] as i8) * code
        })
        .collect()
}

struct Tensor {
    /// Slowest changing size first
    shape: Vec<usize>,
    kind: Kind,
    at: Range<usize>,
}

struct Gguf {
    map: Mmap,
    facts: HashMap<String, Fact>,
    tensors: BTreeMap<String, Tensor>,
}

impl Gguf {
    fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: only read, and for a short time. Every place in it is checked
        // against its length.
        let map = unsafe { Mmap::map(&file)? };
        let mut r = Reader { raw: &map, at: 0 };
        ensure!(
            r.take(4).is_ok_and(|m| m == b"GGUF"),
            "this is not a GGUF file"
        );
        let version = r.small()?;
        ensure!(
            (2..=3).contains(&version),
            "this kind of GGUF file (version {version}) is not read here"
        );
        let (count, about) = (r.size()?, r.size()?);
        let mut facts = HashMap::new();
        for _ in 0..about {
            let key = r.text()?;
            let kind = r.small()?;
            facts.insert(key, r.fact(kind)?);
        }
        let mut found = Vec::new();
        for _ in 0..count {
            let name = r.text()?;
            let sizes = r.small()?;
            ensure!((1..=4).contains(&sizes), "tensor {name} has a wrong shape");
            let mut shape = (0..sizes).map(|_| r.size()).collect::<Result<Vec<_>>>()?;
            shape.reverse();
            found.push((name, shape, r.small()?, r.size()?));
        }
        let align = match facts.get("general.alignment") {
            Some(Fact::Whole(n)) => usize::try_from(*n)?,
            _ => 32,
        };
        ensure!(align.is_power_of_two(), "this GGUF file is damaged");
        let start = r.at.next_multiple_of(align);
        let mut tensors = BTreeMap::new();
        for (name, shape, kind, offset) in found {
            let kind = Kind::of(kind)?;
            let (weights, bytes) = kind.block();
            let cols = *shape.last().context("no shape")?;
            ensure!(
                cols > 0 && cols.is_multiple_of(weights),
                "tensor {name} has a wrong shape"
            );
            let mut rows = shape[..shape.len() - 1].iter();
            let size = rows.try_fold(cols / weights * bytes, |n: usize, d| n.checked_mul(*d));
            let from = start.checked_add(offset);
            let at = from.and_then(|a| Some(a..a.checked_add(size?)?));
            let at = at.filter(|a| a.end <= map.len());
            let at = at.with_context(|| format!("tensor {name} points outside the file"))?;
            tensors.insert(name, Tensor { shape, kind, at });
        }
        Ok(Self {
            map,
            facts,
            tensors,
        })
    }

    fn text(&self, key: &str) -> Option<&str> {
        match self.facts.get(key)? {
            Fact::Text(t) => Some(t),
            _ => None,
        }
    }

    fn whole(&self, key: &str) -> Option<usize> {
        match self.facts.get(key)? {
            Fact::Whole(n) => usize::try_from(*n).ok(),
            _ => None,
        }
    }

    fn float(&self, key: &str) -> Option<f64> {
        match self.facts.get(key)? {
            Fact::Float(v) => Some(*v),
            _ => None,
        }
    }

    fn vector(&self, name: &str) -> Option<Vec<f32>> {
        let t = self.tensors.get(name)?;
        (t.shape.len() == 1).then(|| t.kind.row(&self.map[t.at.clone()]))
    }

    /// The contents of `config.json`.
    fn config(&self) -> Result<Value> {
        let kind = self.text("general.architecture").unwrap_or("unknown");
        ensure!(
            ["qwen3", "qwen2", "llama"].contains(&kind),
            "unsupported model type {kind:?}; this engine runs qwen3, qwen2 and llama"
        );
        let need = |key: &str| {
            self.whole(&format!("{kind}.{key}"))
                .with_context(|| format!("this GGUF file does not say its {key}"))
        };
        let words = self.tensors.get("token_embd.weight");
        let words = words.context("this GGUF file has no words")?.shape[0];
        let (hidden, heads) = (need("embedding_length")?, need("attention.head_count")?);
        let base = self.float(&format!("{kind}.rope.freq_base"));
        let mut c = json!({
            "model_type": kind,
            "architectures": [match kind {
                "qwen3" => "Qwen3ForCausalLM",
                "qwen2" => "Qwen2ForCausalLM",
                _ => "LlamaForCausalLM",
            }],
            "hidden_act": "silu",
            "torch_dtype": "bfloat16",
            "hidden_size": hidden,
            "intermediate_size": need("feed_forward_length")?,
            "num_hidden_layers": need("block_count")?,
            "num_attention_heads": heads,
            "num_key_value_heads": need("attention.head_count_kv").unwrap_or(heads),
            "head_dim": need("attention.key_length").unwrap_or(hidden / heads.max(1)),
            "vocab_size": words,
            "max_position_embeddings": need("context_length")?,
            "rms_norm_eps": self
                .float(&format!("{kind}.attention.layer_norm_rms_epsilon"))
                .context("this GGUF file does not say how it normalises")?,
            "rope_theta": base.unwrap_or(10_000.0),
            "tie_word_embeddings": !self.tensors.contains_key("output.weight"),
        });
        let scaling = self.text(&format!("{kind}.rope.scaling.type"));
        ensure!(
            scaling.is_none_or(|s| s == "none"),
            "this model stretches its positions in a way that is not supported"
        );
        if let Some(slower) = self.vector("rope_freqs.weight") {
            // Only the resulting numbers are in the file. All published models
            // that have them use these limits, and the result is compared.
            let factor = slower.iter().copied().fold(1.0, f32::max);
            c["rope_scaling"] = json!({
                "rope_type": "llama3", "factor": factor, "low_freq_factor": 1.0,
                "high_freq_factor": 4.0, "original_max_position_embeddings": 8192,
            });
            let read = Config::read(c.to_string().as_bytes())?;
            let mut plain = c.clone();
            plain["rope_scaling"] = Value::Null;
            let plain = Config::read(plain.to_string().as_bytes())?;
            let same = slower.len() == read.head_dim / 2
                && slower.iter().enumerate().all(|(i, s)| {
                    let ours = plain.angle(1, i) / read.angle(1, i);
                    (ours / f64::from(*s) - 1.0).abs() < 0.001
                });
            ensure!(
                same,
                "this model stretches its positions in a way that is not supported"
            );
        }
        Config::read(c.to_string().as_bytes())?;
        Ok(c)
    }

    /// The contents of `tokenizer.json`.
    fn tokenizer(&self) -> Result<Value> {
        let kind = self.text("tokenizer.ggml.model").unwrap_or("none");
        ensure!(
            kind == "gpt2",
            "this model cuts text into words in a way ({kind}) that is not supported"
        );
        let pre = self.text("tokenizer.ggml.pre").unwrap_or("not stated");
        let split = |pattern: &str| {
            json!({"type": "Sequence", "pretokenizers": [
                {"type": "Split", "pattern": {"Regex": pattern}, "behavior": "Isolated", "invert": false},
                {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false}]})
        };
        let (steps, unify) = match pre {
            "qwen2" | "deepseek-r1-qwen" => (split(bpe::SPLIT), true),
            "llama-bpe" | "llama3" | "llama-v3" => (split(LLAMA3_SPLIT), false),
            "smollm" => (
                json!({"type": "Sequence", "pretokenizers": [
                    {"type": "Digits", "individual_digits": true},
                    {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": true, "use_regex": true}]}),
                false,
            ),
            _ => {
                bail!("this model cuts text into words in a way ({pre}) that is not supported")
            }
        };
        let (Some(Fact::Texts(names)), Some(Fact::Wholes(kinds)), Some(Fact::Texts(merges))) = (
            self.facts.get("tokenizer.ggml.tokens"),
            self.facts.get("tokenizer.ggml.token_type"),
            self.facts.get("tokenizer.ggml.merges"),
        ) else {
            bail!("this GGUF file does not hold the words of its model")
        };
        ensure!(names.len() == kinds.len(), "this GGUF file is damaged");
        let (mut vocab, mut added) = (serde_json::Map::new(), Vec::new());
        for (id, (name, kind)) in names.iter().zip(kinds).enumerate() {
            match kind {
                // Control tokens, and others that are found whole in a text
                3 | 4 => added.push(json!({
                    "id": id, "content": name, "single_word": false, "lstrip": false,
                    "rstrip": false, "normalized": false, "special": *kind == 3,
                })),
                5 => {} // fills up the table
                _ => {
                    vocab.insert(name.clone(), json!(id));
                }
            }
        }
        Ok(json!({
            "version": "1.0", "truncation": null, "padding": null, "added_tokens": added,
            "normalizer": unify.then(|| json!({"type": "NFC"})),
            "pre_tokenizer": steps, "post_processor": null,
            "decoder": {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false},
            "model": {"type": "BPE", "dropout": null, "unk_token": null, "continuing_subword_prefix": null,
                      "end_of_word_suffix": null, "fuse_unk": false, "byte_fallback": false,
                      "ignore_merges": false, "vocab": vocab, "merges": merges},
        }))
    }
}

/// What a tensor is called in published models, and in how many heads its rows
/// must be sorted back into halves; 0 for none.
fn published(name: &str, c: &Config) -> Option<(String, usize)> {
    let whole = match name {
        "token_embd.weight" => "model.embed_tokens.weight",
        "output_norm.weight" => "model.norm.weight",
        "output.weight" => "lm_head.weight",
        _ => "",
    };
    if !whole.is_empty() {
        return Some((whole.into(), 0));
    }
    let (layer, part) = name.strip_prefix("blk.")?.split_once('.')?;
    let layer: usize = layer.parse().ok().filter(|l| *l < c.num_hidden_layers)?;
    let (part, end) = part.rsplit_once('.')?;
    let to = match part {
        "attn_norm" => "input_layernorm",
        "ffn_norm" => "post_attention_layernorm",
        "attn_q" => "self_attn.q_proj",
        "attn_k" => "self_attn.k_proj",
        "attn_v" => "self_attn.v_proj",
        "attn_output" => "self_attn.o_proj",
        "attn_q_norm" => "self_attn.q_norm",
        "attn_k_norm" => "self_attn.k_norm",
        "ffn_gate" => "mlp.gate_proj",
        "ffn_up" => "mlp.up_proj",
        "ffn_down" => "mlp.down_proj",
        _ => return None,
    };
    let bias = end == "bias" && c.has_biases() && ["attn_q", "attn_k", "attn_v"].contains(&part);
    let weave = match part {
        "attn_q" if c.model_type == "llama" => c.num_attention_heads,
        "attn_k" if c.model_type == "llama" => c.num_key_value_heads,
        _ => 0,
    };
    (end == "weight" || bias).then(|| (format!("model.layers.{layer}.{to}.{end}"), weave))
}

/// Write the model in the GGUF file `from` into the empty folder `to`.
pub fn unpack(from: &Path, to: &Path) -> Result<()> {
    let g = Gguf::open(from)?;
    ensure!(
        g.whole("split.count").is_none_or(|n| n <= 1),
        "this model is cut into several GGUF files; join them first"
    );
    let config = g.config()?;
    let c = Config::read(config.to_string().as_bytes())?;
    let words = serde_json::to_vec(&g.tokenizer()?)?;
    let layout = g.text("tokenizer.chat_template").unwrap_or_default();
    let settings = json!({"chat_template": layout, "model_max_length": c.max_position_embeddings,
                          "tokenizer_class": "PreTrainedTokenizerFast"});
    let settings = serde_json::to_vec_pretty(&settings)?;
    // Refuses a model it could not talk with before the large part.
    Tokenizer::read(&words, &settings)?;

    let (mut header, mut all, mut at) = (serde_json::Map::new(), Vec::new(), 0);
    for (name, t) in &g.tensors {
        if name == "rope_freqs.weight" {
            continue;
        }
        let (new, weave) = published(name, &c)
            .with_context(|| format!("this model has a part {name} that is not supported"))?;
        let cols = t.shape[t.shape.len() - 1];
        let rows: usize = t.shape[..t.shape.len() - 1].iter().product();
        ensure!(
            t.shape.len() <= 2 && (weave == 0 || rows.is_multiple_of(2 * weave)),
            "tensor {name} has a wrong shape"
        );
        let end = at + 2 * rows * cols;
        header.insert(
            new,
            json!({"dtype": "BF16", "shape": t.shape, "data_offsets": [at, end]}),
        );
        at = end;
        all.push((t, rows, weave));
    }
    fs::write(to.join("config.json"), serde_json::to_vec_pretty(&config)?)?;
    fs::write(to.join("tokenizer.json"), words)?;
    fs::write(to.join("tokenizer_config.json"), settings)?;
    let mut header = serde_json::to_vec(&header)?;
    header.resize(header.len().next_multiple_of(8), b' ');
    let mut out = BufWriter::new(File::create(to.join("model.safetensors"))?);
    out.write_all(&(header.len() as u64).to_le_bytes())?;
    out.write_all(&header)?;
    for (t, rows, weave) in all {
        let raw = &g.map[t.at.clone()];
        let stride = raw.len() / rows.max(1);
        let full = |row: usize| -> Result<Vec<u8>> {
            // Neighbouring pairs of a head go back into its two halves.
            let source = match rows.checked_div(weave) {
                Some(d) => {
                    let (head, i) = (row / d, row % d);
                    head * d + i % (d / 2) * 2 + i / (d / 2)
                }
                None => row,
            };
            let mut full = Vec::new();
            let row = t.kind.row(&raw[source * stride..(source + 1) * stride]);
            quant::encode(&row, Format::Full, &mut full)?;
            Ok(full)
        };
        for first in (0..rows).step_by(AT_ONCE) {
            let some = first..rows.min(first + AT_ONCE);
            for row in some.into_par_iter().map(full).collect::<Result<Vec<_>>>()? {
                out.write_all(&row)?;
            }
        }
    }
    out.into_inner()?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gguf, tensors::Checkpoint};
    use std::path::PathBuf;

    fn folder(name: &str) -> PathBuf {
        let at = std::env::temp_dir().join(format!("langrad-ungguf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(&at).unwrap();
        at
    }

    fn tiny() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/langrad-tiny")
    }

    #[test]
    fn a_model_comes_back_as_it_was() {
        let at = folder("back");
        for (format, close) in [
            (Format::Full, 0.0),
            (Format::Eight, 0.02),
            (Format::Four, 0.3),
        ] {
            let (file, to) = (
                at.join(format!("{format:?}.gguf")),
                at.join(format!("{format:?}")),
            );
            fs::create_dir(&to).unwrap();
            gguf::write(&tiny(), None, format, "tiny", &file).unwrap();
            unpack(&file, &to).unwrap();
            let c = Config::load(&to).unwrap();
            assert_eq!((c.model_type.as_str(), c.vocab_size), ("llama", 2048));
            let old = Checkpoint::open_dir(&tiny()).unwrap();
            let new = Checkpoint::open_dir(&to).unwrap();
            assert_eq!(old.names(), new.names());
            for (name, shape) in old.names() {
                let all = |c: &Checkpoint| match *shape {
                    [len] => c.vector(name, len).unwrap(),
                    [rows, cols] => {
                        let m = c.matrix(name, rows, cols).unwrap();
                        (0..rows).flat_map(|i| m.row(i)).collect()
                    }
                    _ => unreachable!(),
                };
                for (a, b) in all(&old).iter().zip(all(&new)) {
                    assert!((a - b).abs() <= close, "{format:?} {name}: {a} became {b}");
                }
            }
            let words = |dir: &Path| {
                let t = Tokenizer::load(&dir.join("tokenizer.json")).unwrap();
                t.encode_template("<|im_start|>user\nWhat's 12 + 30, naïve?<|im_end|>\n")
                    .unwrap()
            };
            assert_eq!(words(&tiny()), words(&to));
        }
        fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn damaged_files_are_refused() {
        let at = folder("damaged");
        let file = at.join("a.gguf");
        gguf::write(&tiny(), None, Format::Eight, "tiny", &file).unwrap();
        let good = fs::read(&file).unwrap();
        let to = at.join("to");
        fs::create_dir(&to).unwrap();
        for cut in [0, 3, 4, 20, 100, 5000, good.len() - 40] {
            fs::write(&file, &good[..cut]).unwrap();
            assert!(unpack(&file, &to).is_err(), "cut at {cut}");
        }
        // Huge counts must not take memory or time.
        for place in [8, 16, 24] {
            let mut bad = good.clone();
            bad[place..place + 8].fill(0xff);
            fs::write(&file, &bad).unwrap();
            assert!(unpack(&file, &to).is_err(), "count at {place}");
        }
        fs::remove_dir_all(at).unwrap();
    }

    /// Blocks made by hand after the published layouts.
    #[test]
    fn large_blocks_are_read_as_published() {
        let one = 0x3c00u16.to_le_bytes();
        // Scales 1..8 and lows 8..1 of the eight parts; the codes count up.
        let (scale, low) = ([1u8, 2, 3, 4, 5, 6, 7, 40], [8u8, 7, 6, 5, 4, 3, 2, 33]);
        let mut twelve = [0u8; 12];
        for i in 0..4 {
            twelve[i] = scale[i] | (scale[i + 4] >> 4) << 6;
            twelve[i + 4] = low[i] | (low[i + 4] >> 4) << 6;
            twelve[i + 8] = (scale[i + 4] & 15) | (low[i + 4] & 15) << 4;
        }
        let head = [&one[..], &one[..], &twelve[..]].concat();
        let want = |code: fn(usize) -> usize| -> Vec<f32> {
            (0..256)
                .map(|i| f32::from(scale[i / 32]) * code(i) as f32 - f32::from(low[i / 32]))
                .collect()
        };
        let mut four = head.clone();
        let mut five = [&head[..], &[0; 160][..]].concat();
        for group in 0..4 {
            for i in 0..32 {
                let (a, b) = (group * 64 + i, group * 64 + 32 + i);
                four.push(((a % 16) | ((b % 16) << 4)) as u8);
                let code = |i: usize| i * 7 % 32;
                five[48 + group * 32 + i] = ((code(a) % 16) | ((code(b) % 16) << 4)) as u8;
                five[16 + i] |= ((code(a) / 16) << (2 * group)) as u8;
                five[16 + i] |= ((code(b) / 16) << (2 * group + 1)) as u8;
            }
        }
        assert_eq!(Kind::Q4K.row(&four), want(|i| i % 16));
        assert_eq!(Kind::Q5K.row(&five), want(|i| i * 7 % 32));
        let mut six = vec![0u8; 210];
        six[208..].copy_from_slice(&one);
        for i in 0..256 {
            let (half, within, code) = (i / 128, i % 128, i * 5 % 64);
            six[half * 64 + within % 64] |= ((code % 16) << (within / 64 * 4)) as u8;
            six[128 + half * 32 + within % 32] |= ((code / 16) << (within / 32 * 2)) as u8;
            six[192 + i / 16] = (i as i32 / 16 - 8) as i8 as u8;
        }
        let want: Vec<f32> = (0..256)
            .map(|i| (i / 16 - 8) as f32 * ((i * 5 % 64) - 32) as f32)
            .collect();
        assert_eq!(Kind::Q6K.row(&six), want);
    }
}

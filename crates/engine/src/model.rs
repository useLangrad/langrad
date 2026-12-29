//! Decoder of the Qwen3, Qwen2 and Llama families, written from the published
//! architectures. They differ in two places: Qwen3 normalises queries and keys,
//! Qwen2 adds a constant to queries, keys and values.

use crate::{
    adapter::{Adapter, Slot},
    tensors::{Checkpoint, Matrix},
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize, Clone, Debug)]
pub struct Config {
    pub model_type: String,
    pub hidden_size: usize,
    pub intermediate_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    pub num_key_value_heads: usize,
    /// Left out by some models, then `hidden_size / num_attention_heads`.
    #[serde(default)]
    pub head_dim: usize,
    pub vocab_size: usize,
    pub max_position_embeddings: usize,
    pub rms_norm_eps: f32,
    pub rope_theta: f64,
    #[serde(default)]
    pub tie_word_embeddings: bool,
    #[serde(default)]
    rope_scaling: Option<serde_json::Value>,
    #[serde(default)]
    attention_bias: bool,
    #[serde(default)]
    mlp_bias: bool,
    #[serde(default)]
    use_sliding_window: bool,
    #[serde(skip)]
    stretch: Option<Stretch>,
}

/// How Llama 3 slows the rotation of far positions, so that a model made for
/// short texts can read long ones.
#[derive(Deserialize, Clone, Debug)]
struct Stretch {
    factor: f64,
    low_freq_factor: f64,
    high_freq_factor: f64,
    original_max_position_embeddings: f64,
}

impl Config {
    pub fn load(dir: &Path) -> Result<Self> {
        Self::read(&std::fs::read(dir.join("config.json")).context("reading config.json")?)
    }

    pub fn read(raw: &[u8]) -> Result<Self> {
        let mut raw: serde_json::Value = serde_json::from_slice(raw).context("config.json")?;
        ensure!(raw.is_object(), "config.json is not a list of settings");
        // Newer files keep the rotation settings in a group of their own.
        let rope = raw["rope_parameters"].take();
        if !rope.is_null() {
            raw["rope_theta"] = rope["rope_theta"].clone();
            if rope["rope_type"] != "default" {
                raw["rope_scaling"] = rope;
            }
        }
        // First, because other types also have other settings.
        let kind = raw["model_type"].as_str().unwrap_or_default();
        ensure!(
            ["qwen3", "qwen2", "llama"].contains(&kind),
            "unsupported model type {kind:?}; this engine runs qwen3, qwen2 and llama"
        );
        let mut c: Config = serde_json::from_value(raw).context("config.json")?;
        ensure!(
            !c.attention_bias && !c.mlp_bias && !c.use_sliding_window,
            "this model uses a variant of its architecture that is not supported"
        );
        if let Some(rope) = c.rope_scaling.take() {
            ensure!(
                rope["rope_type"] == "llama3",
                "unsupported rope type {}",
                rope["rope_type"]
            );
            let s: Stretch = serde_json::from_value(rope).context("config.json")?;
            ensure!(
                s.factor > 0.0
                    && s.low_freq_factor > 0.0
                    && s.high_freq_factor > s.low_freq_factor
                    && s.original_max_position_embeddings > 0.0,
                "config.json has impossible rotation settings"
            );
            c.stretch = Some(s);
        }
        if c.head_dim == 0 {
            c.head_dim = c.hidden_size / c.num_attention_heads.max(1);
        }
        ensure!(
            c.head_dim > 0
                && c.head_dim.is_multiple_of(2)
                && c.num_key_value_heads > 0
                && c.num_attention_heads.is_multiple_of(c.num_key_value_heads),
            "config.json has inconsistent attention sizes"
        );
        Ok(c)
    }

    /// How far pair `i` of a head's numbers turns at position `p`.
    pub(crate) fn angle(&self, p: usize, i: usize) -> f64 {
        let slow = self.rope_theta.powf(i as f64 / (self.head_dim / 2) as f64);
        let a = p as f64 / slow;
        let Some(s) = &self.stretch else {
            return a;
        };
        // Full turns that fit into the length the model was first made for
        let turns = s.original_max_position_embeddings / (std::f64::consts::TAU * slow);
        let part = (turns - s.low_freq_factor) / (s.high_freq_factor - s.low_freq_factor);
        let part = part.clamp(0.0, 1.0);
        a * (part + (1.0 - part) / s.factor)
    }

    pub(crate) fn is_stretched(&self) -> bool {
        self.stretch.is_some()
    }

    /// Whether queries and keys are normalised.
    pub(crate) fn has_head_norms(&self) -> bool {
        self.model_type == "qwen3"
    }

    /// Whether a constant is added to queries, keys and values.
    pub(crate) fn has_biases(&self) -> bool {
        self.model_type == "qwen2"
    }
}

pub(crate) struct Layer {
    pub(crate) input_norm: Vec<f32>,
    pub(crate) q: Matrix,
    pub(crate) k: Matrix,
    pub(crate) v: Matrix,
    pub(crate) o: Matrix,
    pub(crate) head_norms: Option<[Vec<f32>; 2]>,
    /// Added to queries, keys and values
    pub(crate) biases: Option<[Vec<f32>; 3]>,
    pub(crate) post_norm: Vec<f32>,
    pub(crate) gate: Matrix,
    pub(crate) up: Matrix,
    pub(crate) down: Matrix,
}

pub struct Model {
    pub config: Config,
    pub(crate) embed: Matrix,
    pub(crate) head: Matrix,
    pub(crate) norm: Vec<f32>,
    pub(crate) layers: Vec<Layer>,
    /// Trained add-on applied on top of the frozen weights.
    pub adapter: Option<Adapter>,
}

/// Keys and values of every token seen so far, per layer.
pub struct KvCache {
    layers: Vec<(Vec<f32>, Vec<f32>)>,
    len: usize,
    capacity: usize,
}

impl KvCache {
    /// Reserves everything up front, so running out of memory is an error here
    /// and not a crash in the middle of an answer.
    pub fn new(config: &Config, capacity: usize) -> Result<Self> {
        ensure!(
            capacity <= config.max_position_embeddings,
            "context of {capacity} tokens exceeds the model's limit of {}",
            config.max_position_embeddings
        );
        let floats = capacity * config.num_key_value_heads * config.head_dim;
        let reserve = || -> Result<Vec<f32>> {
            let mut v = Vec::new();
            v.try_reserve_exact(floats)
                .context("not enough memory for this context size; try a smaller one")?;
            Ok(v)
        };
        let layers = (0..config.num_hidden_layers)
            .map(|_| Ok((reserve()?, reserve()?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            layers,
            len: 0,
            capacity,
        })
    }

    /// Forget everything but keep the memory.
    pub fn clear(&mut self) {
        for (k, v) in &mut self.layers {
            k.clear();
            v.clear();
        }
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn remaining(&self) -> usize {
        self.capacity - self.len
    }
}

pub(crate) fn rms_norm(x: &mut [f32], weight: &[f32], eps: f32) {
    for row in x.chunks_exact_mut(weight.len()) {
        let mean = row.iter().map(|v| v * v).sum::<f32>() / row.len() as f32;
        let scale = 1.0 / (mean + eps).sqrt();
        for (v, w) in row.iter_mut().zip(weight) {
            *v *= scale * w;
        }
    }
}

/// `x` holds one token per row; returns `x * m^T`.
pub(crate) fn matmul(x: &[f32], m: &Matrix) -> Vec<f32> {
    let n = x.len() / m.cols;
    // One task per block of output rows. Output is gathered as [out][token],
    // which streams each weight row through the cache once, then transposed.
    let mut by_row = vec![0f32; m.rows * n];
    by_row
        .par_chunks_mut(n * 32)
        .enumerate()
        .for_each(|(block, out)| {
            for (r, out) in out.chunks_exact_mut(n).enumerate() {
                for (t, o) in out.iter_mut().enumerate() {
                    *o = m.dot_row(block * 32 + r, &x[t * m.cols..(t + 1) * m.cols]);
                }
            }
        });
    if n == 1 {
        return by_row;
    }
    let mut out = vec![0f32; m.rows * n];
    out.par_chunks_exact_mut(m.rows)
        .enumerate()
        .for_each(|(t, row)| {
            for (r, o) in row.iter_mut().enumerate() {
                *o = by_row[r * n + t];
            }
        });
    out
}

pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (ac, at) = a.as_chunks::<16>();
    let (bc, bt) = b.as_chunks::<16>();
    let mut acc = [0f32; 16];
    for (x, y) in ac.iter().zip(bc) {
        for l in 0..16 {
            acc[l] += x[l] * y[l];
        }
    }
    acc.iter().sum::<f32>() + at.iter().zip(bt).map(|(x, y)| x * y).sum::<f32>()
}

pub(crate) fn softmax(x: &mut [f32]) {
    let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for v in x.iter_mut() {
        *v = (*v - max).exp();
        sum += *v;
    }
    for v in x {
        *v /= sum;
    }
}

pub(crate) fn head_norms(w: &Checkpoint, c: &Config, i: usize) -> Result<Option<[Vec<f32>; 2]>> {
    if !c.has_head_norms() {
        return Ok(None);
    }
    let get = |s| {
        w.vector(
            &format!("model.layers.{i}.self_attn.{s}_norm.weight"),
            c.head_dim,
        )
    };
    Ok(Some([get("q")?, get("k")?]))
}

pub(crate) fn biases(w: &Checkpoint, c: &Config, i: usize) -> Result<Option<[Vec<f32>; 3]>> {
    if !c.has_biases() {
        return Ok(None);
    }
    let get = |s, heads| {
        let name = format!("model.layers.{i}.self_attn.{s}_proj.bias");
        w.vector(&name, heads * c.head_dim)
    };
    let kv = c.num_key_value_heads;
    Ok(Some([
        get("q", c.num_attention_heads)?,
        get("k", kv)?,
        get("v", kv)?,
    ]))
}

impl Layer {
    /// Adds the constant of queries, keys or values, if the model has one.
    pub(crate) fn add_bias(&self, slot: Slot, y: &mut [f32]) {
        if let Some(b) = self.biases.as_ref().and_then(|b| b.get(slot as usize)) {
            for row in y.chunks_exact_mut(b.len()) {
                add(row, b);
            }
        }
    }
}

impl Model {
    pub fn load(dir: &Path) -> Result<Self> {
        Self::build(Config::load(dir)?, &Checkpoint::open_dir(dir)?)
    }

    pub fn build(c: Config, w: &Checkpoint) -> Result<Self> {
        let (h, d) = (c.hidden_size, c.head_dim);
        let (q, kv) = (c.num_attention_heads * d, c.num_key_value_heads * d);
        let layers = (0..c.num_hidden_layers)
            .map(|i| {
                let n = |s: &str| format!("model.layers.{i}.{s}.weight");
                Ok(Layer {
                    input_norm: w.vector(&n("input_layernorm"), h)?,
                    q: w.matrix(&n("self_attn.q_proj"), q, h)?,
                    k: w.matrix(&n("self_attn.k_proj"), kv, h)?,
                    v: w.matrix(&n("self_attn.v_proj"), kv, h)?,
                    o: w.matrix(&n("self_attn.o_proj"), h, q)?,
                    head_norms: head_norms(w, &c, i)?,
                    biases: biases(w, &c, i)?,
                    post_norm: w.vector(&n("post_attention_layernorm"), h)?,
                    gate: w.matrix(&n("mlp.gate_proj"), c.intermediate_size, h)?,
                    up: w.matrix(&n("mlp.up_proj"), c.intermediate_size, h)?,
                    down: w.matrix(&n("mlp.down_proj"), h, c.intermediate_size)?,
                })
            })
            .collect::<Result<_>>()?;
        let embed = w.matrix("model.embed_tokens.weight", c.vocab_size, h)?;
        let head = if c.tie_word_embeddings {
            embed.clone()
        } else {
            w.matrix("lm_head.weight", c.vocab_size, h)?
        };
        Ok(Self {
            embed,
            head,
            norm: w.vector("model.norm.weight", h)?,
            layers,
            adapter: None,
            config: c,
        })
    }

    /// Feed tokens and return the logits that follow the last one.
    pub fn forward(&self, tokens: &[u32], cache: &mut KvCache) -> Result<Vec<f32>> {
        let c = &self.config;
        ensure!(!tokens.is_empty(), "no tokens to process");
        ensure!(
            tokens.len() <= cache.remaining(),
            "context is full: {} more tokens do not fit in {}",
            tokens.len(),
            cache.capacity
        );
        ensure!(
            tokens.iter().all(|t| (*t as usize) < c.vocab_size),
            "token outside the model's vocabulary"
        );
        let mut x: Vec<f32> = tokens
            .iter()
            .flat_map(|t| self.embed.row(*t as usize))
            .collect();
        let start = cache.len;
        let half = c.head_dim / 2;
        let angles: Vec<(f32, f32)> = (start..start + tokens.len())
            .flat_map(|p| {
                (0..half).map(move |i| {
                    let a = c.angle(p, i);
                    (a.cos() as f32, a.sin() as f32)
                })
            })
            .collect();
        for (i, (layer, kv)) in self.layers.iter().zip(&mut cache.layers).enumerate() {
            let mut h = x.clone();
            rms_norm(&mut h, &layer.input_norm, c.rms_norm_eps);
            let h = self.attention(i, layer, &h, &angles, kv, start);
            add(&mut x, &h);

            let mut h = x.clone();
            rms_norm(&mut h, &layer.post_norm, c.rms_norm_eps);
            let mut gate = self.linear(i, Slot::Gate, &h, &layer.gate);
            let up = self.linear(i, Slot::Up, &h, &layer.up);
            for (g, u) in gate.iter_mut().zip(&up) {
                *g = *g / (1.0 + (-*g).exp()) * u;
            }
            add(&mut x, &self.linear(i, Slot::Down, &gate, &layer.down));
        }
        cache.len += tokens.len();
        let mut last = x.split_off(x.len() - c.hidden_size);
        rms_norm(&mut last, &self.norm, c.rms_norm_eps);
        Ok(matmul(&last, &self.head))
    }

    fn linear(&self, layer: usize, slot: Slot, x: &[f32], w: &Matrix) -> Vec<f32> {
        let mut y = matmul(x, w);
        if let Some(a) = &self.adapter {
            a.layers[layer][slot as usize].add_to(&mut y, x, a.scale());
        }
        self.layers[layer].add_bias(slot, &mut y);
        y
    }

    fn attention(
        &self,
        i: usize,
        l: &Layer,
        x: &[f32],
        angles: &[(f32, f32)],
        (keys, values): &mut (Vec<f32>, Vec<f32>),
        start: usize,
    ) -> Vec<f32> {
        let c = &self.config;
        let (d, half) = (c.head_dim, c.head_dim / 2);
        let (heads, kv_heads) = (c.num_attention_heads, c.num_key_value_heads);
        let mut q = self.linear(i, Slot::Q, x, &l.q);
        let mut k = self.linear(i, Slot::K, x, &l.k);
        if let Some([q_norm, k_norm]) = &l.head_norms {
            rms_norm(&mut q, q_norm, c.rms_norm_eps);
            rms_norm(&mut k, k_norm, c.rms_norm_eps);
        }
        for (m, n) in [(&mut q, heads), (&mut k, kv_heads)] {
            for (row, angles) in m.chunks_exact_mut(n * d).zip(angles.chunks_exact(half)) {
                for head in row.chunks_exact_mut(d) {
                    let (a, b) = head.split_at_mut(half);
                    for ((a, b), (cos, sin)) in a.iter_mut().zip(b).zip(angles) {
                        (*a, *b) = (*a * cos - *b * sin, *b * cos + *a * sin);
                    }
                }
            }
        }
        keys.extend(k);
        values.extend(self.linear(i, Slot::V, x, &l.v));

        let scale = 1.0 / (d as f32).sqrt();
        let mut out = vec![0f32; q.len()];
        out.par_chunks_exact_mut(d)
            .zip(q.par_chunks_exact(d))
            .enumerate()
            .for_each(|(at_, (out, q))| {
                let (token, head) = (at_ / heads, at_ % heads);
                let kv = head / (heads / kv_heads);
                let at = |p: usize| (p * kv_heads + kv) * d;
                // Only positions up to this token: causal by construction.
                let mut w: Vec<f32> = (0..=start + token)
                    .map(|p| dot(q, &keys[at(p)..at(p) + d]) * scale)
                    .collect();
                softmax(&mut w);
                for (p, w) in w.iter().enumerate() {
                    for (o, v) in out.iter_mut().zip(&values[at(p)..at(p) + d]) {
                        *o += w * v;
                    }
                }
            });
        self.linear(i, Slot::O, &out, &l.o)
    }
}

pub(crate) fn add(x: &mut [f32], y: &[f32]) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_layouts_of_the_rotation_settings() {
        let dir = std::env::temp_dir().join(format!("langrad-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let load = |rope: &str| {
            let text = format!(
                r#"{{"model_type":"qwen3","hidden_size":8,"intermediate_size":8,
                "num_hidden_layers":1,"num_attention_heads":2,"num_key_value_heads":1,
                "head_dim":4,"vocab_size":9,"max_position_embeddings":16,
                "rms_norm_eps":1e-6{rope}}}"#
            );
            std::fs::write(dir.join("config.json"), text).unwrap();
            Config::load(&dir)
        };
        let old = load(r#","rope_theta":5000"#).unwrap();
        let new = r#","rope_parameters":{"rope_theta":5000,"rope_type":"default"}"#;
        assert_eq!(old.rope_theta, load(new).unwrap().rope_theta);
        let other = r#","rope_parameters":{"rope_theta":5000,"rope_type":"yarn"}"#;
        assert!(load(other).is_err());
        assert!(!old.is_stretched());
        // Fast turns stay, slow ones become `factor` times slower.
        let far = r#","rope_theta":5000,"rope_scaling":{"rope_type":"llama3","factor":32.0,
            "low_freq_factor":1.0,"high_freq_factor":4.0,"original_max_position_embeddings":64}"#;
        let far = load(far).unwrap();
        assert_eq!(far.angle(3, 0), old.angle(3, 0));
        assert_eq!(far.angle(3, 1), old.angle(3, 1) / 32.0);
        assert!(load("").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

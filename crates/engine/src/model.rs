//! Qwen3 decoder, written from the published architecture.

use crate::tensors::{Checkpoint, Matrix};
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
    pub head_dim: usize,
    pub vocab_size: usize,
    pub max_position_embeddings: usize,
    pub rms_norm_eps: f32,
    pub rope_theta: f64,
    #[serde(default)]
    pub tie_word_embeddings: bool,
}

impl Config {
    pub fn load(dir: &Path) -> Result<Self> {
        let raw = std::fs::read(dir.join("config.json")).context("reading config.json")?;
        let c: Config = serde_json::from_slice(&raw).context("config.json")?;
        ensure!(
            c.model_type == "qwen3",
            "unsupported model type {:?}; this engine runs qwen3",
            c.model_type
        );
        ensure!(
            c.head_dim > 0
                && c.head_dim.is_multiple_of(2)
                && c.num_key_value_heads > 0
                && c.num_attention_heads.is_multiple_of(c.num_key_value_heads),
            "config.json has inconsistent attention sizes"
        );
        Ok(c)
    }
}

struct Layer {
    input_norm: Vec<f32>,
    q: Matrix,
    k: Matrix,
    v: Matrix,
    o: Matrix,
    q_norm: Vec<f32>,
    k_norm: Vec<f32>,
    post_norm: Vec<f32>,
    gate: Matrix,
    up: Matrix,
    down: Matrix,
}

pub struct Model {
    pub config: Config,
    embed: Matrix,
    head: Matrix,
    norm: Vec<f32>,
    layers: Vec<Layer>,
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

fn rms_norm(x: &mut [f32], weight: &[f32], eps: f32) {
    for row in x.chunks_exact_mut(weight.len()) {
        let mean = row.iter().map(|v| v * v).sum::<f32>() / row.len() as f32;
        let scale = 1.0 / (mean + eps).sqrt();
        for (v, w) in row.iter_mut().zip(weight) {
            *v *= scale * w;
        }
    }
}

/// `x` holds one token per row; returns `x * m^T`.
fn matmul(x: &[f32], m: &Matrix) -> Vec<f32> {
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

fn dot(a: &[f32], b: &[f32]) -> f32 {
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

fn softmax(x: &mut [f32]) {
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

impl Model {
    pub fn load(dir: &Path) -> Result<Self> {
        let c = Config::load(dir)?;
        let w = Checkpoint::open_dir(dir)?;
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
                    q_norm: w.vector(&n("self_attn.q_norm"), d)?,
                    k_norm: w.vector(&n("self_attn.k_norm"), d)?,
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
                    let a = p as f64 / c.rope_theta.powf(i as f64 / half as f64);
                    (a.cos() as f32, a.sin() as f32)
                })
            })
            .collect();
        for (layer, kv) in self.layers.iter().zip(&mut cache.layers) {
            let mut h = x.clone();
            rms_norm(&mut h, &layer.input_norm, c.rms_norm_eps);
            let h = self.attention(layer, &h, &angles, kv, start);
            add(&mut x, &h);

            let mut h = x.clone();
            rms_norm(&mut h, &layer.post_norm, c.rms_norm_eps);
            let mut gate = matmul(&h, &layer.gate);
            let up = matmul(&h, &layer.up);
            for (g, u) in gate.iter_mut().zip(&up) {
                *g = *g / (1.0 + (-*g).exp()) * u;
            }
            add(&mut x, &matmul(&gate, &layer.down));
        }
        cache.len += tokens.len();
        let mut last = x.split_off(x.len() - c.hidden_size);
        rms_norm(&mut last, &self.norm, c.rms_norm_eps);
        Ok(matmul(&last, &self.head))
    }

    fn attention(
        &self,
        l: &Layer,
        x: &[f32],
        angles: &[(f32, f32)],
        (keys, values): &mut (Vec<f32>, Vec<f32>),
        start: usize,
    ) -> Vec<f32> {
        let c = &self.config;
        let (d, half) = (c.head_dim, c.head_dim / 2);
        let (heads, kv_heads) = (c.num_attention_heads, c.num_key_value_heads);
        let mut q = matmul(x, &l.q);
        let mut k = matmul(x, &l.k);
        rms_norm(&mut q, &l.q_norm, c.rms_norm_eps);
        rms_norm(&mut k, &l.k_norm, c.rms_norm_eps);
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
        values.extend(matmul(x, &l.v));

        let scale = 1.0 / (d as f32).sqrt();
        let mut out = vec![0f32; q.len()];
        out.par_chunks_exact_mut(d)
            .zip(q.par_chunks_exact(d))
            .enumerate()
            .for_each(|(i, (out, q))| {
                let (token, head) = (i / heads, i % heads);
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
        matmul(&out, &l.o)
    }
}

fn add(x: &mut [f32], y: &[f32]) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += b;
    }
}

//! LoRA training on the CPU. The base weights never change.
//!
//! This is the reference the graphics card trainer is checked against, and its
//! own gradients are checked against finite differences.

#[cfg(not(target_arch = "wasm32"))]
use crate::gpu::train::GpuGradients;
use crate::{
    Model,
    adapter::{Adapter, Lora, SLOTS, Shape, Slot},
    model::{add, dot, matmul, rms_norm, softmax},
    tensors::{Matrix, load_f32, save_f32},
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Tokens to read, and where the answer to learn begins.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Example {
    pub tokens: Vec<u32>,
    /// Only tokens from this index on are learned; the rest is the question.
    pub answer_from: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub shape: Shape,
    pub seed: u64,
    pub learning_rate: f32,
    pub weight_decay: f32,
    pub max_grad_norm: f32,
    /// Digest of the base model and training data, so a resumed run cannot
    /// silently mix inputs.
    pub inputs: String,
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub number: u64,
    pub loss: f32,
    /// How far ordinary answers have moved from the untrained model's
    pub drift: f32,
    pub grad_norm: f32,
}

pub struct Trainer {
    pub model: Model,
    settings: Settings,
    first: Adapter,
    second: Adapter,
    step: u64,
    /// Computes gradients when present; otherwise the CPU does.
    #[cfg(not(target_arch = "wasm32"))]
    gpu: Option<GpuGradients>,
}

const BETA1: f32 = 0.9;
const BETA2: f32 = 0.999;

impl Trainer {
    pub fn new(mut model: Model, settings: Settings) -> Result<Self> {
        ensure!(
            settings.learning_rate > 0.0 && settings.learning_rate.is_finite(),
            "learning rate must be positive"
        );
        let adapter = Adapter::new(&model.config, settings.shape, settings.seed)?;
        let zeros = adapter.zeros_like();
        model.adapter = Some(adapter);
        Ok(Self {
            model,
            settings,
            first: zeros.clone(),
            second: zeros,
            step: 0,
            #[cfg(not(target_arch = "wasm32"))]
            gpu: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Compute gradients on the graphics card, for examples up to `max_tokens`.
    pub fn use_gpu(&mut self, max_tokens: usize) -> Result<String> {
        let gpu = GpuGradients::new(&self.model, self.adapter(), max_tokens)?;
        let name = gpu.adapter_name.clone();
        self.gpu = Some(gpu);
        Ok(name)
    }

    pub fn adapter(&self) -> &Adapter {
        self.model.adapter.as_ref().expect("set in new")
    }

    /// One AdamW update from a batch of examples. `keep` holds ordinary
    /// conversations on which the model should go on predicting what it did
    /// before training; it may be empty.
    pub fn step(&mut self, batch: &[Example], keep: &[Example]) -> Result<Step> {
        #[cfg(not(target_arch = "wasm32"))]
        let slope = match &self.gpu {
            Some(gpu) => gpu.gradients(&self.model, self.adapter(), batch, keep)?,
            None => gradients(&self.model, self.adapter(), batch, keep)?,
        };
        #[cfg(target_arch = "wasm32")]
        let slope = gradients(&self.model, self.adapter(), batch, keep)?;
        let weights = self.model.adapter.as_mut().expect("set in new");
        let moments = (&mut self.first, &mut self.second);
        let step = update(&self.settings, self.step + 1, slope, weights, moments)?;
        self.step += 1;
        Ok(step)
    }

    /// Mean loss per learned token of each example, as the model is now.
    pub fn losses(&self, examples: &[Example]) -> Result<Vec<f32>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(gpu) = &self.gpu {
            return gpu.losses(&self.model, self.adapter(), examples);
        }
        losses(&self.model, self.adapter(), examples)
    }

    /// Updates made so far, earlier sessions included.
    pub fn steps_done(&self) -> u64 {
        self.step
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut all = self.adapter().named("lora");
        all.extend(self.first.named("first"));
        all.extend(self.second.named("second"));
        let note = serde_json::to_string(&(&self.settings, self.step))?;
        save_f32(path, &note, &all)
    }

    /// Continue a saved run. Every setting and input must be the same.
    pub fn resume(model: Model, settings: Settings, path: &Path) -> Result<Self> {
        let (note, mut data) = load_f32(path)?;
        let (saved, step): (Settings, u64) =
            serde_json::from_str(&note).context("not a training checkpoint")?;
        ensure!(
            saved == settings,
            "this checkpoint came from different settings, data or model"
        );
        let mut t = Self::new(model, settings)?;
        t.model
            .adapter
            .as_mut()
            .expect("set in new")
            .fill("lora", &mut data)?;
        t.first.fill("first", &mut data)?;
        t.second.fill("second", &mut data)?;
        t.step = step;
        Ok(t)
    }
}

/// Moves the weights one AdamW step against the slope. `moments` are the
/// running means of the gradient and of its square.
pub(crate) fn update(
    settings: &Settings,
    number: u64,
    slope: Slope,
    weights: &mut Adapter,
    moments: (&mut Adapter, &mut Adapter),
) -> Result<Step> {
    let Slope {
        loss,
        drift,
        mut grads,
    } = slope;
    let norm = grads
        .parts()
        .iter()
        .flat_map(|p| p.iter())
        .map(|v| f64::from(*v) * f64::from(*v))
        .sum::<f64>()
        .sqrt() as f32;
    // Stop before damaged numbers reach the weights.
    ensure!(
        loss.is_finite() && drift.is_finite() && norm.is_finite(),
        "training became unstable at step {number}; nothing was changed"
    );
    let clip = (settings.max_grad_norm / norm.max(1e-12)).min(1.0);
    let t = number as i32;
    let (fix1, fix2) = (1.0 - BETA1.powi(t), 1.0 - BETA2.powi(t));
    let (rate, decay) = (settings.learning_rate, settings.weight_decay);
    let moments = moments.0.parts_mut().into_iter().zip(moments.1.parts_mut());
    let weights = weights.parts_mut();
    for ((w, (m, v)), g) in weights.into_iter().zip(moments).zip(grads.parts_mut()) {
        for (((w, m), v), g) in w.iter_mut().zip(m).zip(v).zip(g) {
            let g = *g * clip;
            *m = BETA1 * *m + (1.0 - BETA1) * g;
            *v = BETA2 * *v + (1.0 - BETA2) * g * g;
            *w -= rate * (*m / fix1 / ((*v / fix2).sqrt() + 1e-8) + decay * *w);
        }
    }
    Ok(Step {
        number,
        loss,
        drift,
        grad_norm: norm,
    })
}

/// Every batch of the whole run, as positions in the example list. Each pass
/// visits every example once, in an order fixed by the seed.
pub fn schedule(examples: usize, batch: usize, passes: usize, seed: u64) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    for pass in 0..passes {
        let mut order: Vec<usize> = (0..examples).collect();
        order.sort_by_key(|i| <[u8; 32]>::from(Sha256::digest(format!("{seed}/{pass}/{i}"))));
        out.extend(order.chunks(batch.max(1)).map(<[usize]>::to_vec));
    }
    out
}

/// What one batch says about the add-on.
pub struct Slope {
    pub loss: f32,
    pub drift: f32,
    pub grads: Adapter,
}

/// Mean loss per learned token of each example.
pub fn losses(model: &Model, adapter: &Adapter, examples: &[Example]) -> Result<Vec<f32>> {
    learned(model, examples)?;
    Ok(examples
        .iter()
        .map(|e| {
            let mut pass = Pass::forward(model, adapter, e);
            (pass.learn(e) / (e.tokens.len() - e.answer_from) as f64) as f32
        })
        .collect())
}

/// Gradient of the mean loss per learned token of `batch`, plus that of the
/// mean distance per token from the untrained model on `keep`. Averaging the
/// two apart keeps long conversations from drowning a short lesson.
pub fn gradients(
    model: &Model,
    adapter: &Adapter,
    batch: &[Example],
    keep: &[Example],
) -> Result<Slope> {
    let mut grads = adapter.zeros_like();
    let untrained = adapter.zeros_like();
    let mut mean = |examples: &[Example], stay: bool| -> Result<f32> {
        let count = learned(model, examples)?;
        let mut total = 0.0;
        for e in examples {
            let mut pass = Pass::forward(model, adapter, e);
            total += if stay {
                pass.stay(
                    &Pass::forward(model, &untrained, e).scores,
                    model.config.vocab_size,
                )
            } else {
                pass.learn(e)
            };
            pass.backward(model, adapter, 1.0 / count as f32, &mut grads);
        }
        Ok((total / count as f64) as f32)
    };
    let loss = mean(batch, false)?;
    let drift = if keep.is_empty() {
        0.0
    } else {
        mean(keep, true)?
    };
    Ok(Slope { loss, drift, grads })
}

/// Check a batch and count the tokens to learn.
pub(crate) fn learned(model: &Model, batch: &[Example]) -> Result<usize> {
    let c = &model.config;
    let mut n = 0;
    for e in batch {
        ensure!(
            e.answer_from > 0 && e.answer_from < e.tokens.len(),
            "a training example needs both a question and an answer"
        );
        ensure!(
            e.tokens.len() <= c.max_position_embeddings
                && e.tokens.iter().all(|t| (*t as usize) < c.vocab_size),
            "a training example does not fit this model"
        );
        n += e.tokens.len() - e.answer_from;
    }
    ensure!(n > 0, "the batch is empty");
    Ok(n)
}

/// Input and `x A^T` of one adapted matrix.
struct Line {
    x: Vec<f32>,
    z: Vec<f32>,
}

pub(crate) struct LayerTape {
    x: Vec<f32>,
    lines: [Line; SLOTS],
    q_raw: Vec<f32>,
    k_raw: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    middle: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
}

pub(crate) struct Pass {
    /// The first layer on the tape; those before it are not trained
    from: usize,
    tape: Vec<LayerTape>,
    last: Vec<f32>,
    /// Raw scores for each learned position. `learn` and `stay` replace them
    /// with their gradient, before averaging.
    pub(crate) scores: Vec<f32>,
    angles: Vec<(f32, f32)>,
    answer_from: usize,
}

fn rotate(m: &mut [f32], heads: usize, d: usize, angles: &[(f32, f32)], direction: f32) {
    let half = d / 2;
    for (row, angles) in m.chunks_exact_mut(heads * d).zip(angles.chunks_exact(half)) {
        for head in row.chunks_exact_mut(d) {
            let (a, b) = head.split_at_mut(half);
            for ((a, b), (cos, sin)) in a.iter_mut().zip(b).zip(angles) {
                let sin = sin * direction;
                (*a, *b) = (*a * cos - *b * sin, *b * cos + *a * sin);
            }
        }
    }
}

/// `g W`: the backward pass of multiplying by a frozen matrix.
fn matmul_back(g: &[f32], w: &Matrix) -> Vec<f32> {
    let mut out = vec![0.0; g.len() / w.rows * w.cols];
    out.par_chunks_exact_mut(w.cols)
        .zip(g.par_chunks_exact(w.rows))
        .for_each(|(out, g)| {
            for (r, g) in g.iter().enumerate() {
                if *g != 0.0 {
                    w.add_row(r, *g, out);
                }
            }
        });
    out
}

fn norm_back(g: &mut [f32], x: &[f32], weight: &[f32], eps: f32) {
    let d = weight.len();
    for (g, x) in g.chunks_exact_mut(d).zip(x.chunks_exact(d)) {
        let s = 1.0 / (x.iter().map(|v| v * v).sum::<f32>() / d as f32 + eps).sqrt();
        let pull: f32 = g
            .iter()
            .zip(weight)
            .zip(x)
            .map(|((g, w), x)| g * w * x)
            .sum();
        let pull = pull * s * s * s / d as f32;
        for ((g, w), x) in g.iter_mut().zip(weight).zip(x) {
            *g = *g * w * s - x * pull;
        }
    }
}

/// Gradient through one adapted matrix; accumulates the add-on's gradients.
fn line_back(
    g: &[f32],
    w: &Matrix,
    l: &Lora,
    line: &Line,
    scale: f32,
    into: &mut Lora,
) -> Vec<f32> {
    let rank = l.rank;
    let mut dz = vec![0.0; g.len() / w.rows * rank];
    for ((dz, g), z) in dz
        .chunks_exact_mut(rank)
        .zip(g.chunks_exact(w.rows))
        .zip(line.z.chunks_exact(rank))
    {
        for ((g, b), gb) in g
            .iter()
            .zip(l.b.chunks_exact(rank))
            .zip(into.b.chunks_exact_mut(rank))
        {
            let g = g * scale;
            for (((dz, b), gb), z) in dz.iter_mut().zip(b).zip(gb).zip(z) {
                *dz += g * b;
                *gb += g * z;
            }
        }
    }
    let mut dx = matmul_back(g, w);
    for ((dz, x), dx) in dz
        .chunks_exact(rank)
        .zip(line.x.chunks_exact(w.cols))
        .zip(dx.chunks_exact_mut(w.cols))
    {
        for ((dz, a), ga) in dz
            .iter()
            .zip(l.a.chunks_exact(w.cols))
            .zip(into.a.chunks_exact_mut(w.cols))
        {
            for (((dx, a), ga), x) in dx.iter_mut().zip(a).zip(ga).zip(x) {
                *dx += dz * a;
                *ga += dz * x;
            }
        }
    }
    dx
}

impl Pass {
    fn forward(m: &Model, adapter: &Adapter, e: &Example) -> Self {
        Self::forward_from(m, adapter, e, 0, Self::embedded(m, e))
    }

    /// What the first layer reads. The final token is only ever a target,
    /// never an input.
    fn embedded(m: &Model, e: &Example) -> Vec<f32> {
        let inputs = e.tokens[..e.tokens.len() - 1].iter();
        inputs.flat_map(|t| m.embed.row(*t as usize)).collect()
    }

    /// What layer `to` reads, if no layer before it is trained.
    pub(crate) fn before(m: &Model, untrained: &Adapter, e: &Example, to: usize) -> Vec<f32> {
        let angles = Self::angles(m, e);
        let mut x = Self::embedded(m, e);
        for i in 0..to {
            Self::layer(m, untrained, i, &mut x, &angles);
        }
        x
    }

    fn angles(m: &Model, e: &Example) -> Vec<(f32, f32)> {
        let half = m.config.head_dim / 2;
        (0..e.tokens.len() - 1)
            .flat_map(|p| {
                (0..half).map(move |i| {
                    let a = m.config.angle(p, i);
                    (a.cos() as f32, a.sin() as f32)
                })
            })
            .collect()
    }

    /// Runs the layers from `from` on; `x` is what that layer reads.
    pub(crate) fn forward_from(
        m: &Model,
        adapter: &Adapter,
        e: &Example,
        from: usize,
        mut x: Vec<f32>,
    ) -> Self {
        let angles = Self::angles(m, e);
        let tape = (from..m.layers.len())
            .map(|i| Self::layer(m, adapter, i, &mut x, &angles))
            .collect();
        // Position i predicts token i + 1.
        let last = x.split_off((e.answer_from - 1) * m.config.hidden_size);
        let mut n = last.clone();
        rms_norm(&mut n, &m.norm, m.config.rms_norm_eps);
        Self {
            from,
            tape,
            last,
            scores: matmul(&n, &m.head),
            angles,
            answer_from: e.answer_from,
        }
    }

    /// One layer, with everything its backward pass needs.
    fn layer(
        m: &Model,
        adapter: &Adapter,
        i: usize,
        x: &mut [f32],
        angles: &[(f32, f32)],
    ) -> LayerTape {
        let (c, l, lora) = (&m.config, &m.layers[i], &adapter.layers[i]);
        let (d, eps, scale) = (c.head_dim, c.rms_norm_eps, adapter.scale());
        let (heads, kv_heads) = (c.num_attention_heads, c.num_key_value_heads);
        let line = |slot: Slot, w: &Matrix, x: &[f32]| {
            let mut y = matmul(x, w);
            let z = lora[slot as usize].add_to(&mut y, x, scale);
            l.add_bias(slot, &mut y);
            (y, Line { x: x.to_vec(), z })
        };
        let start = x.to_vec();
        let mut n = x.to_vec();
        rms_norm(&mut n, &l.input_norm, eps);
        let (q_raw, lq) = line(Slot::Q, &l.q, &n);
        let (k_raw, lk) = line(Slot::K, &l.k, &n);
        let (v, lv) = line(Slot::V, &l.v, &n);
        let (mut q, mut k) = (q_raw.clone(), k_raw.clone());
        if let Some([q_norm, k_norm]) = &l.head_norms {
            rms_norm(&mut q, q_norm, eps);
            rms_norm(&mut k, k_norm, eps);
        }
        rotate(&mut q, heads, d, angles, 1.0);
        rotate(&mut k, kv_heads, d, angles, 1.0);
        let mut mixed = vec![0f32; q.len()];
        mixed
            .par_chunks_exact_mut(d)
            .enumerate()
            .for_each(|(i, out)| {
                let (w, at) = attention_weights(i, &q, &k, d, heads, kv_heads);
                for (p, w) in w.iter().enumerate() {
                    for (o, v) in out.iter_mut().zip(&v[at(p)..at(p) + d]) {
                        *o += w * v;
                    }
                }
            });
        let (o, lo) = line(Slot::O, &l.o, &mixed);
        add(x, &o);

        let middle = x.to_vec();
        let mut n = x.to_vec();
        rms_norm(&mut n, &l.post_norm, eps);
        let (gate, lg) = line(Slot::Gate, &l.gate, &n);
        let (up, lu) = line(Slot::Up, &l.up, &n);
        let joined: Vec<f32> = gate
            .iter()
            .zip(&up)
            .map(|(g, u)| g / (1.0 + (-g).exp()) * u)
            .collect();
        let (down, ld) = line(Slot::Down, &l.down, &joined);
        add(x, &down);
        LayerTape {
            x: start,
            lines: [lq, lk, lv, lo, lg, lu, ld],
            q_raw,
            k_raw,
            q,
            k,
            v,
            middle,
            gate,
            up,
        }
    }

    /// How many words, or parts of words, are looked at
    pub(crate) fn words(&self, m: &Model) -> usize {
        self.scores.len() / m.config.vocab_size
    }

    pub(crate) fn drop_faint(&mut self, below: f32) {
        for s in &mut self.scores {
            if s.abs() < below {
                *s = 0.0;
            }
        }
    }

    /// Loss of the wanted answer, summed over its tokens.
    pub(crate) fn learn(&mut self, e: &Example) -> f64 {
        let wanted = &e.tokens[e.answer_from..];
        let vocab = self.scores.len() / wanted.len();
        let mut loss = 0.0;
        for (row, want) in self.scores.chunks_exact_mut(vocab).zip(wanted) {
            let want = *want as usize;
            loss -= log_softmax(row)[want];
            softmax(row);
            row[want] -= 1.0;
        }
        loss
    }

    /// Kullback-Leibler divergence from the untrained model's predictions,
    /// summed over tokens. Unlike learning its most likely words, this has no
    /// pull at all while nothing has changed.
    pub(crate) fn stay(&mut self, before: &[f32], vocab: usize) -> f64 {
        let mut moved = 0.0;
        for (row, before) in self
            .scores
            .chunks_exact_mut(vocab)
            .zip(before.chunks_exact(vocab))
        {
            let (old, new) = (log_softmax(before), log_softmax(row));
            for ((s, old), new) in row.iter_mut().zip(old).zip(new) {
                moved += old.exp() * (old - new);
                *s = (new.exp() - old.exp()) as f32;
            }
        }
        moved
    }

    pub(crate) fn backward(
        mut self,
        m: &Model,
        adapter: &Adapter,
        weight: f32,
        grads: &mut Adapter,
    ) {
        let c = &m.config;
        let (h, d, eps) = (c.hidden_size, c.head_dim, c.rms_norm_eps);
        let (heads, kv_heads) = (c.num_attention_heads, c.num_key_value_heads);
        let scale = adapter.scale();
        for g in &mut self.scores {
            *g *= weight;
        }
        let mut tail = matmul_back(&self.scores, &m.head);
        norm_back(&mut tail, &self.last, &m.norm, eps);
        let mut g = vec![0.0; (self.answer_from - 1) * h];
        g.extend(tail);

        for (i, t) in self.tape.iter().enumerate().rev() {
            let i = i + self.from;
            let (l, lora) = (&m.layers[i], &adapter.layers[i]);
            let into = &mut grads.layers[i];
            let mut back = |slot: Slot, w: &Matrix, g: &[f32]| {
                let s = slot as usize;
                line_back(g, w, &lora[s], &t.lines[s], scale, &mut into[s])
            };
            let mut g_gate = back(Slot::Down, &l.down, &g);
            let mut g_up = g_gate.clone();
            for (((dg, du), gate), up) in g_gate.iter_mut().zip(&mut g_up).zip(&t.gate).zip(&t.up) {
                let s = 1.0 / (1.0 + (-gate).exp());
                *dg *= up * (s + gate * s * (1.0 - s));
                *du *= gate * s;
            }
            let mut n = back(Slot::Gate, &l.gate, &g_gate);
            add(&mut n, &back(Slot::Up, &l.up, &g_up));
            norm_back(&mut n, &t.middle, &l.post_norm, eps);
            add(&mut g, &n);

            let g_mixed = back(Slot::O, &l.o, &g);
            let mut g_q = vec![0.0; t.q.len()];
            let mut g_k = vec![0.0; t.k.len()];
            let mut g_v = vec![0.0; t.v.len()];
            let root = 1.0 / (d as f32).sqrt();
            for (i, gm) in g_mixed.chunks_exact(d).enumerate() {
                let (w, at) = attention_weights(i, &t.q, &t.k, d, heads, kv_heads);
                let pull: Vec<f32> = (0..w.len())
                    .map(|p| dot(gm, &t.v[at(p)..at(p) + d]))
                    .collect();
                let mean: f32 = w.iter().zip(&pull).map(|(w, p)| w * p).sum();
                let q = &t.q[i * d..(i + 1) * d];
                let gq = &mut g_q[i * d..(i + 1) * d];
                for (p, (w, pull)) in w.iter().zip(&pull).enumerate() {
                    let ds = w * (pull - mean) * root;
                    let span = at(p)..at(p) + d;
                    for (gq, k) in gq.iter_mut().zip(&t.k[span.clone()]) {
                        *gq += ds * k;
                    }
                    for (gk, q) in g_k[span.clone()].iter_mut().zip(q) {
                        *gk += ds * q;
                    }
                    for (gv, gm) in g_v[span].iter_mut().zip(gm) {
                        *gv += w * gm;
                    }
                }
            }
            rotate(&mut g_q, heads, d, &self.angles, -1.0);
            rotate(&mut g_k, kv_heads, d, &self.angles, -1.0);
            if let Some([q_norm, k_norm]) = &l.head_norms {
                norm_back(&mut g_q, &t.q_raw, q_norm, eps);
                norm_back(&mut g_k, &t.k_raw, k_norm, eps);
            }
            let mut n = back(Slot::Q, &l.q, &g_q);
            add(&mut n, &back(Slot::K, &l.k, &g_k));
            add(&mut n, &back(Slot::V, &l.v, &g_v));
            norm_back(&mut n, &t.x, &l.input_norm, eps);
            add(&mut g, &n);
        }
    }
}

/// Logarithm of each probability. Computed from raw scores, because the
/// probability itself can round to 0.
fn log_softmax(row: &[f32]) -> Vec<f64> {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let total: f64 = row.iter().map(|v| f64::from(v - top).exp()).sum();
    let rest = total.ln();
    row.iter().map(|v| f64::from(v - top) - rest).collect()
}

/// Weights of query `i` (token and head) over all earlier positions, and where
/// each position's key and value start.
fn attention_weights(
    i: usize,
    q: &[f32],
    k: &[f32],
    d: usize,
    heads: usize,
    kv_heads: usize,
) -> (Vec<f32>, impl Fn(usize) -> usize) {
    let (token, head) = (i / heads, i % heads);
    let kv = head / (heads / kv_heads);
    let at = move |p: usize| (p * kv_heads + kv) * d;
    let scale = 1.0 / (d as f32).sqrt();
    let q = &q[i * d..(i + 1) * d];
    let mut w: Vec<f32> = (0..=token)
        .map(|p| dot(q, &k[at(p)..at(p) + d]) * scale)
        .collect();
    softmax(&mut w);
    (w, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KvCache, quant::Format};
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A very small random model in the real file format.
    fn tiny(name: &str) -> (Dir, Model) {
        tiny_of(name, "qwen3", 24)
    }

    fn tiny_of(name: &str, family: &str, width: usize) -> (Dir, Model) {
        let dir = Dir(std::env::temp_dir().join(format!("ns-train-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let config = serde_json::json!({"model_type": family, "hidden_size": width,
            "intermediate_size": 64, "num_hidden_layers": 2, "num_attention_heads": 4,
            "num_key_value_heads": 2, "head_dim": 8, "vocab_size": 50,
            "max_position_embeddings": 64, "rms_norm_eps": 1e-6, "rope_theta": 10000.0,
            "tie_word_embeddings": true});
        std::fs::write(dir.0.join("config.json"), config.to_string()).unwrap();
        let mut shapes = vec![
            ("model.embed_tokens.weight".to_string(), vec![50, width]),
            ("model.norm.weight".to_string(), vec![width]),
        ];
        for i in 0..2 {
            let mut add = |n: &str, s| shapes.push((format!("model.layers.{i}.{n}"), s));
            for (n, s) in [
                ("input_layernorm", vec![width]),
                ("post_attention_layernorm", vec![width]),
                ("self_attn.q_proj", vec![32, width]),
                ("self_attn.k_proj", vec![16, width]),
                ("self_attn.v_proj", vec![16, width]),
                ("self_attn.o_proj", vec![width, 32]),
                ("mlp.gate_proj", vec![64, width]),
                ("mlp.up_proj", vec![64, width]),
                ("mlp.down_proj", vec![width, 64]),
            ] {
                add(&format!("{n}.weight"), s);
            }
            if family == "qwen3" {
                add("self_attn.q_norm.weight", vec![8]);
                add("self_attn.k_norm.weight", vec![8]);
            }
            if family == "qwen2" {
                add("self_attn.q_proj.bias", vec![32]);
                add("self_attn.k_proj.bias", vec![16]);
                add("self_attn.v_proj.bias", vec![16]);
            }
        }
        let mut header = serde_json::Map::new();
        let mut data = Vec::new();
        let mut state = 12345u32;
        for (name, shape) in shapes {
            let at = data.len();
            for _ in 0..shape.iter().product::<usize>() {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let r = (state >> 8) as f32 / (1 << 23) as f32 - 1.0;
                let v = if shape.len() == 1 {
                    1.0 + 0.3 * r
                } else {
                    0.4 * r
                };
                data.extend(((v.to_bits() >> 16) as u16).to_le_bytes());
            }
            header.insert(name, serde_json::json!({"dtype": "BF16", "shape": shape, "data_offsets": [at, data.len()]}));
        }
        let header = serde_json::to_vec(&header).unwrap();
        let mut file = (header.len() as u64).to_le_bytes().to_vec();
        file.extend(header);
        file.extend(data);
        std::fs::write(dir.0.join("model.safetensors"), file).unwrap();
        let model = Model::load(&dir.0).unwrap();
        (dir, model)
    }

    fn batch() -> Vec<Example> {
        vec![
            Example {
                tokens: vec![3, 17, 42, 8, 25, 11, 30],
                answer_from: 3,
            },
            Example {
                tokens: vec![5, 6, 7, 49],
                answer_from: 2,
            },
        ]
    }

    fn ordinary() -> Vec<Example> {
        vec![Example {
            tokens: vec![2, 9, 33, 14, 21, 40],
            answer_from: 2,
        }]
    }

    #[test]
    fn last_layers_get_the_same_slope_from_the_kept_start() {
        let (_dir, m) = tiny("tail-slope");
        let mut a = Adapter::new(&m.config, settings().shape, 5).unwrap();
        // The last layer already learned something; the first did not.
        for l in &mut a.layers[1] {
            for (i, v) in l.b.iter_mut().enumerate() {
                *v = (i % 7) as f32 * 0.01 - 0.03;
            }
        }
        let e = &batch()[0];
        let whole = gradients(&m, &a, std::slice::from_ref(e), &[]).unwrap();
        let x = Pass::before(&m, &a.zeros_like(), e, 1);
        let mut pass = Pass::forward_from(&m, &a, e, 1, x);
        let count = pass.words(&m);
        pass.learn(e);
        let mut grads = a.zeros_like();
        pass.backward(&m, &a, 1.0 / count as f32, &mut grads);
        for (one, two) in whole.grads.layers[1].iter().zip(&grads.layers[1]) {
            assert_eq!(one, two);
        }
        assert!(
            grads.layers[0]
                .iter()
                .all(|l| l.b.iter().all(|v| *v == 0.0))
        );
    }

    #[test]
    fn lessons_learned_together_become_less_surprising() {
        let (_dir, m) = tiny("tail-all");
        let mut t = crate::tail::Tail::new(&m, 1, settings(), None).unwrap();
        assert!(t.step_all(&m).is_err());
        for e in batch() {
            t.add_lesson(&m, e).unwrap();
        }
        let surprise = |t: &crate::tail::Tail| -> Vec<f32> {
            let all = batch().into_iter();
            all.map(|e| t.surprise(&m, e).unwrap()).collect()
        };
        let start = surprise(&t);
        for _ in 0..200 {
            t.step_all(&m).unwrap();
        }
        for (a, b) in start.iter().zip(surprise(&t)) {
            assert!(b < a * 0.5, "{a} -> {b}");
        }
    }

    #[test]
    fn the_last_layer_alone_learns_a_lesson() {
        let (_dir, m) = tiny("tail-learn");
        let run = |keep: bool| {
            let mut t = crate::tail::Tail::new(&m, 1, settings(), None).unwrap();
            assert!(t.step(&m).is_err());
            for e in batch() {
                t.add_lesson(&m, e).unwrap();
            }
            if keep {
                t.add_ordinary(&m, ordinary().remove(0)).unwrap();
            }
            assert!(!t.knows_all(&m, 1e9));
            for _ in 0..200 {
                t.step(&m).unwrap();
            }
            t.finish()
        };
        let known = run(true);
        let start = losses(&m, &known.zeros_like(), &batch()).unwrap();
        let end = losses(&m, &known, &batch()).unwrap();
        for (a, b) in start.iter().zip(&end) {
            assert!(*b < a * 0.5, "{start:?} -> {end:?}");
        }
        let drift = |a: &Adapter| gradients(&m, a, &batch(), &ordinary()).unwrap().drift;
        assert!(drift(&known) < drift(&run(false)));
        // An add-on of the whole model cannot go on with the last layer.
        let mut other = known.clone();
        other.layers[0][0].b[0] = 1.0;
        assert!(crate::tail::Tail::new(&m, 1, settings(), Some(known)).is_ok());
        assert!(crate::tail::Tail::new(&m, 1, settings(), Some(other)).is_err());
    }

    #[test]
    fn rehearsal_holds_ordinary_answers_in_place() {
        let drift = |keep: &[Example]| {
            let (_dir, m) = tiny(&format!("rehearse-{}", keep.len()));
            let mut t = Trainer::new(m, settings()).unwrap();
            let start = gradients(&t.model, t.adapter(), &batch(), &ordinary()).unwrap();
            assert!(start.drift.abs() < 1e-6, "{}", start.drift);
            let alone = gradients(&t.model, t.adapter(), &batch(), &[]).unwrap();
            // Nothing has changed yet, so there is nothing to pull back.
            assert!(mismatch(&alone.grads, &start.grads) < 1e-3);
            for _ in 0..150 {
                t.step(&batch(), keep).unwrap();
            }
            let learned = t.losses(&batch()).unwrap();
            let end = gradients(&t.model, t.adapter(), &batch(), &ordinary()).unwrap();
            (learned, end.drift)
        };
        let (_, without) = drift(&[]);
        let (learned, with) = drift(&ordinary());
        println!("moved {without} without rehearsal, {with} with it; lessons {learned:?}");
        assert!(with < without / 5.0, "{without} -> {with}");
        assert!(learned.iter().all(|l| *l < 0.6), "{learned:?}");
    }

    /// The final normalisation fixes the length of the output vector, which
    /// limits how certain so small a model can be. Finds the best vector for
    /// each target directly, without using the trainer.
    fn lowest_possible(m: &Model, targets: &[usize]) -> f32 {
        let (h, vocab) = (m.config.hidden_size, m.config.vocab_size);
        let words: Vec<Vec<f32>> = (0..vocab)
            .map(|i| {
                m.head
                    .row(i)
                    .iter()
                    .zip(&m.norm)
                    .map(|(e, w)| e * w)
                    .collect()
            })
            .collect();
        let one = |target: usize| {
            let mut u = words[target].clone();
            let mut loss = 0.0;
            for _ in 0..3000 {
                let length = dot(&u, &u).sqrt() / (h as f32).sqrt();
                u.iter_mut().for_each(|v| *v /= length);
                let mut p: Vec<f32> = words.iter().map(|w| dot(w, &u)).collect();
                softmax(&mut p);
                loss = -p[target].ln();
                p[target] -= 1.0;
                for (p, w) in p.iter().zip(&words) {
                    u.iter_mut().zip(w).for_each(|(u, w)| *u -= 0.5 * p * w);
                }
            }
            loss
        };
        targets.iter().map(|t| one(*t)).sum::<f32>() / targets.len() as f32
    }

    fn settings() -> Settings {
        Settings {
            shape: Shape {
                rank: 3,
                alpha: 6.0,
            },
            seed: 1,
            learning_rate: 0.01,
            weight_decay: 0.0,
            max_grad_norm: 1.0,
            inputs: "test".into(),
        }
    }

    /// Every one of the 28 trained matrices, against a directly measured slope.
    #[test]
    fn schedule_visits_everything_once_per_pass() {
        let all = schedule(10, 4, 3, 7);
        assert_eq!(all.len(), 9);
        for pass in all.chunks(3) {
            let mut seen = pass.concat();
            seen.sort();
            assert_eq!(seen, (0..10).collect::<Vec<_>>());
        }
        assert_ne!(all[..3], all[3..6]);
        assert_eq!(all, schedule(10, 4, 3, 7));
        assert_ne!(all, schedule(10, 4, 3, 8));
    }

    #[test]
    fn gradients_match_measured_slopes() {
        for family in ["qwen3", "qwen2", "llama"] {
            slopes(&tiny_of(&format!("slopes-{family}"), family, 24).1);
        }
        let (dir, _) = tiny_of("slopes-small", "qwen3", 32);
        for format in [Format::Eight, Format::Four] {
            let copy = small_copy(&dir, &format!("{format:?}"), format);
            slopes(&Model::load(&copy.0).unwrap());
        }
    }

    fn slopes(m: &Model) {
        let mut a = Adapter::new(&m.config, settings().shape, 9).unwrap();
        // B starts at zero, which would hide mistakes in A's gradient.
        let mut k = 0;
        for l in a.layers.iter_mut().flatten() {
            for v in &mut l.b {
                k += 1;
                *v = 0.1 * ((k * 37 % 19) as f32 / 9.0 - 1.0);
            }
        }
        let grads = gradients(m, &a, &batch(), &ordinary()).unwrap().grads;
        let exact = grads.parts();
        for (part, slope_here) in exact.iter().enumerate() {
            // Step along the gradient itself: the largest, least noisy signal.
            let size = slope_here.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!(size > 1e-5, "matrix {part} gets no gradient");
            let at = |h: f32| {
                let mut moved = a.clone();
                for (w, g) in moved.parts_mut()[part].iter_mut().zip(*slope_here) {
                    *w += h * g / size;
                }
                let s = gradients(m, &moved, &batch(), &ordinary()).unwrap();
                f64::from(s.loss) + f64::from(s.drift)
            };
            let h = 0.01;
            let slope = ((at(h) - at(-h)) / f64::from(2.0 * h)) as f32;
            assert!(
                (slope - size).abs() < 0.02 * size + 2e-4,
                "matrix {part}: measured {slope}, computed {size}"
            );
        }
    }

    #[test]
    fn learns_saves_and_changes_real_answers() {
        let (dir, m) = tiny("learns");
        let base = m.embed.bytes().to_vec();
        let mut t = Trainer::new(m, settings()).unwrap();
        let first = t.step(&batch(), &[]).unwrap().loss;
        for _ in 0..150 {
            t.step(&batch(), &[]).unwrap();
        }
        let last = gradients(&t.model, t.adapter(), &batch(), &[])
            .unwrap()
            .loss;
        let best = lowest_possible(&t.model, &[8, 25, 11, 30, 7, 49]);
        assert!(first > 4.0 && best < 0.5);
        assert!((last - best).abs() < 1e-3, "{first} -> {last}, best {best}");
        assert_eq!(base, t.model.embed.bytes(), "base weights changed");

        let file = dir.0.join("adapter.safetensors");
        t.adapter().save(&file).unwrap();
        let mut fresh = Model::load(&dir.0).unwrap();
        let next = |m: &Model| {
            let mut cache = KvCache::new(&m.config, 16).unwrap();
            let v = m.forward(&[3, 17, 42], &mut cache).unwrap();
            (0..v.len()).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap()
        };
        assert_ne!(next(&fresh), 8);
        fresh.adapter = Some(Adapter::load(&file, &fresh.config).unwrap());
        assert_eq!(next(&fresh), 8);
        // Undo: removing the add-on restores the original model.
        fresh.adapter = None;
        assert_ne!(next(&fresh), 8);
    }

    #[test]
    fn resuming_gives_the_same_result_as_never_stopping() {
        let (dir, m) = tiny("resume");
        let mut whole = Trainer::new(m, settings()).unwrap();
        let file = dir.0.join("run.safetensors");
        for i in 0..10 {
            if i == 4 {
                whole.save(&file).unwrap();
            }
            whole.step(&batch(), &[]).unwrap();
        }
        let load = || Model::load(&dir.0).unwrap();
        let mut resumed = Trainer::resume(load(), settings(), &file).unwrap();
        for _ in 4..10 {
            resumed.step(&batch(), &[]).unwrap();
        }
        assert_eq!(whole.adapter(), resumed.adapter());

        let other = Settings {
            inputs: "other data".into(),
            ..settings()
        };
        assert!(Trainer::resume(load(), other, &file).is_err());
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() - 5]).unwrap();
        assert!(Trainer::resume(load(), settings(), &file).is_err());
    }

    #[test]
    fn unstable_or_invalid_training_stops() {
        let (_dir, m) = tiny("unstable");
        let mut t = Trainer::new(m, settings()).unwrap();
        for bad in [
            Example {
                tokens: vec![1, 2],
                answer_from: 0,
            },
            Example {
                tokens: vec![1, 2],
                answer_from: 2,
            },
            Example {
                tokens: vec![1, 999],
                answer_from: 1,
            },
        ] {
            assert!(t.step(&[bad], &[]).is_err());
        }
        assert!(t.step(&[], &[]).is_err());
        t.model.adapter.as_mut().unwrap().layers[0][0].b[0] = f32::NAN;
        let before = t.adapter().layers[1][3].clone();
        assert!(t.step(&batch(), &[]).is_err());
        assert_eq!(before, t.adapter().layers[1][3]);
        assert_eq!(t.step, 0);
    }

    /// Largest difference relative to the size of each trained matrix's gradient.
    fn mismatch(a: &Adapter, b: &Adapter) -> f32 {
        let size = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>().sqrt();
        a.parts()
            .iter()
            .zip(b.parts())
            .map(|(a, b)| {
                let off: Vec<f32> = a.iter().zip(b).map(|(a, b)| a - b).collect();
                size(&off) / size(a)
            })
            .fold(0.0, f32::max)
    }

    /// The same tiny model with fewer bits, in a folder of its own.
    fn small_copy(dir: &Dir, name: &str, format: Format) -> Dir {
        let to = Dir(dir.0.join(name));
        std::fs::create_dir_all(&to.0).unwrap();
        std::fs::copy(dir.0.join("config.json"), to.0.join("config.json")).unwrap();
        crate::tensors::shrink(&dir.0, format, &to.0.join("model.safetensors")).unwrap();
        to
    }

    #[test]
    fn small_copies_answer_like_the_original() {
        let (dir, m) = tiny_of("small", "qwen2", 32);
        let last = |m: &Model| {
            m.forward(&[3, 17, 42], &mut KvCache::new(&m.config, 16).unwrap())
                .unwrap()
        };
        let exact = last(&m);
        let spread = exact.iter().fold(0f32, |a, v| a.max(v.abs()));
        for (format, limit) in [(Format::Eight, 0.02), (Format::Four, 0.3)] {
            let copy = small_copy(&dir, &format!("{format:?}"), format);
            let small = Model::load(&copy.0).unwrap();
            assert_eq!(small.layers[0].q.format, format);
            assert_eq!(small.embed.format, Format::Eight);
            let off = exact.iter().zip(last(&small)).map(|(a, b)| (a - b).abs());
            let off = off.fold(0f32, f32::max) / spread;
            assert!(off > 0.0 && off < limit, "{format:?} is off by {off}");
            // Rounding twice would lose more than asked for.
            assert!(small.layers[0].q.rewrite(Format::Full, None).is_err());
        }
    }

    #[test]
    fn merged_weights_act_like_the_add_on() {
        let (_dir, m) = tiny("merge");
        let mut t = Trainer::new(m, settings()).unwrap();
        for _ in 0..5 {
            t.step(&batch(), &[]).unwrap();
        }
        let (w, l) = (&t.model.layers[1].down, &t.adapter().layers[1][6]);
        let raw = w
            .rewrite(Format::Full, Some((l, t.adapter().scale())))
            .unwrap();
        let x: Vec<f32> = (0..w.cols).map(|i| (i as f32).sin()).collect();
        let mut want = matmul(&x, w);
        let before = want.clone();
        l.add_to(&mut want, &x, t.adapter().scale());
        let (mut off, mut moved) = (0f32, 0f32);
        for (row, (want, before)) in raw.chunks_exact(2 * w.cols).zip(want.iter().zip(before)) {
            let bits = |b: &[u8]| f32::from_bits(u32::from(u16::from_le_bytes([b[0], b[1]])) << 16);
            let got: f32 = row.chunks_exact(2).zip(&x).map(|(b, x)| bits(b) * x).sum();
            off = off.max((got - want).abs());
            moved = moved.max((want - before).abs());
        }
        println!("moved by {moved}, off by {off}");
        assert!(moved > 0.01 && off < moved / 10.0);
    }

    #[test]
    #[ignore = "needs a graphics card"]
    fn gpu_runs_small_copies_like_the_cpu() {
        for family in ["qwen3", "qwen2", "llama"] {
            let (dir, _) = tiny_of(&format!("gpu-small-{family}"), family, 32);
            for format in [Format::Eight, Format::Four] {
                let copy = small_copy(&dir, &format!("{format:?}"), format);
                let cpu = Model::load(&copy.0).unwrap();
                let mut gpu = crate::gpu::GpuModel::load(&copy.0, 32, None).unwrap();
                let mut cache = KvCache::new(&cpu.config, 32).unwrap();
                for tokens in [&[3u32, 17, 42][..], &[8], &[25]] {
                    let a = cpu.forward(tokens, &mut cache).unwrap();
                    let b = gpu.forward(tokens).unwrap();
                    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3));
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a graphics card"]
    fn gpu_answers_again_after_being_too_late() {
        let (dir, _) = tiny_of("gpu-late", "qwen3", 32);
        let mut gpu = crate::gpu::GpuModel::load(&dir.0, 32, None).unwrap();
        let want = gpu.forward(&[3, 17, 42]).unwrap();
        gpu.hurry(true);
        let late = (0..50).filter(|_| {
            gpu.reset();
            gpu.forward(&[3, 17, 42]).is_err()
        });
        assert!(late.count() > 0, "the card was never too late");
        gpu.hurry(false);
        gpu.reset();
        assert_eq!(gpu.forward(&[3, 17, 42]).unwrap(), want);
    }

    #[test]
    #[ignore = "needs a graphics card"]
    fn gpu_training_matches_cpu() {
        for family in ["qwen3", "qwen2", "llama"] {
            gpu_training(tiny_of(&format!("gpu-{family}"), family, 24));
            let (dir, _) = tiny_of(&format!("gpu-bits-{family}"), family, 32);
            for format in [Format::Eight, Format::Four] {
                let copy = small_copy(&dir, &format!("{format:?}"), format);
                let m = Model::load(&copy.0).unwrap();
                gpu_training((copy, m));
            }
        }
    }

    fn gpu_training((dir, m): (Dir, Model)) {
        let mut t = Trainer::new(m, settings()).unwrap();
        t.use_gpu(48).unwrap();
        // Long enough to need several scoring slices and attention lanes.
        let mut b = batch();
        b.push(Example {
            tokens: (0..45).map(|i| i * 7 % 50).collect(),
            answer_from: 4,
        });
        t.step(&b, &b[1..]).unwrap(); // moves B away from zero
        let cpu = gradients(&t.model, t.adapter(), &b, &b[1..]).unwrap();
        let gpu = t.gpu.as_ref().unwrap();
        let got = gpu.gradients(&t.model, t.adapter(), &b, &b[1..]).unwrap();
        println!(
            "loss {} {}, drift {} {}, mismatch {}",
            cpu.loss,
            got.loss,
            cpu.drift,
            got.drift,
            mismatch(&cpu.grads, &got.grads)
        );
        assert!((cpu.loss - got.loss).abs() < 1e-4);
        assert!(cpu.drift > 1e-4 && (cpu.drift - got.drift).abs() < 1e-4);
        let each = losses(&t.model, t.adapter(), &b).unwrap();
        for (a, b) in each.iter().zip(t.losses(&b).unwrap()) {
            assert!((a - b).abs() < 1e-4);
        }
        assert!(mismatch(&cpu.grads, &got.grads) < 1e-3);
        assert!(
            gpu.gradients(
                &t.model,
                t.adapter(),
                &[Example {
                    tokens: vec![1; 49],
                    answer_from: 1
                }],
                &[]
            )
            .is_err()
        );

        // The trained add-on must act the same in both inference engines.
        let mut fast = crate::gpu::GpuModel::load(&dir.0, 32, Some(t.adapter())).unwrap();
        let mut cache = KvCache::new(&t.model.config, 32).unwrap();
        for tokens in [&[3u32, 17, 42][..], &[8], &[25]] {
            let a = t.model.forward(tokens, &mut cache).unwrap();
            let b = fast.forward(tokens).unwrap();
            assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3));
        }
    }
}

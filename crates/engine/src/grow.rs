//! Trains a small model from nothing: every weight, not an add-on. The result
//! has the Llama layout, so the engine, the GGUF export and the web page run it
//! without changes.

use crate::{
    model::{dot, softmax},
    tensors::{load_f32, save_f32},
    train::schedule,
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Write, ops::Range, path::Path};

const THETA: f64 = 10_000.0;
const EPS: f32 = 1e-5;

/// Sizes of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub vocab: usize,
    pub hidden: usize,
    pub layers: usize,
    pub heads: usize,
    pub kv_heads: usize,
    pub head_dim: usize,
    pub ff: usize,
    pub context: usize,
}

/// How the weights change, and from what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub shape: Shape,
    pub seed: u64,
    /// Highest learning rate, reached after `warmup` steps
    pub learning_rate: f32,
    pub warmup: u64,
    /// The learning rate falls to a tenth of its peak by this step.
    pub steps: u64,
    pub weight_decay: f32,
    pub batch: usize,
    /// Digest of the training data and tokenizer
    pub inputs: String,
}

/// What one weight starts as.
#[derive(Clone, Copy)]
enum Start {
    Ones,
    Random(f32),
}

struct Part {
    name: String,
    dims: Vec<usize>,
    at: Range<usize>,
    start: Start,
}

#[derive(Clone)]
struct LayerAt {
    in_norm: Range<usize>,
    q: Range<usize>,
    k: Range<usize>,
    v: Range<usize>,
    o: Range<usize>,
    post_norm: Range<usize>,
    gate: Range<usize>,
    up: Range<usize>,
    down: Range<usize>,
}

/// Where each weight sits in one long list of numbers.
struct Map {
    parts: Vec<Part>,
    embed: Range<usize>,
    norm: Range<usize>,
    layers: Vec<LayerAt>,
    total: usize,
}

impl Shape {
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.heads > 0
                && self.kv_heads > 0
                && self.heads.is_multiple_of(self.kv_heads)
                && self.head_dim.is_multiple_of(2)
                && self.layers > 0
                && self.context > 1
                && [self.hidden, self.ff, self.heads * self.head_dim]
                    .iter()
                    .all(|v| v.is_multiple_of(32)),
            "these model sizes do not fit together"
        );
        Ok(())
    }

    fn map(&self) -> Map {
        let mut parts = Vec::new();
        let mut total = 0;
        let mut add = |name: String, dims: Vec<usize>, start| {
            let at = total..total + dims.iter().product::<usize>();
            total = at.end;
            parts.push(Part {
                name,
                dims,
                at: at.clone(),
                start,
            });
            at
        };
        let (h, q, kv) = (
            self.hidden,
            self.heads * self.head_dim,
            self.kv_heads * self.head_dim,
        );
        let spread = 0.02;
        // Residual branches get smaller starts, so the sum stays near its size.
        let out = spread / (2.0 * self.layers as f32).sqrt();
        let embed = add(
            "model.embed_tokens.weight".into(),
            vec![self.vocab, h],
            Start::Random(spread),
        );
        let layers = (0..self.layers)
            .map(|i| {
                let mut put =
                    |n: &str, dims, start| add(format!("model.layers.{i}.{n}.weight"), dims, start);
                LayerAt {
                    in_norm: put("input_layernorm", vec![h], Start::Ones),
                    q: put("self_attn.q_proj", vec![q, h], Start::Random(spread)),
                    k: put("self_attn.k_proj", vec![kv, h], Start::Random(spread)),
                    v: put("self_attn.v_proj", vec![kv, h], Start::Random(spread)),
                    o: put("self_attn.o_proj", vec![h, q], Start::Random(out)),
                    post_norm: put("post_attention_layernorm", vec![h], Start::Ones),
                    gate: put("mlp.gate_proj", vec![self.ff, h], Start::Random(spread)),
                    up: put("mlp.up_proj", vec![self.ff, h], Start::Random(spread)),
                    down: put("mlp.down_proj", vec![h, self.ff], Start::Random(out)),
                }
            })
            .collect();
        let norm = add("model.norm.weight".into(), vec![h], Start::Ones);
        Map {
            parts,
            embed,
            norm,
            layers,
            total,
        }
    }

    /// Number of weights.
    pub fn size(&self) -> usize {
        self.map().total
    }

    /// The model's `config.json`.
    pub fn config(&self, end: u32) -> serde_json::Value {
        serde_json::json!({
            "architectures": ["LlamaForCausalLM"], "model_type": "llama",
            "hidden_size": self.hidden, "intermediate_size": self.ff,
            "num_hidden_layers": self.layers, "num_attention_heads": self.heads,
            "num_key_value_heads": self.kv_heads, "head_dim": self.head_dim,
            "vocab_size": self.vocab, "max_position_embeddings": self.context,
            "rms_norm_eps": EPS, "rope_theta": THETA, "tie_word_embeddings": true,
            "hidden_act": "silu", "attention_bias": false, "mlp_bias": false,
            "bos_token_id": end, "eos_token_id": end, "torch_dtype": "bfloat16"
        })
    }
}

/// One stretch of text to learn from: `tokens[i + 1]` is predicted from
/// `tokens[..=i]`, and counts with `weights[i]`.
#[derive(Clone, Debug)]
pub struct Piece {
    pub tokens: Vec<u32>,
    pub weights: Vec<f32>,
}

/// Put examples one after the other into pieces of at most `context` tokens.
/// Only the tokens from `answer_from` on are learned. An example that does
/// not fit alone is left out.
pub fn pack(examples: &[crate::train::Example], context: usize) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut now = Piece {
        tokens: Vec::new(),
        weights: Vec::new(),
    };
    for e in examples.iter().filter(|e| e.tokens.len() <= context) {
        if now.tokens.len() + e.tokens.len() > context {
            out.push(std::mem::replace(
                &mut now,
                Piece {
                    tokens: Vec::new(),
                    weights: Vec::new(),
                },
            ));
        }
        // The first token of an example is predicted from the previous one,
        // which belongs to another example: not learned.
        if !now.tokens.is_empty() {
            now.weights.push(0.0);
        }
        let first = now.tokens.len();
        now.tokens.extend(&e.tokens);
        for i in 1..e.tokens.len() {
            now.weights.push(if i >= e.answer_from { 1.0 } else { 0.0 });
        }
        debug_assert_eq!(now.weights.len(), now.tokens.len() - 1, "{first}");
    }
    if now.tokens.len() > 1 {
        out.push(now);
    }
    out
}

fn axpy(y: &mut [f32], a: f32, x: &[f32]) {
    for (y, x) in y.iter_mut().zip(x) {
        *y += a * x;
    }
}

/// `x W^T` for rows of `x`.
fn mm(x: &[f32], w: &[f32], cols: usize) -> Vec<f32> {
    let rows = w.len() / cols;
    let mut y = vec![0.0; x.len() / cols * rows];
    for (y, x) in y.chunks_exact_mut(rows).zip(x.chunks_exact(cols)) {
        for (y, w) in y.iter_mut().zip(w.chunks_exact(cols)) {
            *y = dot(x, w);
        }
    }
    y
}

/// Backward pass of `mm`: returns d x and adds d W.
fn mm_back(dy: &[f32], x: &[f32], w: &[f32], cols: usize, dw: &mut [f32]) -> Vec<f32> {
    let rows = w.len() / cols;
    let mut dx = vec![0.0; x.len()];
    for ((dy, x), dx) in dy
        .chunks_exact(rows)
        .zip(x.chunks_exact(cols))
        .zip(dx.chunks_exact_mut(cols))
    {
        for ((g, w), dw) in dy
            .iter()
            .zip(w.chunks_exact(cols))
            .zip(dw.chunks_exact_mut(cols))
        {
            if *g != 0.0 {
                axpy(dx, *g, w);
                axpy(dw, *g, x);
            }
        }
    }
    dx
}

/// RMS norm; returns the scale of each row.
fn norm(x: &[f32], w: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let d = w.len();
    let mut out = vec![0.0; x.len()];
    let mut scales = Vec::with_capacity(x.len() / d);
    for (o, x) in out.chunks_exact_mut(d).zip(x.chunks_exact(d)) {
        let s = 1.0 / (dot(x, x) / d as f32 + EPS).sqrt();
        for ((o, x), w) in o.iter_mut().zip(x).zip(w) {
            *o = x * s * w;
        }
        scales.push(s);
    }
    (out, scales)
}

fn norm_back(dy: &[f32], x: &[f32], w: &[f32], scales: &[f32], dw: &mut [f32]) -> Vec<f32> {
    let d = w.len();
    let mut dx = vec![0.0; x.len()];
    for (((dy, x), dx), s) in dy
        .chunks_exact(d)
        .zip(x.chunks_exact(d))
        .zip(dx.chunks_exact_mut(d))
        .zip(scales)
    {
        let mut pull = 0.0;
        for i in 0..d {
            dw[i] += dy[i] * x[i] * s;
            pull += dy[i] * w[i] * x[i];
        }
        let pull = pull * s * s * s / d as f32;
        for i in 0..d {
            dx[i] = dy[i] * w[i] * s - x[i] * pull;
        }
    }
    dx
}

fn angles(n: usize, d: usize) -> Vec<(f32, f32)> {
    let half = d / 2;
    (0..n)
        .flat_map(|p| {
            (0..half).map(move |i| {
                let a = p as f64 / THETA.powf(i as f64 / half as f64);
                (a.cos() as f32, a.sin() as f32)
            })
        })
        .collect()
}

/// Rotary positions; `direction` -1 undoes them, which is also their gradient.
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

struct Tape {
    x: Vec<f32>,
    s1: Vec<f32>,
    n1: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    /// Attention weights, one square per head
    p: Vec<f32>,
    mixed: Vec<f32>,
    middle: Vec<f32>,
    s2: Vec<f32>,
    n2: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    joined: Vec<f32>,
}

/// The whole model's weights, in one list.
pub struct Weights<'a> {
    shape: Shape,
    map: &'a Map,
    w: &'a [f32],
}

impl Weights<'_> {
    fn get(&self, r: &Range<usize>) -> &[f32] {
        &self.w[r.clone()]
    }

    /// Scores of the next token after every position of `tokens`.
    fn hidden(&self, tokens: &[u32]) -> (Vec<Tape>, Vec<f32>, Vec<(f32, f32)>) {
        let s = &self.shape;
        let (h, d, heads, kv) = (s.hidden, s.head_dim, s.heads, s.kv_heads);
        let n = tokens.len();
        let angles = angles(n, d);
        let e = self.get(&self.map.embed);
        let mut x: Vec<f32> = tokens
            .iter()
            .flat_map(|t| &e[*t as usize * h..(*t as usize + 1) * h])
            .copied()
            .collect();
        let scale = 1.0 / (d as f32).sqrt();
        let mut tapes = Vec::with_capacity(s.layers);
        for l in &self.map.layers {
            let (n1, s1) = norm(&x, self.get(&l.in_norm));
            let mut q = mm(&n1, self.get(&l.q), h);
            let mut k = mm(&n1, self.get(&l.k), h);
            let v = mm(&n1, self.get(&l.v), h);
            rotate(&mut q, heads, d, &angles, 1.0);
            rotate(&mut k, kv, d, &angles, 1.0);
            let mut p = vec![0.0; heads * n * n];
            let mut mixed = vec![0.0; n * heads * d];
            for head in 0..heads {
                let g = head / (heads / kv);
                for i in 0..n {
                    let qi = &q[(i * heads + head) * d..][..d];
                    let row = &mut p[(head * n + i) * n..][..=i];
                    for (j, w) in row.iter_mut().enumerate() {
                        *w = dot(qi, &k[(j * kv + g) * d..][..d]) * scale;
                    }
                    softmax(row);
                    let out = &mut mixed[(i * heads + head) * d..][..d];
                    for (j, w) in row.iter().enumerate() {
                        axpy(out, *w, &v[(j * kv + g) * d..][..d]);
                    }
                }
            }
            let mut middle = x.clone();
            for (m, o) in middle.iter_mut().zip(mm(&mixed, self.get(&l.o), heads * d)) {
                *m += o;
            }
            let (n2, s2) = norm(&middle, self.get(&l.post_norm));
            let gate = mm(&n2, self.get(&l.gate), h);
            let up = mm(&n2, self.get(&l.up), h);
            let joined: Vec<f32> = gate
                .iter()
                .zip(&up)
                .map(|(g, u)| g / (1.0 + (-g).exp()) * u)
                .collect();
            let mut next = middle.clone();
            for (m, o) in next.iter_mut().zip(mm(&joined, self.get(&l.down), s.ff)) {
                *m += o;
            }
            tapes.push(Tape {
                x: std::mem::replace(&mut x, next),
                s1,
                n1,
                q,
                k,
                v,
                p,
                mixed,
                middle,
                s2,
                n2,
                gate,
                up,
                joined,
            });
        }
        (tapes, x, angles)
    }

    /// Scores for the token after the last one, as the engine computes them.
    pub fn last_scores(&self, tokens: &[u32]) -> Vec<f32> {
        let (_, x, _) = self.hidden(tokens);
        let h = self.shape.hidden;
        let (last, _) = norm(&x[x.len() - h..], self.get(&self.map.norm));
        mm(&last, self.get(&self.map.embed), h)
    }

    /// Summed loss of a piece; adds `scale` times its gradient to `grads`.
    fn learn(&self, piece: &Piece, scale: f32, grads: &mut [f32]) -> f64 {
        let s = &self.shape;
        let (h, d, heads, kv) = (s.hidden, s.head_dim, s.heads, s.kv_heads);
        let inputs = &piece.tokens[..piece.tokens.len() - 1];
        let n = inputs.len();
        let (tapes, x, angles) = self.hidden(inputs);
        let final_norm = self.get(&self.map.norm);
        let (normed, scales) = norm(&x, final_norm);
        let e = self.get(&self.map.embed);
        let mut d_normed = vec![0.0; n * h];
        let mut loss = 0.0;
        let mut d_embed = vec![0.0; e.len()];
        for t in 0..n {
            let weight = piece.weights[t];
            if weight == 0.0 {
                continue;
            }
            let hn = &normed[t * h..][..h];
            let mut row = mm(hn, e, h);
            let want = piece.tokens[t + 1] as usize;
            let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let total: f64 = row.iter().map(|v| f64::from(v - top).exp()).sum();
            loss += f64::from(weight) * (total.ln() - f64::from(row[want] - top));
            softmax(&mut row);
            row[want] -= 1.0;
            let dn = &mut d_normed[t * h..][..h];
            for (v, g) in row.iter().enumerate() {
                let g = g * weight * scale;
                axpy(dn, g, &e[v * h..][..h]);
                axpy(&mut d_embed[v * h..][..h], g, hn);
            }
        }
        let mut g = {
            let dw = &mut grads[self.map.norm.clone()];
            norm_back(&d_normed, &x, final_norm, &scales, dw)
        };
        let root = 1.0 / (d as f32).sqrt();
        for (l, t) in self.map.layers.iter().zip(&tapes).rev() {
            let mut d_joined_w = vec![0.0; l.down.len()];
            let mut d_joined = mm_back(&g, &t.joined, self.get(&l.down), s.ff, &mut d_joined_w);
            add_into(grads, &l.down, &d_joined_w);
            let mut d_up = d_joined.clone();
            for (((dg, du), gate), up) in d_joined.iter_mut().zip(&mut d_up).zip(&t.gate).zip(&t.up)
            {
                let sig = 1.0 / (1.0 + (-gate).exp());
                *dg *= up * (sig + gate * sig * (1.0 - sig));
                *du *= gate * sig;
            }
            let mut buf = vec![0.0; l.gate.len()];
            let mut dn2 = mm_back(&d_joined, &t.n2, self.get(&l.gate), h, &mut buf);
            add_into(grads, &l.gate, &buf);
            buf.fill(0.0);
            for (a, b) in dn2
                .iter_mut()
                .zip(mm_back(&d_up, &t.n2, self.get(&l.up), h, &mut buf))
            {
                *a += b;
            }
            add_into(grads, &l.up, &buf);
            let back = norm_back(
                &dn2,
                &t.middle,
                self.get(&l.post_norm),
                &t.s2,
                &mut grads[l.post_norm.clone()],
            );
            for (a, b) in g.iter_mut().zip(back) {
                *a += b;
            }

            let mut buf = vec![0.0; l.o.len()];
            let d_mixed = mm_back(&g, &t.mixed, self.get(&l.o), heads * d, &mut buf);
            add_into(grads, &l.o, &buf);
            let mut dq = vec![0.0; t.q.len()];
            let mut dk = vec![0.0; t.k.len()];
            let mut dv = vec![0.0; t.v.len()];
            for head in 0..heads {
                let gi = head / (heads / kv);
                for i in 0..n {
                    let dout = &d_mixed[(i * heads + head) * d..][..d];
                    let p = &t.p[(head * n + i) * n..][..=i];
                    let pull: Vec<f32> = (0..=i)
                        .map(|j| dot(dout, &t.v[(j * kv + gi) * d..][..d]))
                        .collect();
                    let mean: f32 = p.iter().zip(&pull).map(|(p, u)| p * u).sum();
                    let qi = &t.q[(i * heads + head) * d..][..d];
                    for j in 0..=i {
                        let at = (j * kv + gi) * d;
                        axpy(&mut dv[at..at + d], p[j], dout);
                        let ds = p[j] * (pull[j] - mean) * root;
                        axpy(&mut dq[(i * heads + head) * d..][..d], ds, &t.k[at..at + d]);
                        axpy(&mut dk[at..at + d], ds, qi);
                    }
                }
            }
            rotate(&mut dq, heads, d, &angles, -1.0);
            rotate(&mut dk, kv, d, &angles, -1.0);
            let mut dn1 = vec![0.0; n * h];
            for (r, dy) in [(&l.q, &dq), (&l.k, &dk), (&l.v, &dv)] {
                let mut buf = vec![0.0; r.len()];
                for (a, b) in dn1
                    .iter_mut()
                    .zip(mm_back(dy, &t.n1, self.get(r), h, &mut buf))
                {
                    *a += b;
                }
                add_into(grads, r, &buf);
            }
            let back = norm_back(
                &dn1,
                &t.x,
                self.get(&l.in_norm),
                &t.s1,
                &mut grads[l.in_norm.clone()],
            );
            for (a, b) in g.iter_mut().zip(back) {
                *a += b;
            }
        }
        for (tok, g) in inputs.iter().zip(g.chunks_exact(h)) {
            axpy(&mut d_embed[*tok as usize * h..][..h], 1.0, g);
        }
        add_into(grads, &self.map.embed, &d_embed);
        loss
    }
}

fn add_into(grads: &mut [f32], r: &Range<usize>, part: &[f32]) {
    axpy(&mut grads[r.clone()], 1.0, part);
}

/// A model being trained.
pub struct Grower {
    pub settings: Settings,
    map: Map,
    weights: Vec<f32>,
    first: Vec<f32>,
    second: Vec<f32>,
    step: u64,
}

pub struct Step {
    pub number: u64,
    pub loss: f32,
    pub grad_norm: f32,
    pub learning_rate: f32,
}

impl Grower {
    pub fn new(settings: Settings) -> Result<Self> {
        settings.shape.check()?;
        ensure!(
            settings.learning_rate > 0.0 && settings.steps > 0 && settings.batch > 0,
            "the training settings are not usable"
        );
        let map = settings.shape.map();
        let mut weights = vec![0.0; map.total];
        let mut state = settings.seed;
        let mut uniform = move || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (((z ^ (z >> 31)) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        for p in &map.parts {
            for w in &mut weights[p.at.clone()] {
                *w = match p.start {
                    Start::Ones => 1.0,
                    // Normal numbers, from two uniform ones (Box and Muller).
                    Start::Random(spread) => {
                        let (a, b) = (uniform(), uniform());
                        let normal = (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos();
                        spread * normal as f32
                    }
                };
            }
        }
        Ok(Self {
            first: vec![0.0; map.total],
            second: vec![0.0; map.total],
            settings,
            map,
            weights,
            step: 0,
        })
    }

    pub fn weights(&self) -> Weights<'_> {
        Weights {
            shape: self.settings.shape,
            map: &self.map,
            w: &self.weights,
        }
    }

    pub fn steps_done(&self) -> u64 {
        self.step
    }

    fn rate(&self, step: u64) -> f32 {
        let s = &self.settings;
        if step < s.warmup {
            return s.learning_rate * (step + 1) as f32 / s.warmup as f32;
        }
        let done = ((step - s.warmup) as f32 / (s.steps - s.warmup).max(1) as f32).min(1.0);
        s.learning_rate * (0.1 + 0.45 * (1.0 + (std::f32::consts::PI * done).cos()))
    }

    /// Mean loss per learned token and its gradient.
    pub fn gradients(&self, batch: &[Piece]) -> Result<(f32, Vec<f32>)> {
        let s = self.settings.shape;
        let mut count = 0.0;
        for p in batch {
            ensure!(
                p.tokens.len() >= 2
                    && p.tokens.len() <= s.context + 1
                    && p.weights.len() == p.tokens.len() - 1
                    && p.tokens.iter().all(|t| (*t as usize) < s.vocab),
                "a training piece does not fit this model"
            );
            count += p.weights.iter().sum::<f32>();
        }
        ensure!(count > 0.0, "nothing to learn in this batch");
        let w = self.weights();
        let total = self.map.total;
        let (loss, grads) = batch
            .par_iter()
            .fold(
                || (0.0, vec![0.0; total]),
                |(loss, mut g), p| {
                    let l = w.learn(p, 1.0 / count, &mut g);
                    (loss + l, g)
                },
            )
            .reduce(
                || (0.0, vec![0.0; total]),
                |(a, mut x), (b, y)| {
                    axpy(&mut x, 1.0, &y);
                    (a + b, x)
                },
            );
        Ok(((loss / f64::from(count)) as f32, grads))
    }

    /// Mean loss per learned token, without learning.
    pub fn loss(&self, pieces: &[Piece]) -> Result<f32> {
        Ok(self.gradients(pieces)?.0)
    }

    /// One AdamW update.
    pub fn step(&mut self, batch: &[Piece]) -> Result<Step> {
        let (loss, grads) = self.gradients(batch)?;
        let norm = grads
            .iter()
            .map(|g| f64::from(*g).powi(2))
            .sum::<f64>()
            .sqrt() as f32;
        ensure!(
            loss.is_finite() && norm.is_finite(),
            "training became unstable at step {}; nothing was changed",
            self.step + 1
        );
        let clip = (1.0 / norm.max(1e-12)).min(1.0);
        let rate = self.rate(self.step);
        self.step += 1;
        let t = self.step as i32;
        let (b1, b2) = (0.9f32, 0.95f32);
        let (fix1, fix2) = (1.0 - b1.powi(t), 1.0 - b2.powi(t));
        let decay = self.settings.weight_decay;
        for p in &self.map.parts {
            // Norms keep their size; only matrices are pulled towards zero.
            let decay = if p.dims.len() == 2 { decay } else { 0.0 };
            let r = p.at.clone();
            let it = self.weights[r.clone()]
                .iter_mut()
                .zip(&mut self.first[r.clone()])
                .zip(&mut self.second[r.clone()])
                .zip(&grads[r]);
            for (((w, m), v), g) in it {
                let g = g * clip;
                *m = b1 * *m + (1.0 - b1) * g;
                *v = b2 * *v + (1.0 - b2) * g * g;
                *w -= rate * (*m / fix1 / ((*v / fix2).sqrt() + 1e-8) + decay * *w);
            }
        }
        Ok(Step {
            number: self.step,
            loss,
            grad_norm: norm,
            learning_rate: rate,
        })
    }

    /// The batches of the whole run, as positions in the list of pieces.
    pub fn plan(&self, pieces: usize) -> Vec<Vec<usize>> {
        let s = &self.settings;
        let per_pass = pieces.div_ceil(s.batch).max(1);
        let passes = (s.steps as usize).div_ceil(per_pass);
        let mut all = schedule(pieces, s.batch, passes, s.seed);
        all.truncate(s.steps as usize);
        all
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let note = serde_json::to_string(&(&self.settings, self.step))?;
        let all = [
            ("weights".to_string(), self.weights.as_slice()),
            ("first".to_string(), self.first.as_slice()),
            ("second".to_string(), self.second.as_slice()),
        ];
        save_f32(path, &note, &all)
    }

    /// Continue a saved run. The settings must be the same.
    pub fn resume(settings: Settings, path: &Path) -> Result<Self> {
        let (note, mut data) = load_f32(path)?;
        let (saved, step): (Settings, u64) =
            serde_json::from_str(&note).context("not a training checkpoint")?;
        ensure!(
            saved == settings,
            "this checkpoint came from different settings or data"
        );
        let mut g = Self::new(settings)?;
        for (name, into) in [
            ("weights", &mut g.weights),
            ("first", &mut g.first),
            ("second", &mut g.second),
        ] {
            let v = data.remove(name).context("the checkpoint is damaged")?;
            ensure!(v.len() == into.len(), "the checkpoint is damaged");
            *into = v;
        }
        g.step = step;
        Ok(g)
    }

    /// Write `config.json` and `model.safetensors`, rounded to bfloat16.
    pub fn export(&self, dir: &Path, end: u32) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let config = serde_json::to_vec_pretty(&self.settings.shape.config(end))?;
        std::fs::write(dir.join("config.json"), config)?;
        let mut header = serde_json::Map::new();
        let mut at = 0;
        for p in &self.map.parts {
            let end = at + 2 * p.at.len();
            header.insert(
                p.name.clone(),
                serde_json::json!({"dtype": "BF16", "shape": p.dims, "data_offsets": [at, end]}),
            );
            at = end;
        }
        let mut header = serde_json::to_vec(&header)?;
        header.resize(header.len().next_multiple_of(8), b' ');
        let mut data = Vec::with_capacity(8 + header.len() + at);
        data.extend((header.len() as u64).to_le_bytes());
        data.extend(header);
        for p in &self.map.parts {
            crate::quant::encode(
                &self.weights[p.at.clone()],
                crate::quant::Format::Full,
                &mut data,
            )?;
        }
        let temporary = dir.join("model.partial");
        let mut f = File::create(&temporary)?;
        f.write_all(&data)?;
        f.sync_all()?;
        std::fs::rename(temporary, dir.join("model.safetensors"))?;
        Ok(())
    }

    /// Round every weight to bfloat16, as `export` stores them.
    #[cfg(test)]
    fn round(&mut self) {
        let mut raw = Vec::new();
        crate::quant::encode(&self.weights, crate::quant::Format::Full, &mut raw).unwrap();
        for (w, b) in self.weights.iter_mut().zip(raw.chunks_exact(2)) {
            *w = f32::from_bits(u32::from(u16::from_le_bytes([b[0], b[1]])) << 16);
        }
    }
}

/// A whole training run, from question and answer pairs to a model folder.
pub struct Plan {
    pub shape: Shape,
    pub steps: u64,
    pub batch: usize,
    pub learning_rate: f32,
    pub seed: u64,
    /// Saved every `every` steps, and continued from if it exists
    pub checkpoint: std::path::PathBuf,
    pub every: u64,
}

#[derive(Deserialize)]
struct Pair {
    question: String,
    answer: String,
}

/// Learn a vocabulary from `data` (lines of {"question", "answer"}), then the
/// model; write both into `out`. `report` gets one line now and then.
pub fn run(data: &Path, out: &Path, plan: &Plan, mut report: impl FnMut(&str)) -> Result<()> {
    use sha2::{Digest, Sha256};
    let raw = std::fs::read(data).with_context(|| format!("reading {}", data.display()))?;
    let pairs: Vec<Pair> = raw
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(serde_json::from_slice)
        .collect::<Result<_, _>>()
        .context("every line must be {\"question\": ..., \"answer\": ...}")?;
    ensure!(pairs.len() >= 10, "too few examples to learn from");
    let texts: Vec<&str> = pairs
        .iter()
        .flat_map(|p| [p.question.as_str(), p.answer.as_str()])
        .collect();
    let learned = crate::bpe::learn(&texts, plan.shape.vocab)?;
    std::fs::create_dir_all(out)?;
    let tokenizer = serde_json::to_vec(&learned.tokenizer_json())?;
    let config =
        serde_json::to_vec_pretty(&crate::bpe::Learned::settings_json(plan.shape.context))?;
    std::fs::write(out.join("tokenizer.json"), &tokenizer)?;
    std::fs::write(out.join("tokenizer_config.json"), &config)?;
    let t = crate::Tokenizer::read(&tokenizer, &config)?;
    let end = t.special_id("<|im_end|>").context("no end token")?;
    report(&format!(
        "vocabulary of {} learned from {} examples",
        learned.size(),
        pairs.len()
    ));

    // One in fifty examples is never learned, to see whether the model
    // generalizes or only remembers.
    let (mut learn, mut held) = (Vec::new(), Vec::new());
    for p in &pairs {
        let e = crate::chat::example(&t, &p.question, &p.answer)?;
        let digest = Sha256::digest(format!("{}{}", p.question, p.answer));
        if digest[0] < 6 {
            held.push(e)
        } else {
            learn.push(e)
        }
    }
    let pieces = pack(&learn, plan.shape.context + 1);
    let held = pack(&held, plan.shape.context + 1);
    ensure!(
        !pieces.is_empty() && !held.is_empty(),
        "the examples are longer than the context"
    );
    let tokens: usize = pieces.iter().map(|p| p.tokens.len()).sum();
    let settings = Settings {
        shape: plan.shape,
        seed: plan.seed,
        learning_rate: plan.learning_rate,
        warmup: (plan.steps / 50).max(1),
        steps: plan.steps,
        weight_decay: 0.1,
        batch: plan.batch,
        inputs: format!("{:x}", Sha256::digest(&raw)),
    };
    let mut g = if plan.checkpoint.exists() {
        Grower::resume(settings, &plan.checkpoint)?
    } else {
        Grower::new(settings)?
    };
    report(&format!(
        "{} weights; {} pieces of up to {} tokens ({tokens} tokens); starting at step {}",
        g.settings.shape.size(),
        pieces.len(),
        plan.shape.context + 1,
        g.steps_done()
    ));
    let order = g.plan(pieces.len());
    let started = std::time::Instant::now();
    let first = g.steps_done();
    let mut recent = Vec::new();
    while g.steps_done() < plan.steps {
        let batch: Vec<Piece> = order[g.steps_done() as usize]
            .iter()
            .map(|i| pieces[*i].clone())
            .collect();
        let s = g.step(&batch)?;
        recent.push(s.loss);
        let done = s.number == plan.steps;
        if s.number % 50 == 0 || done {
            let mean = recent.iter().sum::<f32>() / recent.len() as f32;
            recent.clear();
            let rate = (s.number - first) as f64 / started.elapsed().as_secs_f64();
            report(&format!(
                "step {}/{}  loss {mean:.4}  grad {:.3}  lr {:.2e}  {rate:.2} steps/s",
                s.number, plan.steps, s.grad_norm, s.learning_rate
            ));
        }
        if s.number % plan.every == 0 || done {
            report(&format!(
                "step {}  held-out loss {:.4}",
                s.number,
                g.loss(&held)?
            ));
            g.save(&plan.checkpoint)?;
        }
    }
    g.export(out, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KvCache, Model};

    fn settings() -> Settings {
        Settings {
            shape: Shape {
                vocab: 40,
                hidden: 32,
                layers: 2,
                heads: 4,
                kv_heads: 2,
                head_dim: 8,
                ff: 64,
                context: 16,
            },
            seed: 3,
            learning_rate: 0.01,
            warmup: 5,
            steps: 200,
            weight_decay: 0.0,
            batch: 2,
            inputs: "test".into(),
        }
    }

    fn pieces() -> Vec<Piece> {
        vec![
            Piece {
                tokens: vec![1, 5, 9, 2, 33, 7, 7, 12],
                weights: vec![0.0, 1.0, 1.0, 1.0, 0.5, 1.0, 1.0],
            },
            Piece {
                tokens: vec![3, 39, 8, 21],
                weights: vec![1.0, 0.0, 1.0],
            },
        ]
    }

    #[test]
    fn every_gradient_matches_a_measured_slope() {
        let mut g = Grower::new(settings()).unwrap();
        // Larger weights than at the start, so every path carries signal.
        for w in &mut g.weights {
            *w *= 3.0;
        }
        let (_, grads) = g.gradients(&pieces()).unwrap();
        let parts: Vec<(String, Range<usize>)> = g
            .map
            .parts
            .iter()
            .map(|p| (p.name.clone(), p.at.clone()))
            .collect();
        for (name, r) in parts {
            let slope_here = &grads[r.clone()];
            let size = slope_here.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!(size > 1e-6, "{name} gets no gradient");
            let base = g.weights.clone();
            let mut at = |h: f32| {
                for (w, (b, s)) in g.weights[r.clone()]
                    .iter_mut()
                    .zip(base[r.clone()].iter().zip(slope_here))
                {
                    *w = b + h * s / size;
                }
                f64::from(g.loss(&pieces()).unwrap())
            };
            let h = 0.003;
            let slope = ((at(h) - at(-h)) / f64::from(2.0 * h)) as f32;
            g.weights = base;
            assert!(
                (slope - size).abs() < 0.02 * size + 1e-4,
                "{name}: measured {slope}, computed {size}"
            );
        }
    }

    #[test]
    fn learns_saves_and_runs_in_the_engine() {
        let mut g = Grower::new(settings()).unwrap();
        let first = g.step(&pieces()).unwrap().loss;
        for _ in 0..150 {
            g.step(&pieces()).unwrap();
        }
        let last = g.loss(&pieces()).unwrap();
        assert!(first > 3.0 && last < 0.05, "{first} -> {last}");

        let dir = std::env::temp_dir().join(format!("ns-grow-{}", std::process::id()));
        g.export(&dir, 0).unwrap();
        g.round();
        let m = Model::load(&dir).unwrap();
        let tokens = [1, 5, 9, 2, 33];
        let mut cache = KvCache::new(&m.config, 16).unwrap();
        let engine = m.forward(&tokens, &mut cache).unwrap();
        let ours = g.weights().last_scores(&tokens);
        let off = engine
            .iter()
            .zip(&ours)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(off < 1e-3, "differs by {off}");

        // Stopping and continuing gives the same weights as never stopping.
        let file = dir.join("run.safetensors");
        let mut whole = Grower::new(settings()).unwrap();
        for i in 0..6 {
            if i == 2 {
                whole.save(&file).unwrap();
            }
            whole.step(&pieces()).unwrap();
        }
        let mut again = Grower::resume(settings(), &file).unwrap();
        for _ in 2..6 {
            again.step(&pieces()).unwrap();
        }
        assert_eq!(whole.weights, again.weights);
        let other = Settings {
            seed: 4,
            ..settings()
        };
        assert!(Grower::resume(other, &file).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn packing_keeps_examples_apart() {
        use crate::train::Example;
        let e = |n: u32, from| Example {
            tokens: (0..n).collect(),
            answer_from: from,
        };
        let p = pack(&[e(5, 3), e(4, 2), e(9, 1), e(20, 1)], 10);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].tokens, [0, 1, 2, 3, 4, 0, 1, 2, 3]);
        assert_eq!(p[0].weights, [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
        assert_eq!(p[1].tokens.len(), 9);
    }
}

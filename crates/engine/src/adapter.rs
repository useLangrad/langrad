//! LoRA add-on: small trained matrices beside the frozen weights.
//! `y = x W^T + scale * (x A^T) B^T`

use crate::{
    Config,
    model::dot,
    tensors::{load_f32, read_f32, save_f32, write_f32},
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

/// The seven weight matrices of a decoder layer.
#[derive(Clone, Copy, Debug)]
pub enum Slot {
    Q,
    K,
    V,
    O,
    Gate,
    Up,
    Down,
}

pub const SLOTS: usize = 7;

#[derive(Clone, Debug, PartialEq)]
pub struct Lora {
    /// rank x inputs
    pub a: Vec<f32>,
    /// outputs x rank
    pub b: Vec<f32>,
    pub rank: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub shape: Shape,
    pub layers: Vec<[Lora; SLOTS]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub rank: usize,
    pub alpha: f32,
}

/// `x a^T` for small dense matrices with rows of length `cols`.
pub(crate) fn dense(x: &[f32], a: &[f32], cols: usize) -> Vec<f32> {
    let rows = a.len() / cols;
    let mut out = vec![0.0; x.len() / cols * rows];
    out.par_chunks_exact_mut(rows)
        .zip(x.par_chunks_exact(cols))
        .for_each(|(o, x)| {
            for (o, a) in o.iter_mut().zip(a.chunks_exact(cols)) {
                *o = dot(x, a);
            }
        });
    out
}

impl Lora {
    pub(crate) fn zeros_like(&self) -> Self {
        Self {
            a: vec![0.0; self.a.len()],
            b: vec![0.0; self.b.len()],
            rank: self.rank,
        }
    }

    pub(crate) fn inputs(&self) -> usize {
        self.a.len() / self.rank
    }

    /// Adds this add-on's contribution and returns `x A^T` for the backward pass.
    pub(crate) fn add_to(&self, y: &mut [f32], x: &[f32], scale: f32) -> Vec<f32> {
        let z = dense(x, &self.a, self.inputs());
        for (y, d) in y.iter_mut().zip(dense(&z, &self.b, self.rank)) {
            *y += scale * d;
        }
        z
    }
}

/// (outputs, inputs) of every slot.
fn sizes(c: &Config) -> [(usize, usize); SLOTS] {
    let (h, f) = (c.hidden_size, c.intermediate_size);
    let q = c.num_attention_heads * c.head_dim;
    let kv = c.num_key_value_heads * c.head_dim;
    [(q, h), (kv, h), (kv, h), (h, q), (f, h), (f, h), (h, f)]
}

impl Adapter {
    /// Starts with no effect: A is random and B is zero.
    pub fn new(c: &Config, shape: Shape, seed: u64) -> Result<Self> {
        ensure!(
            shape.rank > 0 && shape.alpha.is_finite(),
            "invalid adapter shape"
        );
        let mut state = seed;
        let mut random = move || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        };
        let layers = (0..c.num_hidden_layers)
            .map(|_| {
                sizes(c).map(|(rows, cols)| {
                    let spread = 1.0 / (cols as f32).sqrt();
                    Lora {
                        a: (0..shape.rank * cols).map(|_| random() * spread).collect(),
                        b: vec![0.0; rows * shape.rank],
                        rank: shape.rank,
                    }
                })
            })
            .collect();
        Ok(Self { shape, layers })
    }

    /// Refuse an add-on that belongs to a model of another size.
    pub(crate) fn check(&self, c: &Config) -> Result<()> {
        let fits = self.layers.len() == c.num_hidden_layers
            && self.layers.iter().all(|l| {
                l.iter().zip(sizes(c)).all(|(l, (rows, cols))| {
                    l.a.len() == l.rank * cols && l.b.len() == rows * l.rank
                })
            });
        ensure!(fits, "this add-on was trained for a different model");
        Ok(())
    }

    pub fn scale(&self) -> f32 {
        self.shape.alpha / self.shape.rank as f32
    }

    pub(crate) fn zeros_like(&self) -> Self {
        Self {
            shape: self.shape,
            layers: self
                .layers
                .iter()
                .map(|l| std::array::from_fn(|i| l[i].zeros_like()))
                .collect(),
        }
    }

    pub(crate) fn parts(&self) -> Vec<&[f32]> {
        let all = self.layers.iter().flatten();
        all.flat_map(|l| [l.a.as_slice(), l.b.as_slice()]).collect()
    }

    pub(crate) fn parts_mut(&mut self) -> Vec<&mut [f32]> {
        let all = self.layers.iter_mut().flatten();
        all.flat_map(|l| [l.a.as_mut_slice(), l.b.as_mut_slice()])
            .collect()
    }

    pub(crate) fn named<'a>(&'a self, prefix: &str) -> Vec<(String, &'a [f32])> {
        let parts = self.parts().into_iter().enumerate();
        parts
            .map(|(i, p)| {
                let (layer, slot) = (i / (2 * SLOTS), i / 2 % SLOTS);
                let side = ["a", "b"][i % 2];
                (format!("{prefix}.{layer}.{slot}.{side}"), p)
            })
            .collect()
    }

    /// Copy values in from a loaded file, checking every name and size.
    pub(crate) fn fill(
        &mut self,
        prefix: &str,
        from: &mut HashMap<String, Vec<f32>>,
    ) -> Result<()> {
        let names: Vec<String> = self.named(prefix).into_iter().map(|n| n.0).collect();
        for (name, part) in names.iter().zip(self.parts_mut()) {
            let v = from
                .remove(name)
                .with_context(|| format!("{name} is missing"))?;
            ensure!(
                v.len() == part.len(),
                "{name} has the wrong size for this model"
            );
            ensure!(
                v.iter().all(|v| v.is_finite()),
                "{name} holds invalid numbers"
            );
            part.copy_from_slice(&v);
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        save_f32(
            path,
            &serde_json::to_string(&self.shape)?,
            &self.named("lora"),
        )
    }

    /// What `save` would write
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let shape = serde_json::to_string(&self.shape)?;
        write_f32(&mut out, &shape, &self.named("lora"))?;
        Ok(out)
    }

    pub fn load(path: &Path, c: &Config) -> Result<Self> {
        Self::made(load_f32(path)?, c)
    }

    pub fn from_bytes(raw: &[u8], c: &Config) -> Result<Self> {
        Self::made(read_f32(raw)?, c)
    }

    fn made((note, mut data): (String, HashMap<String, Vec<f32>>), c: &Config) -> Result<Self> {
        let shape: Shape = serde_json::from_str(&note).context("not an adapter file")?;
        ensure!(shape.rank <= 4096, "adapter rank is implausible");
        let mut out = Self::new(c, shape, 0)?;
        out.fill("lora", &mut data)?;
        ensure!(data.is_empty(), "adapter has unexpected extra data");
        Ok(out)
    }
}

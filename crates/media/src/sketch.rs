//! Text to picture with a small network of the Stable Diffusion family that
//! was taught to finish in one step: CLIP reads the wish, a U-Net turns noise
//! into a hidden picture, and a tiny decoder makes pixels of it. Seconds
//! instead of minutes, with less detail than the large model.

use crate::{
    ops::{
        Conv2d, Linear, Random, add, affine, attention, gelu, group_norm, layer_norm, silu, silu_of,
    },
    picture::{Picture, Wish, double},
    weights::Weights,
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use std::{collections::HashMap, fs, path::Path};

/// Words the text model reads, with its marks for start and end.
const WORDS: usize = 77;
const TEXT: usize = 768;
/// Numbers per place of the hidden picture, for 8 x 8 pixels.
const HIDDEN: usize = 4;
const HEADS: usize = 8;
const GROUPS: usize = 32;
/// The picture starts as noise only.
const MOMENT: usize = 999;

pub fn is_sketcher(dir: &Path) -> bool {
    dir.join("merges.txt").is_file()
}

pub fn draw(dir: &Path, wish: &Wish, mut seen: impl FnMut(f32) -> Result<()>) -> Result<Picture> {
    ensure!(
        wish.from.is_empty(),
        "this small model cannot change pictures, only make new ones"
    );
    for side in [wish.width, wish.height] {
        ensure!(
            (256..=768).contains(&side) && side.is_multiple_of(64),
            "with this model the sides must be 256 to 768 pixels and divide by 64"
        );
    }
    let (w, h) = (wish.width / 8, wish.height / 8);
    let text = read(dir, wish.text)?;
    seen(0.2)?;
    let mut random = Random(wish.seed);
    let noise: Vec<f32> = (0..w * h * HIDDEN)
        .map(|_| random.normal() as f32)
        .collect();
    let guess = guess(dir, &noise, w, &text, MOMENT, |s| seen(0.2 + 0.7 * s))?;
    // What was mixed with this noise to give the start.
    let left = left(MOMENT);
    let x: Vec<f32> = noise
        .iter()
        .zip(&guess)
        .map(|(x, e)| ((f64::from(*x) - (1.0 - left).sqrt() * f64::from(*e)) / left.sqrt()) as f32)
        .collect();
    let picture = pixels(dir, &x, w)?;
    seen(1.0)?;
    Ok(picture)
}

/// The share of the picture that is not yet noise after so many steps.
fn left(moment: usize) -> f64 {
    let (from, to) = (0.00085f64.sqrt(), 0.012f64.sqrt());
    (0..=moment)
        .map(|i| 1.0 - (from + (to - from) * i as f64 / 999.0).powi(2))
        .product()
}

// ---- words

/// Splits text the way CLIP learned it.
struct Splitter {
    ids: HashMap<String, usize>,
    ranks: HashMap<(String, String), usize>,
}

impl Splitter {
    fn load(dir: &Path) -> Result<Self> {
        let merges = fs::read_to_string(dir.join("merges.txt"))?;
        Ok(Self {
            ids: serde_json::from_slice(&fs::read(dir.join("vocab.json"))?)
                .context("reading vocab.json")?,
            ranks: merges
                .lines()
                .skip(1)
                .filter_map(|l| l.split_once(' '))
                .enumerate()
                .map(|(i, (a, b))| ((a.into(), b.into()), i))
                .collect(),
        })
    }

    fn ids(&self, text: &str) -> Result<Vec<usize>> {
        let id = |s: &str| {
            self.ids
                .get(s)
                .copied()
                .with_context(|| format!("the model does not know {s:?}"))
        };
        let end = id("<|endoftext|>")?;
        let mut out = vec![id("<|startoftext|>")?];
        for word in words(&text.to_lowercase()) {
            for part in self.parts(word) {
                out.push(id(&part)?);
            }
        }
        out.truncate(WORDS - 1);
        out.resize(WORDS, end);
        Ok(out)
    }

    fn parts(&self, word: &str) -> Vec<String> {
        let mut parts: Vec<String> = word.bytes().map(|b| sign(b).to_string()).collect();
        if let Some(last) = parts.last_mut() {
            last.push_str("</w>");
        }
        let rank = |p: &[String]| self.ranks.get(&(p[0].clone(), p[1].clone())).copied();
        while let Some((_, i)) = parts
            .windows(2)
            .enumerate()
            .filter_map(|(i, p)| Some((rank(p)?, i)))
            .min()
        {
            let next = parts.remove(i + 1);
            parts[i].push_str(&next);
        }
        parts
    }
}

/// Every byte has a visible sign in the vocabulary.
fn sign(b: u8) -> char {
    let shown = |b: u8| matches!(b, b'!'..=b'~' | 0xa1..=0xac | 0xae..=0xff);
    if shown(b) {
        return b.into();
    }
    let before = (0..b).filter(|b| !shown(*b)).count() as u32;
    char::from_u32(256 + before).expect("below 512")
}

/// Runs of letters, single digits, runs of other signs and short endings.
fn words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let run = |same: &dyn Fn(char) -> bool| rest.find(|c| !same(c)).unwrap_or(rest.len());
        let ending = ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"]
            .into_iter()
            .find(|e| rest.starts_with(e));
        let size = if let Some(e) = ending {
            e.len()
        } else if first.is_alphabetic() {
            run(&char::is_alphabetic)
        } else if first.is_numeric() {
            first.len_utf8()
        } else {
            run(&|c| !c.is_whitespace() && !c.is_alphabetic() && !c.is_numeric())
        };
        out.push(&rest[..size]);
        rest = rest[size..].trim_start();
    }
    out
}

/// What the wish means: one row of numbers for each of the 77 places.
pub(crate) fn read(dir: &Path, text: &str) -> Result<Vec<f32>> {
    let ids = Splitter::load(dir)?.ids(text)?;
    let w = Weights::open(&[&dir.join("text.safetensors")])?;
    let n = |s: &str| format!("text_model.{s}");
    let table = w.stored(&n("embeddings.token_embedding.weight"))?;
    ensure!(
        table.shape.len() == 2 && table.shape[1] == TEXT && ids.iter().all(|i| *i < table.shape[0]),
        "this is not the text model of a small picture model"
    );
    let mut x = w.get(&n("embeddings.position_embedding.weight"), &[WORDS, TEXT])?;
    let mut row = vec![0f32; TEXT];
    for (x, id) in x.chunks_exact_mut(TEXT).zip(&ids) {
        table.read(id * TEXT, &mut row);
        add(x, &row);
    }
    let norm = |x: &[f32], name: &str| -> Result<Vec<f32>> { normed(&w, x, &n(name), TEXT) };
    for l in 0..12 {
        let p = format!("encoder.layers.{l}");
        let part = |s: &str, rows, cols| Linear::load(&w, &n(&format!("{p}.{s}")), rows, cols);
        let y = norm(&x, &format!("{p}.layer_norm1"))?;
        let [q, k, v] = ["q_proj", "k_proj", "v_proj"]
            .map(|s| part(&format!("self_attn.{s}"), TEXT, TEXT).map(|m| m.run(&y)));
        // Each word sees only itself and those before it.
        let y = attention([&q?, &k?, &v?], 12, TEXT, |i| i + 1);
        add(&mut x, &part("self_attn.out_proj", TEXT, TEXT)?.run(&y));
        let y = norm(&x, &format!("{p}.layer_norm2"))?;
        let mut y = part("mlp.fc1", 4 * TEXT, TEXT)?.run(&y);
        y.iter_mut().for_each(|v| *v /= 1.0 + (-1.702 * *v).exp());
        add(&mut x, &part("mlp.fc2", TEXT, 4 * TEXT)?.run(&y));
    }
    norm(&x, "final_layer_norm")
}

fn normed(w: &Weights, x: &[f32], name: &str, width: usize) -> Result<Vec<f32>> {
    let mut y = x.to_vec();
    layer_norm(&mut y, width, 1e-5);
    affine(
        &mut y,
        &w.get(&format!("{name}.weight"), &[width])?,
        &w.get(&format!("{name}.bias"), &[width])?,
    );
    Ok(y)
}

// ---- the picture

struct Net {
    w: Weights,
    time: Vec<f32>,
}

/// A picture with this many numbers per place and places per row.
#[derive(Clone)]
struct Layer {
    x: Vec<f32>,
    channels: usize,
    width: usize,
}

impl Net {
    fn grouped(&self, x: &mut [f32], name: &str, channels: usize, eps: f32) -> Result<()> {
        let scale = self.w.get(&format!("{name}.weight"), &[channels])?;
        let shift = self.w.get(&format!("{name}.bias"), &[channels])?;
        group_norm(x, channels, GROUPS, eps);
        affine(x, &scale, &shift);
        Ok(())
    }

    fn residual(&self, l: Layer, name: &str) -> Result<Layer> {
        let n = |s: &str| format!("{name}.{s}");
        let (input, width) = (l.channels, l.width);
        let out = self.w.stored(&n("conv1.weight"))?.shape[0];
        let mut y = l.x.clone();
        self.grouped(&mut y, &n("norm1"), input, 1e-5)?;
        silu(&mut y);
        let mut y = Conv2d::load(&self.w, &n("conv1"), out, input, 3)?.run(&y, width);
        let time = Linear::load(&self.w, &n("time_emb_proj"), out, self.time.len())?;
        let time = time.run(&self.time);
        y.par_chunks_exact_mut(out).for_each(|y| add(y, &time));
        self.grouped(&mut y, &n("norm2"), out, 1e-5)?;
        silu(&mut y);
        let mut y = Conv2d::load(&self.w, &n("conv2"), out, out, 3)?.run(&y, width);
        if input == out {
            add(&mut y, &l.x);
        } else {
            let short = Conv2d::load(&self.w, &n("conv_shortcut"), out, input, 1)?;
            add(&mut y, &short.run(&l.x, width));
        }
        Ok(Layer {
            x: y,
            channels: out,
            width,
        })
    }

    /// Every place looks at all others, then at the words.
    fn look(&self, l: &mut Layer, text: &[f32], name: &str) -> Result<()> {
        let (c, w) = (l.channels, &self.w);
        let n = |s: &str| format!("{name}.{s}");
        let mut y = l.x.clone();
        self.grouped(&mut y, &n("norm"), c, 1e-6)?;
        let mut y = Conv2d::load(w, &n("proj_in"), c, c, 1)?.run(&y, l.width);
        let b = |s: &str| n(&format!("transformer_blocks.0.{s}"));
        for (norm, name, other) in [("norm1", "attn1", None), ("norm2", "attn2", Some(text))] {
            let q = normed(w, &y, &b(norm), c)?;
            let (seen, width) = other.map_or((q.as_slice(), c), |t| (t, TEXT));
            let part = |s: &str, x: &[f32], cols| -> Result<Vec<f32>> {
                Ok(Linear::load(w, &b(&format!("{name}.{s}")), c, cols)?.run(x))
            };
            let k = part("to_k", seen, width)?;
            let v = part("to_v", seen, width)?;
            let z = attention([&part("to_q", &q, c)?, &k, &v], HEADS, c, |_| usize::MAX);
            add(&mut y, &part("to_out.0", &z, c)?);
        }
        let z = normed(w, &y, &b("norm3"), c)?;
        let z = Linear::load(w, &b("ff.net.0.proj"), 8 * c, c)?.run(&z);
        // Half of the numbers decide how much of the other half passes.
        let (mut value, mut gate) = (Vec::new(), Vec::new());
        for row in z.chunks_exact(8 * c) {
            value.extend_from_slice(&row[..4 * c]);
            gate.extend_from_slice(&row[4 * c..]);
        }
        gelu(&mut gate);
        value.iter_mut().zip(&gate).for_each(|(v, g)| *v *= g);
        add(
            &mut y,
            &Linear::load(w, &b("ff.net.2"), c, 4 * c)?.run(&value),
        );
        let y = Conv2d::load(w, &n("proj_out"), c, c, 1)?.run(&y, l.width);
        add(&mut l.x, &y);
        Ok(())
    }
}

/// The noise in `x`, as the network sees it after `moment` steps of noising.
pub(crate) fn guess(
    dir: &Path,
    x: &[f32],
    width: usize,
    text: &[f32],
    moment: usize,
    mut seen: impl FnMut(f32) -> Result<()>,
) -> Result<Vec<f32>> {
    let w = Weights::open(&[&dir.join("picture.safetensors")])?;
    let first = w.stored("conv_in.weight")?.shape[0];
    let half = first / 2;
    let angle = |i: usize| moment as f32 * (-(10_000f32.ln()) * i as f32 / half as f32).exp();
    let wave: Vec<f32> = (0..half)
        .map(|i| angle(i).cos())
        .chain((0..half).map(|i| angle(i).sin()))
        .collect();
    let mut time = Linear::load(&w, "time_embedding.linear_1", 4 * first, first)?.run(&wave);
    silu(&mut time);
    let mut time = Linear::load(&w, "time_embedding.linear_2", 4 * first, 4 * first)?.run(&time);
    time.iter_mut().for_each(|v| *v = silu_of(*v));
    let net = Net { w, time };
    let w = &net.w;
    let mut l = Layer {
        x: Conv2d::load(w, "conv_in", first, HIDDEN, 3)?.run(x, width),
        channels: first,
        width,
    };
    let deep = (0..)
        .take_while(|b| w.has(&format!("down_blocks.{b}.resnets.0.conv1.weight")))
        .count();
    let mut kept = vec![l.clone()];
    for b in 0..deep {
        let n = |s: &str| format!("down_blocks.{b}.{s}");
        for r in 0.. {
            if !w.has(&n(&format!("resnets.{r}.conv1.weight"))) {
                break;
            }
            l = net.residual(l, &n(&format!("resnets.{r}")))?;
            if w.has(&n(&format!("attentions.{r}.norm.weight"))) {
                net.look(&mut l, text, &n(&format!("attentions.{r}")))?;
            }
            kept.push(l.clone());
        }
        if w.has(&n("downsamplers.0.conv.weight")) {
            let c = l.channels;
            let conv = Conv2d::load(w, &n("downsamplers.0.conv"), c, c, 3)?;
            l.x = conv.run_halved(&l.x, l.width);
            l.width /= 2;
            kept.push(l.clone());
        }
        seen(0.4 * (b + 1) as f32 / deep as f32)?;
    }
    for b in 0..deep {
        let n = |s: &str| format!("up_blocks.{b}.{s}");
        for r in 0.. {
            if !w.has(&n(&format!("resnets.{r}.conv1.weight"))) {
                break;
            }
            let k = kept.pop().context("the picture model is incomplete")?;
            let both =
                l.x.chunks_exact(l.channels)
                    .zip(k.x.chunks_exact(k.channels))
                    .flat_map(|(a, b)| a.iter().chain(b))
                    .copied()
                    .collect();
            l = Layer {
                x: both,
                channels: l.channels + k.channels,
                width: l.width,
            };
            l = net.residual(l, &n(&format!("resnets.{r}")))?;
            if w.has(&n(&format!("attentions.{r}.norm.weight"))) {
                net.look(&mut l, text, &n(&format!("attentions.{r}")))?;
            }
        }
        if w.has(&n("upsamplers.0.conv.weight")) {
            let c = l.channels;
            let x = double(&l.x, c, l.width);
            l.width *= 2;
            l.x = Conv2d::load(w, &n("upsamplers.0.conv"), c, c, 3)?.run(&x, l.width);
        }
        seen(0.4 + 0.6 * (b + 1) as f32 / deep as f32)?;
    }
    net.grouped(&mut l.x, "conv_norm_out", first, 1e-5)?;
    silu(&mut l.x);
    Ok(Conv2d::load(w, "conv_out", HIDDEN, first, 3)?.run(&l.x, width))
}

pub(crate) fn pixels(dir: &Path, hidden: &[f32], mut width: usize) -> Result<Picture> {
    const WIDE: usize = 64;
    let w = Weights::open(&[&dir.join("pixels.safetensors")])?;
    let n = |i: usize| format!("decoder.layers.{i}");
    let small = |x: &mut Vec<f32>| x.par_iter_mut().for_each(|v| *v = v.max(0.0));
    let x: Vec<f32> = hidden.iter().map(|v| (v / 3.0).tanh() * 3.0).collect();
    let mut x = Conv2d::load(&w, &n(0), WIDE, HIDDEN, 3)?.run(&x, width);
    small(&mut x);
    let last = (1..)
        .find(|i| w.has(&format!("{}.weight", n(*i))) && w.has(&format!("{}.bias", n(*i))))
        .filter(|i| *i < 100)
        .context("this decoder is not known")?;
    for i in 2..last {
        if w.has(&format!("{}.conv.0.weight", n(i))) {
            let mut y = x.clone();
            for (at, more) in [(0, true), (2, true), (4, false)] {
                y = Conv2d::load(&w, &format!("{}.conv.{at}", n(i)), WIDE, WIDE, 3)?.run(&y, width);
                if more {
                    small(&mut y);
                }
            }
            add(&mut x, &y);
            small(&mut x);
        } else if w.has(&format!("{}.weight", n(i))) {
            // Without a shift, unlike all others; the picture was doubled before.
            x = double(&x, WIDE, width);
            width *= 2;
            x = Conv2d::load(&w, &n(i), WIDE, WIDE, 3)?.run(&x, width);
        }
    }
    let x = Conv2d::load(&w, &n(last), 3, WIDE, 3)?.run(&x, width);
    ensure!(
        x.iter().all(|v| v.is_finite()),
        "the picture came out damaged"
    );
    let pixels: Vec<u8> = x
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    Ok(Picture {
        width,
        height: pixels.len() / 3 / width,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_split_like_clip() {
        assert_eq!(
            words("it's 25 cats, ok?!  नमस्"),
            [
                "it",
                "'s",
                "2",
                "5",
                "cats",
                ",",
                "ok",
                "?!",
                "नमस",
                "\u{94d}"
            ]
        );
        assert_eq!((sign(b'a'), sign(b' '), sign(0)), ('a', 'Ġ', 'Ā'));
        let ranks = [("c", "a"), ("ca", "t</w>")];
        let s = Splitter {
            ids: HashMap::new(),
            ranks: ranks
                .iter()
                .enumerate()
                .map(|(i, (a, b))| ((a.to_string(), b.to_string()), i))
                .collect(),
        };
        assert_eq!(s.parts("cat"), ["cat</w>"]);
        assert_eq!(s.parts("cab"), ["ca", "b</w>"]);
    }

    #[test]
    fn noise_only_at_the_end() {
        assert!((left(0) - 0.99915).abs() < 1e-9);
        assert!((left(999) - 0.00466).abs() < 1e-4);
    }
}

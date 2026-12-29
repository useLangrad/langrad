//! Text to speech with the Kokoro (StyleTTS 2) architecture.

use crate::{
    ops::{Conv1d, Linear, Random, add, affine, attention, group_norm, layer_norm},
    sound::Sound,
    spell::{Speller, Tongue},
    weights::Weights,
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;
use serde::Deserialize;
use std::{collections::HashMap, f64::consts::PI, path::Path};

const RATE: u32 = 24_000;
/// Width of the main path and of each half of a voice.
const WIDTH: usize = 512;
const STYLE: usize = 128;
const BERT: usize = 768;
const SMALL: usize = 128;
/// Sound samples per frame of the pitch curve.
const FRAME: usize = 300;
const FFT: usize = 20;
const HOP: usize = 5;
const BINS: usize = FFT / 2 + 1;

#[derive(Deserialize)]
struct Config {
    vocab: HashMap<char, usize>,
    n_token: usize,
    n_layer: usize,
    max_dur: usize,
    hidden_dim: usize,
    style_dim: usize,
    plbert: Bert,
}

#[derive(Deserialize)]
struct Bert {
    hidden_size: usize,
    num_attention_heads: usize,
    intermediate_size: usize,
    max_position_embeddings: usize,
    num_hidden_layers: usize,
}

fn leaky(x: &mut [f32], slope: f32) {
    for v in x {
        if *v < 0.0 {
            *v *= slope;
        }
    }
}

/// Weights stored as direction and length.
fn normed(w: &Weights, name: &str, shape: [usize; 3]) -> Result<Vec<f32>> {
    let g = w.get(&format!("{name}.weight_g"), &[shape[0], 1, 1])?;
    let mut v = w.get(&format!("{name}.weight_v"), &shape)?;
    for (v, g) in v.chunks_exact_mut(shape[1] * shape[2]).zip(g) {
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter_mut().for_each(|x| *x *= g / len);
    }
    Ok(v)
}

fn conv(w: &Weights, name: &str, out: usize, input: usize, k: usize) -> Result<Conv1d> {
    let m = if w.has(&format!("{name}.weight_g")) {
        normed(w, name, [out, input, k])?
    } else {
        w.get(&format!("{name}.weight"), &[out, input, k])?
    };
    let bias = format!("{name}.bias");
    let bias = w.has(&bias).then(|| w.get(&bias, &[out])).transpose()?;
    Ok(Conv1d::new(out, input, k, &m, bias).shaped(1, k / 2, 1))
}

/// Makes a sound longer: every output place looks at two input places.
struct Widen {
    stride: usize,
    input: usize,
    out: usize,
    pad: usize,
    phases: Vec<Linear>,
}

impl Widen {
    fn load(w: &Weights, name: &str, input: usize, out: usize, stride: usize) -> Result<Self> {
        let k = 2 * stride;
        let m = normed(w, name, [input, out, k])?;
        let bias = w.get(&format!("{name}.bias"), &[out])?;
        let phases = (0..stride)
            .map(|r| {
                let mut p = vec![0f32; out * 2 * input];
                for o in 0..out {
                    for i in 0..input {
                        for tap in 0..2 {
                            p[(o * 2 + tap) * input + i] = m[(i * out + o) * k + r + tap * stride];
                        }
                    }
                }
                Linear::new(out, 2 * input, &p, Some(bias.clone()))
            })
            .collect();
        Ok(Self {
            stride,
            input,
            out,
            pad: stride / 2,
            phases,
        })
    }

    fn run(&self, x: &[f32]) -> Vec<f32> {
        let (c, n) = (self.input, x.len() / self.input);
        let mut out = vec![0f32; n * self.stride * self.out];
        for (r, layer) in self.phases.iter().enumerate() {
            // Places whose distance from an input is `r`, first the one before
            // `pad` is taken off.
            let places: Vec<usize> = (0..=n)
                .filter_map(|q| (q * self.stride + r).checked_sub(self.pad))
                .filter(|p| *p < n * self.stride)
                .collect();
            let mut seen = vec![0f32; places.len() * 2 * c];
            for (p, to) in places.iter().zip(seen.chunks_exact_mut(2 * c)) {
                let q = (p + self.pad) / self.stride;
                for (tap, to) in to.chunks_exact_mut(c).enumerate() {
                    if let Some(i) = q.checked_sub(tap).filter(|i| *i < n) {
                        to.copy_from_slice(&x[i * c..(i + 1) * c]);
                    }
                }
            }
            let y = layer.run(&seen);
            for (p, y) in places.iter().zip(y.chunks_exact(self.out)) {
                out[p * self.out..(p + 1) * self.out].copy_from_slice(y);
            }
        }
        out
    }
}

/// Reads a sequence forwards and backwards.
struct Lstm {
    ways: [(Linear, Linear); 2],
    half: usize,
}

impl Lstm {
    fn load(w: &Weights, name: &str, input: usize, half: usize) -> Result<Self> {
        let way = |end: &str| -> Result<_> {
            let get = |part: &str, cols| -> Result<Linear> {
                let m = w.get(&format!("{name}.weight_{part}_l0{end}"), &[4 * half, cols])?;
                let b = w.get(&format!("{name}.bias_{part}_l0{end}"), &[4 * half])?;
                Ok(Linear::new(4 * half, cols, &m, Some(b)))
            };
            Ok((get("ih", input)?, get("hh", half)?))
        };
        Ok(Self {
            ways: [way("")?, way("_reverse")?],
            half,
        })
    }

    fn run(&self, x: &[f32]) -> Vec<f32> {
        let h = self.half;
        let sides: Vec<Vec<f32>> = self
            .ways
            .par_iter()
            .enumerate()
            .map(|(back, (input, own))| {
                let seen = input.run(x);
                let n = seen.len() / (4 * h);
                let mut out = vec![0f32; n * h];
                let (mut cell, mut state) = (vec![0f32; h], vec![0f32; h]);
                let mut gates = vec![0f32; 4 * h];
                for t in 0..n {
                    let t = if back == 1 { n - 1 - t } else { t };
                    own.run_alone(&state, &mut gates);
                    add(&mut gates, &seen[t * 4 * h..(t + 1) * 4 * h]);
                    let sigmoid = |v: f32| 1.0 / (1.0 + (-v).exp());
                    for i in 0..h {
                        let keep = sigmoid(gates[h + i]) * cell[i];
                        cell[i] = keep + sigmoid(gates[i]) * gates[2 * h + i].tanh();
                        state[i] = sigmoid(gates[3 * h + i]) * cell[i].tanh();
                    }
                    out[t * h..(t + 1) * h].copy_from_slice(&state);
                }
                out
            })
            .collect();
        sides[0]
            .chunks_exact(h)
            .zip(sides[1].chunks_exact(h))
            .flat_map(|(a, b)| a.iter().chain(b))
            .copied()
            .collect()
    }
}

/// Scales and shifts channels as the voice asks.
struct Styled(Linear);

impl Styled {
    fn load(w: &Weights, name: &str, width: usize) -> Result<Self> {
        Ok(Self(Linear::load(
            w,
            &format!("{name}.fc"),
            2 * width,
            STYLE,
        )?))
    }

    fn apply(&self, x: &mut [f32], style: &[f32]) {
        let mut s = self.0.run(style);
        let (scale, shift) = s.split_at_mut(self.0.rows / 2);
        scale.iter_mut().for_each(|v| *v += 1.0);
        affine(x, scale, shift);
    }

    /// After making every channel even over time.
    fn over_time(&self, x: &mut [f32], style: &[f32]) {
        let width = self.0.rows / 2;
        group_norm(x, width, width, 1e-5);
        self.apply(x, style);
    }
}

struct Residual {
    norms: [Styled; 2],
    convs: [Conv1d; 2],
    /// Doubles the length: three numbers per channel
    pool: Option<(Vec<f32>, Vec<f32>)>,
    short: Option<Conv1d>,
    input: usize,
}

impl Residual {
    fn load(w: &Weights, name: &str, input: usize, out: usize) -> Result<Self> {
        let pool = format!("{name}.pool");
        let double = w.has(&format!("{pool}.weight_g"));
        Ok(Self {
            norms: [
                Styled::load(w, &format!("{name}.norm1"), input)?,
                Styled::load(w, &format!("{name}.norm2"), out)?,
            ],
            convs: [
                conv(w, &format!("{name}.conv1"), out, input, 3)?,
                conv(w, &format!("{name}.conv2"), out, out, 3)?,
            ],
            pool: double
                .then(|| -> Result<_> {
                    let bias = w.get(&format!("{pool}.bias"), &[input])?;
                    Ok((normed(w, &pool, [input, 1, 3])?, bias))
                })
                .transpose()?,
            short: (input != out)
                .then(|| conv(w, &format!("{name}.conv1x1"), out, input, 1))
                .transpose()?,
            input,
        })
    }

    fn run(&self, x: &[f32], style: &[f32]) -> Vec<f32> {
        let c = self.input;
        let mut short = x.to_vec();
        let mut y = x.to_vec();
        self.norms[0].over_time(&mut y, style);
        leaky(&mut y, 0.2);
        if let Some((w, bias)) = &self.pool {
            let n = y.len() / c;
            let mut wide = Vec::with_capacity(2 * y.len());
            for p in 0..2 * n {
                for i in 0..c {
                    let at = |t: usize| y.get(t * c + i).copied().unwrap_or(0.0);
                    let v = if p % 2 == 0 {
                        at(p / 2) * w[i * 3 + 1]
                    } else {
                        at(p / 2) * w[i * 3 + 2] + at(p / 2 + 1) * w[i * 3]
                    };
                    wide.push(v + bias[i]);
                }
            }
            y = wide;
            short = short
                .chunks_exact(c)
                .flat_map(|r| r.iter().chain(r))
                .copied()
                .collect();
        }
        y = self.convs[0].run(&y);
        self.norms[1].over_time(&mut y, style);
        leaky(&mut y, 0.2);
        y = self.convs[1].run(&y);
        if let Some(s) = &self.short {
            short = s.run(&short);
        }
        add(&mut y, &short);
        y.iter_mut()
            .for_each(|v| *v *= std::f32::consts::FRAC_1_SQRT_2);
        y
    }
}

/// Shapes the final sound; three rounds with a periodic curve.
struct Wave {
    rounds: Vec<[(Styled, Vec<f32>, Conv1d); 2]>,
}

impl Wave {
    fn load(w: &Weights, name: &str, width: usize, k: usize) -> Result<Self> {
        let rounds = (0..3)
            .map(|i| {
                let half = |h: usize, dilation: usize| -> Result<_> {
                    let c = conv(w, &format!("{name}.convs{h}.{i}"), width, width, k)?;
                    Ok((
                        Styled::load(w, &format!("{name}.adain{h}.{i}"), width)?,
                        w.get(&format!("{name}.alpha{h}.{i}"), &[1, width, 1])?,
                        c.shaped(1, (k - 1) * dilation / 2, dilation),
                    ))
                };
                Ok([half(1, 2 * i + 1)?, half(2, 1)?])
            })
            .collect::<Result<_>>()?;
        Ok(Self { rounds })
    }

    fn run(&self, x: &mut [f32], style: &[f32]) {
        for round in &self.rounds {
            let mut y = x.to_vec();
            for (norm, alpha, conv) in round {
                norm.over_time(&mut y, style);
                y.par_chunks_exact_mut(alpha.len()).for_each(|row| {
                    for (v, a) in row.iter_mut().zip(alpha) {
                        *v += (a * *v).sin().powi(2) / a;
                    }
                });
                y = conv.run(&y);
            }
            add(x, &y);
        }
    }
}

/// Reads all letters at once to find how a sentence should be stressed.
struct Reader {
    tables: [Vec<f32>; 2],
    norm: (Vec<f32>, Vec<f32>),
    widen: Linear,
    parts: [Linear; 6],
    norms: [(Vec<f32>, Vec<f32>); 2],
    layers: usize,
    heads: usize,
}

impl Reader {
    fn load(w: &Weights, c: &Config) -> Result<Self> {
        let b = &c.plbert;
        ensure!(b.hidden_size == BERT, "unknown shape of voice model");
        let table = |name: &str, rows| {
            w.get(
                &format!("bert.embeddings.{name}_embeddings.weight"),
                &[rows, SMALL],
            )
        };
        let norm = |name: &str, width| -> Result<_> {
            Ok((
                w.get(&format!("bert.{name}.weight"), &[width])?,
                w.get(&format!("bert.{name}.bias"), &[width])?,
            ))
        };
        let layer = "encoder.albert_layer_groups.0.albert_layers.0";
        let part = |s: &str, rows, cols| Linear::load(w, &format!("bert.{layer}.{s}"), rows, cols);
        let mut places = table("position", b.max_position_embeddings)?;
        // Everything is the first of two texts.
        let kind = table("token_type", 2)?;
        places
            .chunks_exact_mut(SMALL)
            .for_each(|p| add(p, &kind[..SMALL]));
        Ok(Self {
            tables: [table("word", c.n_token)?, places],
            norm: norm("embeddings.LayerNorm", SMALL)?,
            widen: Linear::load(w, "bert.encoder.embedding_hidden_mapping_in", BERT, SMALL)?,
            parts: [
                part("attention.query", BERT, BERT)?,
                part("attention.key", BERT, BERT)?,
                part("attention.value", BERT, BERT)?,
                part("attention.dense", BERT, BERT)?,
                part("ffn", b.intermediate_size, BERT)?,
                part("ffn_output", BERT, b.intermediate_size)?,
            ],
            norms: [
                norm(&format!("{layer}.attention.LayerNorm"), BERT)?,
                norm(&format!("{layer}.full_layer_layer_norm"), BERT)?,
            ],
            layers: b.num_hidden_layers,
            heads: b.num_attention_heads,
        })
    }

    fn run(&self, ids: &[usize]) -> Vec<f32> {
        let even = |x: &mut [f32], n: &(Vec<f32>, Vec<f32>)| {
            layer_norm(x, n.0.len(), 1e-12);
            affine(x, &n.0, &n.1);
        };
        let mut x = rows(&self.tables[0], SMALL, ids.iter().copied());
        add(&mut x, &self.tables[1]);
        even(&mut x, &self.norm);
        let mut x = self.widen.run(&x);
        let [q, k, v, dense, up, down] = &self.parts;
        for _ in 0..self.layers {
            let all = |_| usize::MAX;
            let y = attention([&q.run(&x), &k.run(&x), &v.run(&x)], self.heads, BERT, all);
            add(&mut x, &dense.run(&y));
            even(&mut x, &self.norms[0]);
            let mut y = up.run(&x);
            for v in &mut y {
                // The published curve is this approximation, not the exact one.
                let t = std::f32::consts::FRAC_2_SQRT_PI * std::f32::consts::FRAC_1_SQRT_2;
                *v = 0.5 * *v * (1.0 + (t * (*v + 0.044_715 * v.powi(3))).tanh());
            }
            add(&mut x, &down.run(&y));
            even(&mut x, &self.norms[1]);
        }
        x
    }
}

fn rows(table: &[f32], width: usize, ids: impl Iterator<Item = usize>) -> Vec<f32> {
    ids.flat_map(|i| &table[i * width..(i + 1) * width])
        .copied()
        .collect()
}

/// Put columns next to each other. A single row is repeated.
fn beside<const N: usize>(parts: [(&[f32], usize); N]) -> Vec<f32> {
    let n = parts[0].0.len() / parts[0].1;
    let mut out = Vec::new();
    for t in 0..n {
        for (x, w) in parts {
            let t = if x.len() == w { 0 } else { t };
            out.extend(&x[t * w..(t + 1) * w]);
        }
    }
    out
}

type Letters = (Conv1d, Vec<f32>, Vec<f32>);

pub struct Speaker {
    vocab: HashMap<char, usize>,
    speller: Speller,
    voices: HashMap<String, Vec<f32>>,
    reader: Reader,
    from_reader: Linear,
    timing: Vec<(Lstm, Styled)>,
    timing_end: Lstm,
    durations: Linear,
    shared: Lstm,
    /// Pitch and loudness
    curves: [(Vec<Residual>, Conv1d); 2],
    table: Vec<f32>,
    letters: Vec<Letters>,
    letters_end: Lstm,
    curve_convs: [Conv1d; 2],
    short: Conv1d,
    blocks: Vec<Residual>,
    source: Linear,
    ups: Vec<Widen>,
    waves: Vec<Wave>,
    noise_convs: Vec<Conv1d>,
    noise_waves: Vec<Wave>,
    last: Conv1d,
    longest: usize,
}

impl Speaker {
    pub fn load(dir: &Path) -> Result<Self> {
        let config = std::fs::read(dir.join("config.json")).context("the model has no settings")?;
        let c: Config = serde_json::from_slice(&config).context("this is not a speaking model")?;
        ensure!(
            c.hidden_dim == WIDTH && c.style_dim == STYLE,
            "unknown shape of voice model"
        );
        let mut voices = HashMap::new();
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
            if path.extension().is_some_and(|e| e == "pt") {
                let w = Weights::open(&[&path])?;
                let only = w.names().next().context("the voice is empty")?.to_string();
                let s = w.stored(&only)?;
                ensure!(s.len() == 510 * 2 * STYLE, "the voice {name} is damaged");
                voices.insert(name.to_string(), s.all());
            }
        }
        ensure!(!voices.is_empty(), "the speaking model has no voices");
        let w = &Weights::open(&[&dir.join("kokoro-v1_0.pth")])?;
        let gen_ = "decoder.generator";
        let curve = |name: &str| -> Result<_> {
            let sizes = [(WIDTH, WIDTH), (WIDTH, WIDTH / 2), (WIDTH / 2, WIDTH / 2)];
            let blocks = sizes
                .iter()
                .enumerate()
                .map(|(i, (a, b))| Residual::load(w, &format!("predictor.{name}.{i}"), *a, *b))
                .collect::<Result<_>>()?;
            let last = conv(w, &format!("predictor.{name}_proj"), 1, WIDTH / 2, 1)?;
            Ok((blocks, last))
        };
        let halved = |name: &str| -> Result<_> { Ok(conv(w, name, 1, 1, 3)?.shaped(2, 1, 1)) };
        let mut blocks = vec![Residual::load(w, "decoder.encode", WIDTH + 2, 1024)?];
        for i in 0..4 {
            let out = if i == 3 { 512 } else { 1024 };
            let name = format!("decoder.decode.{i}");
            blocks.push(Residual::load(w, &name, 1024 + 2 + 64, out)?);
        }
        let widths = [256, 128];
        Ok(Self {
            reader: Reader::load(w, &c)?,
            from_reader: Linear::load(w, "bert_encoder", WIDTH, BERT)?,
            timing: (0..c.n_layer)
                .map(|i| {
                    let name = |j: usize| format!("predictor.text_encoder.lstms.{}", 2 * i + j);
                    Ok((
                        Lstm::load(w, &name(0), WIDTH + STYLE, WIDTH / 2)?,
                        Styled::load(w, &name(1), WIDTH)?,
                    ))
                })
                .collect::<Result<_>>()?,
            timing_end: Lstm::load(w, "predictor.lstm", WIDTH + STYLE, WIDTH / 2)?,
            durations: Linear::load(w, "predictor.duration_proj.linear_layer", c.max_dur, WIDTH)?,
            shared: Lstm::load(w, "predictor.shared", WIDTH + STYLE, WIDTH / 2)?,
            curves: [curve("F0")?, curve("N")?],
            table: w.get("text_encoder.embedding.weight", &[c.n_token, WIDTH])?,
            letters: (0..c.n_layer)
                .map(|i| {
                    let name = format!("text_encoder.cnn.{i}");
                    Ok((
                        conv(w, &format!("{name}.0"), WIDTH, WIDTH, 5)?,
                        w.get(&format!("{name}.1.gamma"), &[WIDTH])?,
                        w.get(&format!("{name}.1.beta"), &[WIDTH])?,
                    ))
                })
                .collect::<Result<_>>()?,
            letters_end: Lstm::load(w, "text_encoder.lstm", WIDTH, WIDTH / 2)?,
            curve_convs: [halved("decoder.F0_conv")?, halved("decoder.N_conv")?],
            short: conv(w, "decoder.asr_res.0", 64, WIDTH, 1)?,
            blocks,
            source: Linear::load(w, &format!("{gen_}.m_source.l_linear"), 1, 9)?,
            ups: vec![
                Widen::load(w, &format!("{gen_}.ups.0"), 512, 256, 10)?,
                Widen::load(w, &format!("{gen_}.ups.1"), 256, 128, 6)?,
            ],
            waves: (0..6)
                .map(|i| {
                    let k = [3, 7, 11][i % 3];
                    Wave::load(w, &format!("{gen_}.resblocks.{i}"), widths[i / 3], k)
                })
                .collect::<Result<_>>()?,
            noise_convs: vec![
                conv(w, &format!("{gen_}.noise_convs.0"), 256, FFT + 2, 12)?.shaped(6, 3, 1),
                conv(w, &format!("{gen_}.noise_convs.1"), 128, FFT + 2, 1)?,
            ],
            noise_waves: vec![
                Wave::load(w, &format!("{gen_}.noise_res.0"), 256, 7)?,
                Wave::load(w, &format!("{gen_}.noise_res.1"), 128, 11)?,
            ],
            last: conv(w, &format!("{gen_}.conv_post"), FFT + 2, 128, 7)?,
            longest: c.plbert.max_position_embeddings - 2,
            vocab: c.vocab,
            speller: Speller::load(dir)?,
            voices,
        })
    }

    /// Names such as `af_heart`: language, sex, name.
    pub fn voices(&self) -> Vec<&str> {
        let mut all: Vec<_> = self.voices.keys().map(String::as_str).collect();
        all.sort_unstable();
        all
    }

    /// The signs this model can read, out of a spelled text.
    pub fn ids(&self, spelled: &str) -> Vec<usize> {
        spelled
            .chars()
            .filter_map(|c| self.vocab.get(&c).copied())
            .collect()
    }

    /// Say a text. Speed 1 is normal; the voice decides the language.
    pub fn say(&self, text: &str, voice: &str, speed: f32) -> Result<Sound> {
        ensure!(
            (0.5..=2.0).contains(&speed),
            "the speed must be between 0.5 and 2"
        );
        let pack = self.voices.get(voice).with_context(|| {
            format!(
                "there is no voice {voice:?}; there are {}",
                self.voices().join(", ")
            )
        })?;
        let tongue = match voice.as_bytes().first() {
            Some(b'a') => Tongue::English,
            Some(b'h') => Tongue::Hindi,
            _ => anyhow::bail!("the language of the voice {voice} cannot be read yet"),
        };
        let spelled = self.speller.spell(text, tongue);
        let mut samples = Vec::new();
        for (i, piece) in pieces(&self.ids(&spelled), self.longest, &self.vocab)
            .iter()
            .enumerate()
        {
            let at = (piece.len() - 1).min(509) * 2 * STYLE;
            let sound = self.sound(piece, &pack[at..at + 2 * STYLE], speed, Some(i as u64 + 1));
            samples.extend(sound);
        }
        ensure!(!samples.is_empty(), "there is nothing to say in this text");
        Ok(Sound {
            rate: RATE,
            samples,
        })
    }

    /// Sound of the given signs. `noise` seeds the breathy part.
    pub fn sound(&self, ids: &[usize], voice: &[f32], speed: f32, noise: Option<u64>) -> Vec<f32> {
        let ids: Vec<usize> = [0].iter().chain(ids).chain(&[0]).copied().collect();
        let (timbre, style) = voice.split_at(STYLE);
        // How long every sign lasts
        let mut d = self.from_reader.run(&self.reader.run(&ids));
        d = beside([(&d, WIDTH), (style, STYLE)]);
        for (lstm, styled) in &self.timing {
            let mut x = lstm.run(&d);
            layer_norm(&mut x, WIDTH, 1e-5);
            styled.apply(&mut x, style);
            d = beside([(&x, WIDTH), (style, STYLE)]);
        }
        let lasts = self.durations.run(&self.timing_end.run(&d));
        let frames: Vec<usize> = lasts
            .chunks_exact(self.durations.rows)
            .enumerate()
            .flat_map(|(i, row)| {
                let sum: f32 = row.iter().map(|v| 1.0 / (1.0 + (-v).exp())).sum();
                let count = (sum / speed).round_ties_even().max(1.0) as usize;
                std::iter::repeat_n(i, count)
            })
            .collect();
        // Pitch and loudness over time
        let x = self
            .shared
            .run(&rows(&d, WIDTH + STYLE, frames.iter().copied()));
        let [pitch, loud] = [0, 1].map(|i| {
            let (blocks, last) = &self.curves[i];
            last.run(&blocks.iter().fold(x.clone(), |x, b| b.run(&x, style)))
        });
        // The letters themselves
        let mut t = rows(&self.table, WIDTH, ids.iter().copied());
        for (conv, scale, shift) in &self.letters {
            t = conv.run(&t);
            layer_norm(&mut t, WIDTH, 1e-5);
            affine(&mut t, scale, shift);
            leaky(&mut t, 0.2);
        }
        let t = rows(&self.letters_end.run(&t), WIDTH, frames.iter().copied());
        // Everything together
        let f = self.curve_convs[0].run(&pitch);
        let n = self.curve_convs[1].run(&loud);
        let short = self.short.run(&t);
        let mut x = self.blocks[0].run(&beside([(&t, WIDTH), (&f, 1), (&n, 1)]), timbre);
        for b in &self.blocks[1..] {
            x = b.run(
                &beside([(&x, 1024), (&short, 64), (&f, 1), (&n, 1)]),
                timbre,
            );
        }
        self.generate(x, timbre, &pitch, noise)
    }

    fn generate(
        &self,
        mut x: Vec<f32>,
        style: &[f32],
        pitch: &[f32],
        noise: Option<u64>,
    ) -> Vec<f32> {
        let hum = spectrum(&self.hum(pitch, noise));
        for i in 0..2 {
            leaky(&mut x, 0.1);
            let mut source = self.noise_convs[i].run(&hum);
            self.noise_waves[i].run(&mut source, style);
            x = self.ups[i].run(&x);
            if i == 1 {
                let second = x[128..256].to_vec();
                x.splice(0..0, second);
            }
            add(&mut x, &source);
            let mut sum = vec![0f32; x.len()];
            for w in &self.waves[3 * i..3 * i + 3] {
                let mut y = x.clone();
                w.run(&mut y, style);
                add(&mut sum, &y);
            }
            sum.iter_mut().for_each(|v| *v /= 3.0);
            x = sum;
        }
        leaky(&mut x, 0.01);
        let mut out = self.last.run(&x);
        for row in out.chunks_exact_mut(2 * BINS) {
            let (strength, phase) = row.split_at_mut(BINS);
            strength.iter_mut().for_each(|v| *v = v.exp());
            phase.iter_mut().for_each(|v| *v = v.sin());
        }
        unspectrum(&out)
    }

    /// The bare tone of the voice: the pitch with eight overtones and breath.
    fn hum(&self, pitch: &[f32], noise: Option<u64>) -> Vec<f32> {
        let mut turns = vec![[0f64; 9]; pitch.len()];
        let mut sum = [0f64; 9];
        for (turns, hz) in turns.iter_mut().zip(pitch) {
            for (k, sum) in sum.iter_mut().enumerate() {
                let step = f64::from(*hz) * (k + 1) as f64 / f64::from(RATE);
                *sum += step.rem_euclid(1.0);
            }
            *turns = sum;
        }
        let mut random = noise.map(Random);
        let mut waves = Vec::with_capacity(pitch.len() * FRAME * 9);
        for j in 0..pitch.len() * FRAME {
            let at = ((j as f64 + 0.5) / FRAME as f64 - 0.5).max(0.0);
            let first = at as usize;
            let second = (first + 1).min(pitch.len() - 1);
            let voiced = pitch[j / FRAME] > 10.0;
            for (a, b) in turns[first].iter().zip(&turns[second]) {
                let turn = (a + (b - a) * (at - first as f64)) * FRAME as f64;
                let tone = if voiced {
                    0.1 * (2.0 * PI * turn).sin()
                } else {
                    0.0
                };
                let breath = random.as_mut().map_or(0.0, Random::normal);
                let amount = if voiced { 0.003 } else { 0.1 / 3.0 };
                waves.push((tone + breath * amount) as f32);
            }
        }
        let mut out = self.source.run(&waves);
        out.iter_mut().for_each(|v| *v = v.tanh());
        out
    }
}

/// Window, cosine and sine of the short frames the sound is made of.
fn frame_tables() -> ([f64; FFT], [[f64; 2]; FFT]) {
    let turn = |i: usize| 2.0 * PI * i as f64 / FFT as f64;
    let mut wave = [[0.0; 2]; FFT];
    for (i, w) in wave.iter_mut().enumerate() {
        *w = [turn(i).cos(), turn(i).sin()];
    }
    // Exactly zero, so that the sign of a real number is not lost
    wave[0][1] = 0.0;
    wave[FFT / 2][1] = 0.0;
    (std::array::from_fn(|i| 0.5 - 0.5 * turn(i).cos()), wave)
}

/// Strength and phase of every tone in frames of 20 samples.
fn spectrum(x: &[f32]) -> Vec<f32> {
    let (window, wave) = frame_tables();
    let n = x.len() as isize;
    let count = x.len() / HOP + 1;
    let mut out = vec![0f32; count * 2 * BINS];
    out.par_chunks_exact_mut(2 * BINS)
        .enumerate()
        .for_each(|(t, row)| {
            let frame: [f64; FFT] = std::array::from_fn(|i| {
                let mut p = ((t * HOP + i) as isize - (FFT / 2) as isize).abs();
                if p >= n {
                    p = 2 * n - 2 - p;
                }
                f64::from(x[p as usize]) * window[i]
            });
            for b in 0..BINS {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, v) in frame.iter().enumerate() {
                    let [c, s] = wave[b * i % FFT];
                    re += v * c;
                    im += v * s;
                }
                row[b] = re.hypot(im) as f32;
                row[BINS + b] = (0.0 - im).atan2(re) as f32;
            }
        });
    out
}

/// The sound that has this spectrum.
fn unspectrum(x: &[f32]) -> Vec<f32> {
    let (window, wave) = frame_tables();
    let frames: Vec<[f64; FFT]> = x
        .par_chunks_exact(2 * BINS)
        .map(|row| {
            let tones: [[f64; 2]; BINS] = std::array::from_fn(|b| {
                let (strength, phase) = (f64::from(row[b]), f64::from(row[BINS + b]));
                [strength * phase.cos(), strength * phase.sin()]
            });
            std::array::from_fn(|i| {
                let sum: f64 = tones
                    .iter()
                    .enumerate()
                    .map(|(b, [re, im])| {
                        let twice = if b == 0 || b == BINS - 1 { 1.0 } else { 2.0 };
                        let [c, s] = wave[b * i % FFT];
                        twice * (re * c - im * s)
                    })
                    .sum();
                sum / FFT as f64 * window[i]
            })
        })
        .collect();
    let len = (frames.len() - 1) * HOP;
    let mut out = vec![[0f64; 2]; len + FFT];
    for (t, frame) in frames.iter().enumerate() {
        for (i, v) in frame.iter().enumerate() {
            out[t * HOP + i][0] += v;
            out[t * HOP + i][1] += window[i] * window[i];
        }
    }
    out[FFT / 2..FFT / 2 + len]
        .iter()
        .map(|[v, w]| (v / w) as f32)
        .collect()
}

/// Cut long texts after a sentence, a comma or a word.
fn pieces(ids: &[usize], longest: usize, vocab: &HashMap<char, usize>) -> Vec<Vec<usize>> {
    let is = |id: usize, signs: &str| signs.chars().any(|c| vocab.get(&c) == Some(&id));
    let mut out = Vec::new();
    let mut rest = ids;
    while !rest.is_empty() {
        let mut end = rest.len();
        // Very long pieces are read without life, so stop well before the limit.
        if end > longest.min(400) {
            let part = &rest[..longest.min(400)];
            end = [".!?…", ";:,—", " "]
                .iter()
                .find_map(|signs| {
                    // Inside a word a full stop belongs to a Hindi sound.
                    let ends =
                        |i: &usize| is(part[*i], signs) && (*signs == " " || is(rest[i + 1], " "));
                    (40..part.len()).rev().find(ends).map(|i| i + 1)
                })
                .unwrap_or(part.len());
        }
        let (now, later) = rest.split_at(end);
        let space = |v: &&usize| is(**v, " ");
        let now: Vec<usize> = now.iter().skip_while(space).copied().collect();
        if now.iter().any(|id| !is(*id, " .,;:!?…—\"“”()")) {
            out.push(now);
        }
        rest = later;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_survives_its_spectrum() {
        let x: Vec<f32> = (0..500).map(|i| (i as f32 * 0.7).sin() * 0.4).collect();
        let back = unspectrum(&spectrum(&x));
        assert_eq!(back.len(), x.len());
        for (a, b) in x.iter().zip(&back) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn long_texts_are_cut_after_sentences() {
        let vocab: HashMap<char, usize> = [(' ', 1), ('.', 2), ('a', 3), (',', 4)].into();
        let sentence = [vec![3; 98], vec![2, 1]].concat();
        let all = pieces(&sentence.repeat(9), 510, &vocab);
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|p| p.len() <= 400 && p[0] == 3));
        assert!(pieces(&[1, 2, 1], 510, &vocab).is_empty());
        assert_eq!(pieces(&[3; 1000], 510, &vocab).len(), 3);
    }
}

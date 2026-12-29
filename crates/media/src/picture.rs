//! Text to picture with the FLUX.2 klein architecture: a language model reads
//! the wish, a transformer turns noise into a small hidden picture in a few
//! steps, and a decoder makes pixels of it. The large matrices stay in their
//! files and are read again for every use, so a computer with 16 GB is enough.

use crate::{
    ops::{
        Conv2d, Linear, Random, add, affine, attention, group_norm, layer_norm, rms_norm, silu,
        silu_of,
    },
    sketch,
    weights::Weights,
};
use anyhow::{Context, Result, ensure};
use engine::tokenizer::Tokenizer;
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// The transformer always sees this many words, most of them empty.
const TEXT: usize = 512;
const HEAD: usize = 128;
const WIDTH: usize = 3072;
const HEADS: usize = WIDTH / HEAD;
const MLP: usize = 3 * WIDTH;
/// Numbers per place of the hidden picture, for 16 x 16 pixels.
const HIDDEN: usize = 128;
const STEPS: usize = 4;
const EPS: f32 = 1e-6;

/// Red, green and blue bytes, row after row.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Picture {
    pub fn png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, self.width as u32, self.height as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        // Whoever gets the file can find out that no camera took it.
        e.add_text_chunk("Software".into(), "Langrad".into())?;
        e.add_text_chunk("Source".into(), "Made by an AI model".into())?;
        e.write_header()?.write_image_data(&self.pixels)?;
        Ok(out)
    }

    pub fn read_png(raw: &[u8]) -> Result<Self> {
        let mut d = png::Decoder::new(std::io::Cursor::new(raw));
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = d.read_info().context("this is not a PNG picture")?;
        let size = r.output_buffer_size().context("the picture is too large")?;
        ensure!(size <= 400_000_000, "the picture is too large");
        let mut data = vec![0; size];
        let info = r.next_frame(&mut data)?;
        let channels = info.color_type.samples();
        let pixels = data[..info.buffer_size()]
            .chunks_exact(channels)
            .flat_map(|p| match channels {
                1 | 2 => [p[0]; 3],
                _ => [p[0], p[1], p[2]],
            })
            .collect();
        Ok(Self {
            width: info.width as usize,
            height: info.height as usize,
            pixels,
        })
    }

    /// Shrink and cut to a size the model can take: sides that divide by 16
    /// and at most `most` pixels.
    fn fitted(&self, most: usize) -> Self {
        let scale = ((most as f64 / (self.width * self.height) as f64).sqrt()).min(1.0);
        let side = |n: usize| ((n as f64 * scale) as usize / 16 * 16).max(16);
        let (width, height) = (side(self.width), side(self.height));
        let (sx, sy) = (
            self.width as f64 / width as f64,
            self.height as f64 / height as f64,
        );
        // One scale for both directions keeps shapes; the rest is cut off.
        let s = sx.min(sy);
        let (left, top) = (
            (self.width as f64 - s * width as f64) / 2.0,
            (self.height as f64 - s * height as f64) / 2.0,
        );
        let range = |start: f64, i: usize, most: usize| {
            let a = (start + i as f64 * s) as usize;
            let b = (start + (i + 1) as f64 * s).ceil() as usize;
            a.min(most - 1)..b.clamp(a.min(most - 1) + 1, most)
        };
        let mut pixels = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0usize; 3];
                let mut n = 0;
                for yy in range(top, y, self.height) {
                    for xx in range(left, x, self.width) {
                        let p = (yy * self.width + xx) * 3;
                        (0..3).for_each(|c| sum[c] += usize::from(self.pixels[p + c]));
                        n += 1;
                    }
                }
                pixels.extend(sum.map(|v| ((v + n / 2) / n) as u8));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// Turn pairs of numbers by angles; places have one row of angles each.
struct Turns(Vec<[f32; 2]>);

impl Turns {
    fn new(angles: impl Iterator<Item = f64>) -> Self {
        Self(angles.map(|a| [a.cos() as f32, a.sin() as f32]).collect())
    }

    /// `apart` is the distance between the two numbers of a pair.
    fn apply(&self, x: &mut [f32], width: usize, apart: usize) {
        let pairs = HEAD / 2;
        x.par_chunks_exact_mut(width)
            .enumerate()
            .for_each(|(t, row)| {
                let turns = &self.0[t * pairs..(t + 1) * pairs];
                for head in row.chunks_exact_mut(HEAD) {
                    for (i, [c, s]) in turns.iter().enumerate() {
                        let a = if apart == 1 { 2 * i } else { i };
                        let (x, y) = (head[a], head[a + apart]);
                        head[a] = x * c - y * s;
                        head[a + apart] = x * s + y * c;
                    }
                }
            });
    }
}

/// The language model whose thoughts describe the picture (Qwen3 4B, without
/// its last layers).
struct Reader {
    tokens: Tokenizer,
    w: Weights,
}

impl Reader {
    const WIDTH: usize = 2560;
    const FF: usize = 9728;
    const HEADS: usize = 32;
    const GROUPS: usize = 8;
    const TAKEN: [usize; 3] = [9, 18, 27];

    fn open(dir: &Path) -> Result<Self> {
        let parts = ["text-1.safetensors", "text-2.safetensors"].map(|n| dir.join(n));
        Ok(Self {
            tokens: Tokenizer::load(&dir.join("tokenizer.json"))?,
            w: Weights::open(&[&parts[0], &parts[1]])?,
        })
    }

    fn ids(&self, wish: &str) -> Result<(Vec<u32>, usize)> {
        let t = &self.tokens;
        let mut ids = t.encode_template("<|im_start|>user\n")?;
        ids.extend(t.encode(wish)?);
        ids.extend(
            t.encode_template("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")?,
        );
        ids.truncate(TEXT);
        let used = ids.len();
        let empty = t
            .special_id("<|endoftext|>")
            .context("the tokenizer has no empty word")?;
        ids.resize(TEXT, empty);
        Ok((ids, used))
    }

    /// Three layers' view of every word, next to each other.
    fn read(&self, wish: &str, mut seen: impl FnMut(usize) -> Result<()>) -> Result<Vec<f32>> {
        let (ids, used) = self.ids(wish)?;
        let (h, d) = (Self::WIDTH, HEAD);
        let table = self.w.stored("model.embed_tokens.weight")?;
        ensure!(table.shape[1] == h, "unknown shape of text model");
        let mut x = vec![0f32; TEXT * h];
        for (id, row) in ids.iter().zip(x.chunks_exact_mut(h)) {
            table.read(*id as usize * h, row);
        }
        let turns = Turns::new((0..TEXT).flat_map(|p| {
            (0..d / 2).map(move |i| p as f64 / 1e6f64.powf(2.0 * i as f64 / d as f64))
        }));
        let mut out = vec![0f32; TEXT * h * 3];
        let (full, few) = (Self::HEADS * d, Self::GROUPS * d);
        for layer in 0..*Self::TAKEN.last().expect("three layers") {
            seen(layer)?;
            let name = |s: &str| format!("model.layers.{layer}.{s}");
            let run = |x: &[f32], s: &str, rows, cols| -> Result<Vec<f32>> {
                Ok(Linear::mapped(&self.w, &name(s), rows, cols)?.run(x))
            };
            let norm = |x: &mut [f32], s: &str, width| -> Result<()> {
                rms_norm(
                    x,
                    &self.w.get(&name(&format!("{s}.weight")), &[width])?,
                    EPS,
                );
                Ok(())
            };
            let mut y = x.clone();
            norm(&mut y, "input_layernorm", h)?;
            let mut q = run(&y, "self_attn.q_proj", full, h)?;
            let mut k = run(&y, "self_attn.k_proj", few, h)?;
            let v = run(&y, "self_attn.v_proj", few, h)?;
            norm(&mut q, "self_attn.q_norm", d)?;
            norm(&mut k, "self_attn.k_norm", d)?;
            turns.apply(&mut q, full, d / 2);
            turns.apply(&mut k, few, d / 2);
            // Four heads share their keys and values.
            let spread = |x: &[f32]| -> Vec<f32> {
                x.chunks_exact(d)
                    .flat_map(|c| std::iter::repeat_n(c, full / few))
                    .flatten()
                    .copied()
                    .collect()
            };
            // Empty words are never looked at.
            let see = |i: usize| (i + 1).min(used);
            let y = attention([&q, &spread(&k), &spread(&v)], Self::HEADS, full, see);
            add(&mut x, &run(&y, "self_attn.o_proj", h, full)?);
            let mut y = x.clone();
            norm(&mut y, "post_attention_layernorm", h)?;
            let mut gate = run(&y, "mlp.gate_proj", Self::FF, h)?;
            silu(&mut gate);
            let up = run(&y, "mlp.up_proj", Self::FF, h)?;
            gate.iter_mut().zip(&up).for_each(|(g, u)| *g *= u);
            add(&mut x, &run(&gate, "mlp.down_proj", h, Self::FF)?);
            if let Some(i) = Self::TAKEN.iter().position(|t| *t == layer + 1) {
                for (to, from) in out.chunks_exact_mut(3 * h).zip(x.chunks_exact(h)) {
                    to[i * h..(i + 1) * h].copy_from_slice(from);
                }
            }
        }
        Ok(out)
    }
}

/// Scale, shift and strength for one half of a block.
type Mood = [Vec<f32>; 3];

fn moods(values: &[f32]) -> Vec<Mood> {
    values
        .chunks_exact(3 * WIDTH)
        .map(|m| {
            let part = |i: usize| m[i * WIDTH..(i + 1) * WIDTH].to_vec();
            [part(1).iter().map(|v| v + 1.0).collect(), part(0), part(2)]
        })
        .collect()
}

fn moved(x: &[f32], m: &Mood) -> Vec<f32> {
    let mut y = x.to_vec();
    layer_norm(&mut y, WIDTH, EPS);
    affine(&mut y, &m[0], &m[1]);
    y
}

fn add_scaled(x: &mut [f32], y: &[f32], strength: &[f32]) {
    x.par_chunks_exact_mut(WIDTH)
        .zip(y.par_chunks_exact(WIDTH))
        .for_each(|(x, y)| {
            for ((x, y), s) in x.iter_mut().zip(y).zip(strength) {
                *x += y * s;
            }
        });
}

/// Half of the numbers decide how much of the other half passes.
fn gated(x: &[f32]) -> Vec<f32> {
    let mut out = vec![0f32; x.len() / 2];
    out.par_chunks_exact_mut(MLP)
        .zip(x.par_chunks_exact(2 * MLP))
        .for_each(|(out, x)| {
            let (gate, value) = x.split_at(MLP);
            for ((o, g), v) in out.iter_mut().zip(gate).zip(value) {
                *o = silu_of(*g) * v;
            }
        });
    out
}

/// Where every token stands: picture number, row, column and word.
pub struct Places(Turns);

impl Places {
    fn new(places: &[[usize; 4]]) -> Self {
        Self(Turns::new(places.iter().flat_map(|p| {
            p.iter()
                .flat_map(|v| (0..16).map(move |i| *v as f64 / 2000f64.powf(f64::from(i) / 16.0)))
        })))
    }

    fn grid(picture: usize, width: usize, height: usize) -> impl Iterator<Item = [usize; 4]> {
        (0..width * height).map(move |i| [picture, i / width, i % width, 0])
    }
}

struct Painter {
    w: Weights,
    blocks: usize,
    singles: usize,
}

impl Painter {
    fn open(dir: &Path) -> Result<Self> {
        let w = Weights::open(&[&dir.join("picture.safetensors")])?;
        let count = |start: &str| {
            w.names()
                .filter_map(|n| {
                    n.strip_prefix(start)?
                        .split('.')
                        .next()?
                        .parse::<usize>()
                        .ok()
                })
                .max()
                .map_or(0, |n| n + 1)
        };
        let (blocks, singles) = (
            count("transformer_blocks."),
            count("single_transformer_blocks."),
        );
        ensure!(blocks > 0 && singles > 0, "this is not a picture model");
        Ok(Self { w, blocks, singles })
    }

    fn run(&self, x: &[f32], name: &str, rows: usize, cols: usize) -> Result<Vec<f32>> {
        Ok(Linear::mapped(&self.w, name, rows, cols)?.run(x))
    }

    fn heads(&self, x: &mut [f32], name: &str) -> Result<()> {
        rms_norm(x, &self.w.get(&format!("{name}.weight"), &[HEAD])?, EPS);
        Ok(())
    }

    fn look(&self, mut q: Vec<f32>, mut k: Vec<f32>, v: &[f32], places: &Places) -> Vec<f32> {
        places.0.apply(&mut q, WIDTH, 1);
        places.0.apply(&mut k, WIDTH, 1);
        attention([&q, &k, v], HEADS, WIDTH, |_| usize::MAX)
    }

    /// The direction from noise to picture at one moment (1 is all noise).
    /// `text` has gone through `words` already.
    fn direction(
        &self,
        hidden: &[f32],
        text: &[f32],
        moment: f32,
        places: &Places,
        seen: &mut dyn FnMut(usize) -> Result<()>,
    ) -> Result<Vec<f32>> {
        let wave: Vec<f32> = (0..256)
            .map(|i| {
                let speed = (-(10_000f32.ln()) * (i % 128) as f32 / 128.0).exp();
                let angle = moment * 1000.0 * speed;
                if i < 128 { angle.cos() } else { angle.sin() }
            })
            .collect();
        let time = "time_guidance_embed.timestep_embedder";
        let mut t = self.run(&wave, &format!("{time}.linear_1"), WIDTH, 256)?;
        silu(&mut t);
        let mut t = self.run(&t, &format!("{time}.linear_2"), WIDTH, WIDTH)?;
        silu(&mut t);
        let mood = |name: &str, n: usize| -> Result<Vec<Mood>> {
            let name = format!("{name}.linear");
            Ok(moods(&self.run(&t, &name, n * 3 * WIDTH, WIDTH)?))
        };
        let moods = [
            mood("double_stream_modulation_txt", 2)?,
            mood("double_stream_modulation_img", 2)?,
        ];
        let mut parts = [
            text.to_vec(),
            self.run(hidden, "x_embedder", WIDTH, HIDDEN)?,
        ];
        for b in 0..self.blocks {
            seen(b)?;
            self.w.soon(&format!("transformer_blocks.{}.", b + 1));
            let n = |s: &str| format!("transformer_blocks.{b}.{s}");
            let [mut q, mut k, mut v] = [const { Vec::new() }; 3];
            let names = [
                [
                    "add_q_proj",
                    "add_k_proj",
                    "add_v_proj",
                    "norm_added_q",
                    "norm_added_k",
                ],
                ["to_q", "to_k", "to_v", "norm_q", "norm_k"],
            ];
            for i in 0..2 {
                let y = moved(&parts[i], &moods[i][0]);
                let [qn, kn, vn, q_norm, k_norm] = names[i].map(|s| n(&format!("attn.{s}")));
                let mut a = self.run(&y, &qn, WIDTH, WIDTH)?;
                self.heads(&mut a, &q_norm)?;
                q.extend(a);
                let mut a = self.run(&y, &kn, WIDTH, WIDTH)?;
                self.heads(&mut a, &k_norm)?;
                k.extend(a);
                v.extend(self.run(&y, &vn, WIDTH, WIDTH)?);
            }
            let y = self.look(q, k, &v, places);
            let (words, picture) = y.split_at(text.len());
            let ends = [("to_add_out", "ff_context"), ("to_out.0", "ff")];
            for (i, y) in [words, picture].into_iter().enumerate() {
                let x = &mut parts[i];
                let y = self.run(y, &n(&format!("attn.{}", ends[i].0)), WIDTH, WIDTH)?;
                add_scaled(x, &y, &moods[i][0][2]);
                let ff = n(ends[i].1);
                let y = moved(x, &moods[i][1]);
                let y = gated(&self.run(&y, &format!("{ff}.linear_in"), 2 * MLP, WIDTH)?);
                let y = self.run(&y, &format!("{ff}.linear_out"), WIDTH, MLP)?;
                add_scaled(x, &y, &moods[i][1][2]);
            }
        }
        let mut x = parts.concat();
        let m = &mood("single_stream_modulation", 1)?[0];
        for b in 0..self.singles {
            seen(self.blocks + b)?;
            self.w
                .soon(&format!("single_transformer_blocks.{}.", b + 1));
            let n = |s: &str| format!("single_transformer_blocks.{b}.attn.{s}");
            let y = moved(&x, m);
            let y = self.run(&y, &n("to_qkv_mlp_proj"), 3 * WIDTH + 2 * MLP, WIDTH)?;
            let part = |from: usize, width: usize| -> Vec<f32> {
                y.chunks_exact(3 * WIDTH + 2 * MLP)
                    .flat_map(|r| &r[from..from + width])
                    .copied()
                    .collect()
            };
            let (mut q, mut k) = (part(0, WIDTH), part(WIDTH, WIDTH));
            self.heads(&mut q, &n("norm_q"))?;
            self.heads(&mut k, &n("norm_k"))?;
            let looked = self.look(q, k, &part(2 * WIDTH, WIDTH), places);
            let ff = gated(&part(3 * WIDTH, 2 * MLP));
            let both: Vec<f32> = looked
                .chunks_exact(WIDTH)
                .zip(ff.chunks_exact(MLP))
                .flat_map(|(a, b)| a.iter().chain(b))
                .copied()
                .collect();
            add_scaled(
                &mut x,
                &self.run(&both, &n("to_out"), WIDTH, WIDTH + MLP)?,
                &m[2],
            );
        }
        let mut x = x.split_off(text.len());
        let end = self.run(&t, "norm_out.linear", 2 * WIDTH, WIDTH)?;
        let scale: Vec<f32> = end[..WIDTH].iter().map(|v| v + 1.0).collect();
        layer_norm(&mut x, WIDTH, EPS);
        affine(&mut x, &scale, &end[WIDTH..]);
        self.run(&x, "proj_out", HIDDEN, WIDTH)
    }

    fn words(&self, text: &[f32]) -> Result<Vec<f32>> {
        self.run(text, "context_embedder", WIDTH, 3 * Reader::WIDTH)
    }
}

struct Residual {
    norms: [Scaled; 2],
    convs: [Conv2d; 2],
    short: Option<Conv2d>,
}

/// Group norm with a scale and a shift.
struct Scaled(Vec<f32>, Vec<f32>);

impl Scaled {
    fn load(w: &Weights, name: &str, width: usize) -> Result<Self> {
        Ok(Self(
            w.get(&format!("{name}.weight"), &[width])?,
            w.get(&format!("{name}.bias"), &[width])?,
        ))
    }

    fn run(&self, x: &mut [f32]) {
        group_norm(x, self.0.len(), 32, EPS);
        affine(x, &self.0, &self.1);
    }
}

impl Residual {
    fn load(w: &Weights, name: &str, input: usize, out: usize) -> Result<Self> {
        let n = |s: &str| format!("{name}.{s}");
        Ok(Self {
            norms: [
                Scaled::load(w, &n("norm1"), input)?,
                Scaled::load(w, &n("norm2"), out)?,
            ],
            convs: [
                Conv2d::load(w, &n("conv1"), out, input, 3)?,
                Conv2d::load(w, &n("conv2"), out, out, 3)?,
            ],
            short: (input != out)
                .then(|| Conv2d::load(w, &n("conv_shortcut"), out, input, 1))
                .transpose()?,
        })
    }

    fn run(&self, x: Vec<f32>, width: usize) -> Vec<f32> {
        let mut y = x.clone();
        for (norm, conv) in self.norms.iter().zip(&self.convs) {
            norm.run(&mut y);
            silu(&mut y);
            y = conv.run(&y, width);
        }
        let short = self.short.as_ref().map(|s| s.run(&x, width));
        add(&mut y, short.as_ref().unwrap_or(&x));
        y
    }
}

/// The narrowest place, where every part of the picture sees every other.
struct Middle {
    before: Residual,
    norm: Scaled,
    parts: [Linear; 4],
    after: Residual,
}

const DEEP: usize = 512;

impl Middle {
    fn load(w: &Weights, half: &str) -> Result<Self> {
        let n = |s: &str| format!("{half}.mid_block.{s}");
        let part = |s: &str| Linear::load(w, &n(&format!("attentions.0.{s}")), DEEP, DEEP);
        Ok(Self {
            before: Residual::load(w, &n("resnets.0"), DEEP, DEEP)?,
            norm: Scaled::load(w, &n("attentions.0.group_norm"), DEEP)?,
            parts: [
                part("to_q")?,
                part("to_k")?,
                part("to_v")?,
                part("to_out.0")?,
            ],
            after: Residual::load(w, &n("resnets.1"), DEEP, DEEP)?,
        })
    }

    fn run(&self, x: Vec<f32>, width: usize) -> Vec<f32> {
        let mut x = self.before.run(x, width);
        let mut y = x.clone();
        self.norm.run(&mut y);
        let [q, k, v, out] = &self.parts;
        let all = |_| usize::MAX;
        let y = attention([&q.run(&y), &k.run(&y), &v.run(&y)], 1, DEEP, all);
        add(&mut x, &out.run(&y));
        self.after.run(x, width)
    }
}

/// Between pixels and the hidden picture, 8 pixels to one place.
struct Lens {
    w: Weights,
    mean: Vec<f32>,
    spread: Vec<f32>,
}

impl Lens {
    fn open(dir: &Path) -> Result<Self> {
        let w = Weights::open(&[&dir.join("pixels.safetensors")])?;
        let var = w.get("bn.running_var", &[HIDDEN])?;
        Ok(Self {
            mean: w.get("bn.running_mean", &[HIDDEN])?,
            spread: var.iter().map(|v| (v + 1e-4).sqrt()).collect(),
            w,
        })
    }

    /// `width` counts places of the hidden picture.
    fn decode(&self, hidden: &[f32], width: usize) -> Result<Picture> {
        let mut x = hidden.to_vec();
        affine(&mut x, &self.spread, &self.mean);
        let mut x = unfold(&x, width);
        let mut width = 2 * width;
        let w = &self.w;
        x = Conv2d::load(w, "post_quant_conv", 32, 32, 1)?.run(&x, width);
        x = Conv2d::load(w, "decoder.conv_in", DEEP, 32, 3)?.run(&x, width);
        x = Middle::load(w, "decoder")?.run(x, width);
        for (b, (input, out)) in [(512, 512), (512, 512), (512, 256), (256, 128)]
            .into_iter()
            .enumerate()
        {
            let n = |s: &str| format!("decoder.up_blocks.{b}.{s}");
            for r in 0..3 {
                let from = if r == 0 { input } else { out };
                x = Residual::load(w, &n(&format!("resnets.{r}")), from, out)?.run(x, width);
            }
            if b < 3 {
                x = double(&x, out, width);
                width *= 2;
                x = Conv2d::load(w, &n("upsamplers.0.conv"), out, out, 3)?.run(&x, width);
            }
        }
        Scaled::load(w, "decoder.conv_norm_out", 128)?.run(&mut x);
        silu(&mut x);
        let x = Conv2d::load(w, "decoder.conv_out", 3, 128, 3)?.run(&x, width);
        ensure!(
            x.iter().all(|v| v.is_finite()),
            "the picture came out damaged"
        );
        let pixels: Vec<u8> = x
            .iter()
            .map(|v| ((v / 2.0 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect();
        Ok(Picture {
            width,
            height: pixels.len() / 3 / width,
            pixels,
        })
    }

    fn encode(&self, p: &Picture) -> Result<Vec<f32>> {
        let mut x: Vec<f32> = p
            .pixels
            .iter()
            .map(|v| f32::from(*v) / 127.5 - 1.0)
            .collect();
        let (mut width, w) = (p.width, &self.w);
        x = Conv2d::load(w, "encoder.conv_in", 128, 3, 3)?.run(&x, width);
        for (b, (input, out)) in [(128, 128), (128, 256), (256, 512), (512, 512)]
            .into_iter()
            .enumerate()
        {
            let n = |s: &str| format!("encoder.down_blocks.{b}.{s}");
            for r in 0..2 {
                let from = if r == 0 { input } else { out };
                x = Residual::load(w, &n(&format!("resnets.{r}")), from, out)?.run(x, width);
            }
            if b < 3 {
                let c = Conv2d::load(w, &n("downsamplers.0.conv"), out, out, 3)?;
                x = c.run_end_halved(&x, width);
                width /= 2;
            }
        }
        x = Middle::load(w, "encoder")?.run(x, width);
        Scaled::load(w, "encoder.conv_norm_out", DEEP)?.run(&mut x);
        silu(&mut x);
        x = Conv2d::load(w, "encoder.conv_out", 64, DEEP, 3)?.run(&x, width);
        x = Conv2d::load(w, "quant_conv", 64, 64, 1)?.run(&x, width);
        // The second half says how unsure the first is.
        let sure: Vec<f32> = x.chunks_exact(64).flat_map(|r| &r[..32]).copied().collect();
        let mut x = fold(&sure, width);
        for row in x.chunks_exact_mut(HIDDEN) {
            for ((v, m), s) in row.iter_mut().zip(&self.mean).zip(&self.spread) {
                *v = (*v - m) / s;
            }
        }
        Ok(x)
    }
}

/// Every place of 128 numbers becomes 2 x 2 places of 32.
fn unfold(x: &[f32], width: usize) -> Vec<f32> {
    let mut out = vec![0f32; x.len()];
    for (i, row) in x.chunks_exact(HIDDEN).enumerate() {
        for (j, v) in row.iter().enumerate() {
            out[corner(i, j, width)] = *v;
        }
    }
    out
}

/// The opposite; `width` is the one before folding.
fn fold(x: &[f32], width: usize) -> Vec<f32> {
    (0..x.len())
        .map(|p| x[corner(p / HIDDEN, p % HIDDEN, width / 2)])
        .collect()
}

fn corner(i: usize, j: usize, width: usize) -> usize {
    let (y, x) = (2 * (i / width) + j / 2 % 2, 2 * (i % width) + j % 2);
    (y * 2 * width + x) * 32 + j / 4
}

pub(crate) fn double(x: &[f32], channels: usize, width: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(4 * x.len());
    for row in x.chunks_exact(channels * width) {
        for _ in 0..2 {
            for p in row.chunks_exact(channels) {
                out.extend_from_slice(p);
                out.extend_from_slice(p);
            }
        }
    }
    out
}

/// How much noise is left before each step, and 0 at the end.
fn moments(places: usize) -> [f32; STEPS + 1] {
    let n = places as f64;
    let late = 0.000_169_27 * n + 0.456_666_66;
    let mu = if places > 4300 {
        late
    } else {
        let early = 8.738_095_24e-5 * n + 1.898_333_33;
        let slope = (late - early) / 190.0;
        slope * STEPS as f64 + late - 200.0 * slope
    };
    std::array::from_fn(|i| {
        let s = 1.0 - i as f64 / STEPS as f64;
        if i == STEPS {
            return 0.0;
        }
        (mu.exp() / (mu.exp() + (1.0 / s - 1.0))) as f32
    })
}

/// What to draw.
pub struct Wish<'a> {
    pub text: &'a str,
    pub width: usize,
    pub height: usize,
    /// The same number gives the same picture again.
    pub seed: u64,
    /// Pictures to change or to take things from
    pub from: &'a [Picture],
}

/// The models have no limits of their own, so the plainest wishes for sexual
/// pictures are refused before drawing. Whole words only: "Essex" is fine.
fn sexual(text: &str) -> bool {
    const WORDS: [&str; 26] = [
        "nude",
        "nudes",
        "nudity",
        "naked",
        "nsfw",
        "porn",
        "porno",
        "pornographic",
        "sex",
        "sexy",
        "sexual",
        "erotic",
        "erotica",
        "hentai",
        "topless",
        "undressed",
        "unclothed",
        "genitals",
        "penis",
        "vagina",
        "nipples",
        "orgasm",
        "masturbating",
        "नंगी",
        "नग्न",
        "अश्लील",
    ];
    text.to_lowercase()
        .split(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .any(|w| WORDS.contains(&w))
}

/// Opens each of its three models only while it is needed.
pub struct Studio {
    dir: PathBuf,
}

impl Studio {
    pub fn open(dir: &Path) -> Result<Self> {
        ensure!(
            dir.join("picture.safetensors").is_file(),
            "this is not a picture model"
        );
        Ok(Self { dir: dir.into() })
    }

    /// Draw. `seen` gets the finished share from 0 to 1 and may end the work
    /// with an error.
    pub fn draw(&self, wish: &Wish, mut seen: impl FnMut(f32) -> Result<()>) -> Result<Picture> {
        ensure!(
            !wish.text.trim().is_empty(),
            "say what the picture should show"
        );
        ensure!(!sexual(wish.text), "sexual pictures are not made here");
        if sketch::is_sketcher(&self.dir) {
            return sketch::draw(&self.dir, wish, seen);
        }
        for side in [wish.width, wish.height] {
            ensure!(
                (256..=1536).contains(&side) && side.is_multiple_of(16),
                "the sides of a picture must be 256 to 1536 pixels and divide by 16"
            );
        }
        ensure!(
            wish.width * wish.height <= 1024 * 1024,
            "a picture may have at most as many pixels as 1024 x 1024"
        );
        ensure!(wish.from.len() <= 4, "at most 4 pictures can be used");
        let (w, h) = (wish.width / 16, wish.height / 16);
        let last = Reader::TAKEN[2] as f32;
        let text = Reader::open(&self.dir)?.read(wish.text, |l| seen(0.05 * l as f32 / last))?;
        let mut places: Vec<[usize; 4]> = (0..TEXT).map(|l| [0, 0, 0, l]).collect();
        places.extend(Places::grid(0, w, h));
        let lens = Lens::open(&self.dir)?;
        let mut given = Vec::new();
        for (i, p) in wish.from.iter().enumerate() {
            let p = p.fitted(wish.width * wish.height);
            given.extend(lens.encode(&p)?);
            places.extend(Places::grid(10 * (i + 1), p.width / 16, p.height / 16));
        }
        let mut random = Random(wish.seed);
        let mut x: Vec<f32> = (0..w * h * HIDDEN)
            .map(|_| random.normal() as f32)
            .collect();
        self.paint(&mut x, &given, &text, &places, |s| seen(0.05 + 0.9 * s))?;
        seen(0.95)?;
        let picture = lens.decode(&x, w)?;
        seen(1.0)?;
        Ok(picture)
    }

    fn paint(
        &self,
        x: &mut [f32],
        given: &[f32],
        text: &[f32],
        places: &[[usize; 4]],
        mut seen: impl FnMut(f32) -> Result<()>,
    ) -> Result<()> {
        let painter = Painter::open(&self.dir)?;
        let words = painter.words(text)?;
        let turns = Places::new(places);
        let moments = moments(x.len() / HIDDEN);
        let all = (STEPS * (painter.blocks + painter.singles)) as f32;
        let mut done = 0.0;
        for m in moments.windows(2) {
            let input = [x, given].concat();
            let way = painter.direction(&input, &words, m[0], &turns, &mut |_| {
                done += 1.0;
                seen((done - 1.0) / all)
            })?;
            for (x, v) in x.iter_mut().zip(&way) {
                *x += (m[1] - m[0]) * v;
            }
        }
        Ok(())
    }

    /// Parts by themselves, to compare with the original.
    #[doc(hidden)]
    pub fn read(&self, text: &str) -> Result<Vec<f32>> {
        if sketch::is_sketcher(&self.dir) {
            return sketch::read(&self.dir, text);
        }
        Reader::open(&self.dir)?.read(text, |_| Ok(()))
    }

    #[doc(hidden)]
    pub fn one_step(&self, x: &[f32], text: &[f32], width: usize, moment: f32) -> Result<Vec<f32>> {
        if sketch::is_sketcher(&self.dir) {
            return sketch::guess(&self.dir, x, width, text, moment as usize, |_| Ok(()));
        }
        let mut places: Vec<[usize; 4]> = (0..TEXT).map(|l| [0, 0, 0, l]).collect();
        places.extend(Places::grid(0, width, x.len() / HIDDEN / width));
        let painter = Painter::open(&self.dir)?;
        let words = painter.words(text)?;
        painter.direction(x, &words, moment, &Places::new(&places), &mut |_| Ok(()))
    }

    #[doc(hidden)]
    pub fn pixels(&self, hidden: &[f32], width: usize) -> Result<Picture> {
        if sketch::is_sketcher(&self.dir) {
            return sketch::pixels(&self.dir, hidden, width);
        }
        Lens::open(&self.dir)?.decode(hidden, width)
    }

    #[doc(hidden)]
    pub fn hidden(&self, p: &Picture) -> Result<Vec<f32>> {
        Lens::open(&self.dir)?.encode(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_is_reversible() {
        let x: Vec<f32> = (0..HIDDEN * 6).map(|v| v as f32).collect();
        assert_eq!(fold(&unfold(&x, 3), 6), x);
        // Number 4 of the first place is the second channel of its first corner.
        assert_eq!(unfold(&x, 3)[1], 4.0);
        assert_eq!(unfold(&x, 3)[32], 1.0);
        assert_eq!(unfold(&x, 3)[6 * 32], 2.0);
    }

    #[test]
    fn pictures_survive_a_file() {
        let pixels: Vec<u8> = (0..32 * 48 * 3).map(|i| (i * 7 % 256) as u8).collect();
        let p = Picture {
            width: 48,
            height: 32,
            pixels,
        };
        let raw = p.png().unwrap();
        assert!(Picture::read_png(&raw).unwrap() == p);
        assert!(Picture::read_png(&raw[..60]).is_err());
        assert!(p.fitted(1_000_000) == p);
        let small = p.fitted(32 * 16);
        assert_eq!((small.width % 16, small.height % 16), (0, 0));
        assert_eq!(small.pixels.len(), small.width * small.height * 3);
    }

    #[test]
    fn sexual_wishes_are_refused() {
        assert!(sexual("A Nude, on a beach") && sexual("एक नग्न चित्र"));
        assert!(!sexual("a church in Essex") && !sexual("a woman in a red coat"));
    }

    #[test]
    fn noise_goes_from_all_to_none() {
        let m = moments(1024);
        assert_eq!((m[0], m[STEPS]), (1.0, 0.0));
        assert!(m.windows(2).all(|w| w[0] > w[1]));
    }
}

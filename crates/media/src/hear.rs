//! Speech to text with the Whisper architecture.

use crate::{
    ops::{Conv1d, Known, Linear, add, affine, attention, gelu, layer_norm, softmax},
    sound::{Mel, Sound},
    weights::Weights,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

const RATE: u32 = 16_000;
/// The model always listens to 30 seconds at a time.
const WINDOW: usize = 30 * RATE as usize;
const EPS: f32 = 1e-5;

#[derive(Deserialize)]
struct Config {
    model_type: String,
    d_model: usize,
    encoder_layers: usize,
    encoder_attention_heads: usize,
    encoder_ffn_dim: usize,
    decoder_layers: usize,
    decoder_attention_heads: usize,
    decoder_ffn_dim: usize,
    num_mel_bins: usize,
    vocab_size: usize,
    max_source_positions: usize,
    max_target_positions: usize,
}

#[derive(Deserialize)]
struct Special {
    lang_to_id: HashMap<String, usize>,
    task_to_id: HashMap<String, usize>,
    no_timestamps_token_id: usize,
    decoder_start_token_id: usize,
    eos_token_id: usize,
    suppress_tokens: Vec<usize>,
    begin_suppress_tokens: Vec<usize>,
}

struct Norm(Vec<f32>, Vec<f32>);

impl Norm {
    fn load(w: &Weights, name: &str, width: usize) -> Result<Self> {
        Ok(Self(
            w.get(&format!("{name}.weight"), &[width])?,
            w.get(&format!("{name}.bias"), &[width])?,
        ))
    }

    fn run(&self, x: &[f32]) -> Vec<f32> {
        let mut y = x.to_vec();
        layer_norm(&mut y, self.0.len(), EPS);
        affine(&mut y, &self.0, &self.1);
        y
    }
}

struct Attention {
    q: Linear,
    k: Linear,
    v: Linear,
    out: Linear,
    heads: usize,
}

impl Attention {
    fn load(w: &Weights, name: &str, width: usize, heads: usize) -> Result<Self> {
        let get = |s: &str| Linear::load(w, &format!("{name}.{s}"), width, width);
        Ok(Self {
            q: get("q_proj")?,
            k: get("k_proj")?,
            v: get("v_proj")?,
            out: get("out_proj")?,
            heads,
        })
    }

    fn run(
        &self,
        q: &[f32],
        k: &[f32],
        v: &[f32],
        see: impl Fn(usize) -> usize + Sync,
    ) -> Vec<f32> {
        let mixed = attention([&self.q.run(q), k, v], self.heads, self.q.rows, see);
        self.out.run(&mixed)
    }
}

struct Block {
    own: (Norm, Attention),
    /// Looks at the sound; only in the writing half
    cross: Option<(Norm, Attention)>,
    ff_norm: Norm,
    up: Linear,
    down: Linear,
}

impl Block {
    fn load(
        w: &Weights,
        name: &str,
        width: usize,
        heads: usize,
        ff: usize,
        cross: bool,
    ) -> Result<Self> {
        let part = |s: &str| -> Result<(Norm, Attention)> {
            Ok((
                Norm::load(w, &format!("{name}.{s}_layer_norm"), width)?,
                Attention::load(w, &format!("{name}.{s}"), width, heads)?,
            ))
        };
        Ok(Self {
            own: part("self_attn")?,
            cross: cross.then(|| part("encoder_attn")).transpose()?,
            ff_norm: Norm::load(w, &format!("{name}.final_layer_norm"), width)?,
            up: Linear::load(w, &format!("{name}.fc1"), ff, width)?,
            down: Linear::load(w, &format!("{name}.fc2"), width, ff)?,
        })
    }

    fn feed(&self, x: &mut [f32]) {
        let mut h = self.up.run(&self.ff_norm.run(x));
        gelu(&mut h);
        add(x, &self.down.run(&h));
    }
}

/// What the writing half remembers, per layer: own keys and values, and those
/// of the sound.
struct Memory {
    layers: Vec<([Vec<f32>; 2], Known)>,
    len: usize,
}

pub struct Listener {
    config: Config,
    special: Special,
    words: Vec<Vec<u8>>,
    mel: Mel,
    conv: [Conv1d; 2],
    places: Vec<f32>,
    encoder: Vec<Block>,
    encoder_norm: Norm,
    table: Vec<f32>,
    head: Linear,
    text_places: Vec<f32>,
    decoder: Vec<Block>,
    decoder_norm: Norm,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Part {
    /// Seconds from the start
    pub from: f64,
    pub to: f64,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Heard {
    /// Two or three letters, such as `en` or `de`
    pub language: String,
    pub parts: Vec<Part>,
}

impl Heard {
    pub fn text(&self) -> String {
        let all: Vec<&str> = self.parts.iter().map(|p| p.text.as_str()).collect();
        all.join(" ")
    }
}

/// The published word list writes bytes as visible letters. This undoes it.
fn letters() -> HashMap<char, u8> {
    let plain = |b: u8| matches!(b, 33..=126 | 161..=172 | 174..=255);
    let mut next = 256;
    (0..=255u8)
        .map(|b| {
            if plain(b) {
                (char::from(b), b)
            } else {
                next += 1;
                (
                    char::from_u32(next - 1).expect("small numbers are letters"),
                    b,
                )
            }
        })
        .collect()
}

/// Languages this product does not offer, by their letters.
const BARRED: [&str; 2] = ["hi", "bn"];

/// Whether speech in this language is written down.
pub fn offered(language: &str) -> bool {
    !BARRED.contains(&language)
}

impl Listener {
    pub fn load(dir: &Path) -> Result<Self> {
        let read = |name: &str| {
            std::fs::read(dir.join(name)).with_context(|| format!("the model has no {name}"))
        };
        let c: Config = serde_json::from_slice(&read("config.json")?)?;
        ensure!(c.model_type == "whisper", "this is not a listening model");
        let special: Special = serde_json::from_slice(&read("generation_config.json")?)
            .context("this listening model cannot tell languages apart")?;
        let vocabulary: HashMap<String, usize> = serde_json::from_slice(&read("vocab.json")?)?;
        let letters = letters();
        let mut words = vec![Vec::new(); c.vocab_size];
        for (word, id) in vocabulary {
            if id < special.eos_token_id {
                words[id] = word
                    .chars()
                    .filter_map(|c| letters.get(&c).copied())
                    .collect();
            }
        }
        let w = Weights::open(&[&dir.join("model.safetensors")])?;
        let d = c.d_model;
        let conv = |i: usize, input: usize| -> Result<Conv1d> {
            let name = format!("model.encoder.conv{i}");
            let m = w.get(&format!("{name}.weight"), &[d, input, 3])?;
            let b = w.get(&format!("{name}.bias"), &[d])?;
            Ok(Conv1d::new(d, input, 3, &m, Some(b)).shaped(i, 1, 1))
        };
        let blocks = |half: &str, n, heads, ff| {
            (0..n)
                .map(|i| {
                    let name = format!("model.{half}.layers.{i}");
                    Block::load(&w, &name, d, heads, ff, half == "decoder")
                })
                .collect::<Result<Vec<_>>>()
        };
        let table = w.get("model.decoder.embed_tokens.weight", &[c.vocab_size, d])?;
        Ok(Self {
            conv: [conv(1, c.num_mel_bins)?, conv(2, d)?],
            places: w.get(
                "model.encoder.embed_positions.weight",
                &[c.max_source_positions, d],
            )?,
            encoder: blocks(
                "encoder",
                c.encoder_layers,
                c.encoder_attention_heads,
                c.encoder_ffn_dim,
            )?,
            encoder_norm: Norm::load(&w, "model.encoder.layer_norm", d)?,
            head: Linear::new(c.vocab_size, d, &table, None),
            table,
            text_places: w.get(
                "model.decoder.embed_positions.weight",
                &[c.max_target_positions, d],
            )?,
            decoder: blocks(
                "decoder",
                c.decoder_layers,
                c.decoder_attention_heads,
                c.decoder_ffn_dim,
            )?,
            decoder_norm: Norm::load(&w, "model.decoder.layer_norm", d)?,
            mel: Mel::new(c.num_mel_bins),
            words,
            special,
            config: c,
        })
    }

    /// The languages it can be told to expect.
    pub fn languages(&self) -> Vec<&str> {
        let mut all: Vec<_> = self
            .special
            .lang_to_id
            .keys()
            .map(|l| l.trim_matches(['<', '|', '>']))
            .filter(|l| offered(l))
            .collect();
        all.sort_unstable();
        all
    }

    /// The listening half: one row for every 20 ms of a 30 second window.
    pub fn encode(&self, samples: &[f32]) -> Vec<f32> {
        let mut window = samples.to_vec();
        window.resize(WINDOW, 0.0);
        let mut x = self.mel.run(&window);
        for c in &self.conv {
            x = c.run(&x);
            gelu(&mut x);
        }
        add(&mut x, &self.places);
        for b in &self.encoder {
            let (norm, a) = &b.own;
            let h = norm.run(&x);
            add(
                &mut x,
                &a.run(&h, &a.k.run(&h), &a.v.run(&h), |_| usize::MAX),
            );
            b.feed(&mut x);
        }
        self.encoder_norm.run(&x)
    }

    fn remember(&self, sound: &[f32]) -> Memory {
        let layers = self
            .decoder
            .iter()
            .map(|b| {
                let (_, a) = b
                    .cross
                    .as_ref()
                    .expect("the writing half looks at the sound");
                let known = Known::new(&a.k.run(sound), &a.v.run(sound), a.heads, a.q.rows);
                (Default::default(), known)
            })
            .collect();
        Memory { layers, len: 0 }
    }

    /// Scores of every word that could follow `tokens`.
    fn next(&self, tokens: &[usize], m: &mut Memory) -> Vec<f32> {
        let d = self.config.d_model;
        let mut x: Vec<f32> = tokens
            .iter()
            .flat_map(|t| &self.table[t * d..(t + 1) * d])
            .copied()
            .collect();
        add(&mut x, &self.text_places[m.len * d..]);
        let before = m.len;
        for (b, ([k, v], sound)) in self.decoder.iter().zip(&mut m.layers) {
            let (norm, a) = &b.own;
            let h = norm.run(&x);
            k.extend(a.k.run(&h));
            v.extend(a.v.run(&h));
            add(&mut x, &a.run(&h, k, v, |i| before + i + 1));
            if let Some((norm, a)) = &b.cross {
                let h = sound.seen_by(&a.q.run(&norm.run(&x)), |_| usize::MAX);
                add(&mut x, &a.out.run(&h));
            }
            b.feed(&mut x);
        }
        m.len += tokens.len();
        self.head.run(&self.decoder_norm.run(&x[x.len() - d..]))
    }

    fn language(&self, memory: &mut Memory) -> String {
        let scores = self.next(&[self.special.decoder_start_token_id], memory);
        for l in &mut memory.layers {
            l.0.iter_mut().for_each(Vec::clear);
        }
        memory.len = 0;
        let best = self
            .special
            .lang_to_id
            .iter()
            .max_by(|a, b| scores[*a.1].total_cmp(&scores[*b.1]));
        let name = best.map_or("en", |(l, _)| l);
        name.trim_matches(['<', '|', '>']).to_string()
    }

    /// Words of one window, or nothing if nobody speaks in it.
    fn write(&self, memory: &mut Memory, language: &str, english: bool) -> Result<String> {
        let s = &self.special;
        let language = s
            .lang_to_id
            .get(&format!("<|{language}|>"))
            .with_context(|| format!("this model does not know the language {language:?}"))?;
        let task = if english { "translate" } else { "transcribe" };
        let task = s.task_to_id.get(task).context("the model cannot do this")?;
        let start = [
            s.decoder_start_token_id,
            *language,
            *task,
            s.no_timestamps_token_id,
        ];
        // The word for "nobody speaks" comes just before the one for no times.
        let silence = s.no_timestamps_token_id - 1;
        let mut quiet = self.next(&start[..1], memory);
        softmax(&mut quiet);
        let quiet = quiet[silence];
        let mut scores = self.next(&start[1..], memory);
        let limit = self.config.max_target_positions / 2;
        let (mut out, mut sure) = (Vec::new(), 0.0);
        while out.len() < limit {
            for t in &s.suppress_tokens {
                scores[*t] = f32::NEG_INFINITY;
            }
            if out.is_empty() {
                for t in &s.begin_suppress_tokens {
                    scores[*t] = f32::NEG_INFINITY;
                }
            }
            scores[s.eos_token_id + 1..].fill(f32::NEG_INFINITY);
            softmax(&mut scores);
            let (best, p) = scores
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .context("the model gave no answer")?;
            ensure!(p.is_finite(), "the model gave no answer");
            sure += p.ln();
            if best == s.eos_token_id {
                break;
            }
            out.push(best);
            if let Some(kept) = looping(&out) {
                out.truncate(kept);
                break;
            }
            scores = self.next(&[best], memory);
        }
        if quiet > 0.6 && sure / ((out.len() + 1) as f32) < -1.0 {
            return Ok(String::new());
        }
        let bytes: Vec<u8> = out.iter().flat_map(|t| &self.words[*t]).copied().collect();
        Ok(String::from_utf8_lossy(&bytes).trim().to_string())
    }

    /// Turn speech into text. `language` is found out if it is not given.
    /// With `english` the text is translated. `seen` gets each part as soon as
    /// it is ready and may end the work by an error.
    pub fn hear(
        &self,
        sound: &Sound,
        language: Option<&str>,
        english: bool,
        mut seen: impl FnMut(&Part) -> Result<()>,
    ) -> Result<Heard> {
        let check = |l: &str| {
            ensure!(offered(l), "this language is not supported");
            Ok(())
        };
        check(language.unwrap_or_default())?;
        let sound = sound.at_rate(RATE);
        let mut out = Heard {
            language: language.unwrap_or_default().to_string(),
            parts: Vec::new(),
        };
        let mut at = 0;
        while at < sound.samples.len() {
            let end = cut(&sound.samples, at);
            let piece = &sound.samples[at..end];
            // Digital silence and the last few milliseconds hold no words.
            if piece.len() > 1600 && piece.iter().any(|v| v.abs() > 0.001) {
                let mut memory = self.remember(&self.encode(piece));
                if out.language.is_empty() {
                    let found = self.language(&mut memory);
                    check(&found)?;
                    out.language = found;
                }
                let text = self.write(&mut memory, &out.language, english)?;
                if !text.is_empty() {
                    let time = |i: usize| i as f64 / f64::from(RATE);
                    let part = Part {
                        from: time(at),
                        to: time(end),
                        text,
                    };
                    seen(&part)?;
                    out.parts.push(part);
                }
            }
            at = end;
        }
        Ok(out)
    }
}

/// End of the window starting at `at`: the quietest moment of its last
/// seconds, so that words are not cut in two.
fn cut(samples: &[f32], at: usize) -> usize {
    if samples.len() - at <= WINDOW {
        return samples.len();
    }
    let step = RATE as usize / 10;
    let loud = |i: usize| samples[i..i + step].iter().map(|v| v * v).sum::<f32>();
    (at + WINDOW * 2 / 3..at + WINDOW - step)
        .step_by(step / 2)
        .min_by(|a, b| loud(*a).total_cmp(&loud(*b)))
        .map_or(at + WINDOW, |i| i + step / 2)
}

/// Where a text that repeats itself should end: after the first of four
/// equal pieces.
fn looping(t: &[usize]) -> Option<usize> {
    (1..=t.len() / 4).find_map(|n| {
        let last = &t[t.len() - n..];
        let same = (2..=4).all(|i| &t[t.len() - i * n..t.len() - (i - 1) * n] == last);
        // One word may well be said four times: "no, no, no, no".
        (same && n * 4 >= 8).then_some(t.len() - 3 * n)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_sound_is_cut_where_it_is_quiet() {
        let mut s = vec![0.5; WINDOW * 2];
        let quiet = 25 * RATE as usize;
        s[quiet..quiet + 3200].fill(0.0);
        let at = cut(&s, 0);
        assert!((quiet..quiet + 3200).contains(&at));
        assert_eq!(cut(&s, WINDOW + 5), WINDOW * 2);
    }

    #[test]
    fn two_languages_are_not_offered() {
        assert!(!offered("hi") && !offered("bn"));
        assert!(offered("en") && offered("de") && offered(""));
    }

    #[test]
    fn repeated_text_is_ended() {
        assert_eq!(looping(&[1, 2, 3, 4, 5, 6]), None);
        assert_eq!(looping(&[9, 1, 2, 1, 2, 1, 2, 1, 2]), Some(3));
        assert_eq!(looping(&[7, 7, 7, 7]), None);
    }

    #[test]
    fn letters_cover_every_byte() {
        let l = letters();
        assert_eq!(l.len(), 256);
        assert_eq!(l[&'\u{120}'], b' ');
    }
}

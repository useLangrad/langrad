//! Sound files and the picture of a sound that the listening model reads.

use crate::ops::Linear;
use anyhow::{Context, Result, bail, ensure};
use std::f64::consts::PI;

/// Sound as one channel of numbers from -1 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub rate: u32,
    pub samples: Vec<f32>,
}

impl Sound {
    /// Read a WAV file: 8, 16, 24 or 32 bit numbers or 32 bit floats.
    pub fn read_wav(raw: &[u8]) -> Result<Self> {
        ensure!(
            raw.len() >= 12 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WAVE",
            "this is not a WAV file"
        );
        let (mut at, mut format) = (12, None);
        while let Some(head) = raw.get(at..at + 8) {
            let size = u32::from_le_bytes(head[4..].try_into()?) as usize;
            // Recorders that were cut off leave a size that is too large.
            let end = (at + 8).saturating_add(size).min(raw.len());
            let body = &raw[at + 8..end];
            match &head[..4] {
                b"fmt " => {
                    ensure!(body.len() >= 16, "the WAV file is damaged");
                    let u16_at = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
                    let mut kind = u16_at(0);
                    if kind == 0xfffe && body.len() >= 26 {
                        kind = u16_at(24);
                    }
                    let rate = u32::from_le_bytes(body[4..8].try_into()?);
                    format = Some((kind, usize::from(u16_at(2)), rate, u16_at(14)));
                }
                b"data" => {
                    let (kind, channels, rate, bits) = format.context("the WAV file is damaged")?;
                    ensure!(
                        (1..=8).contains(&channels) && (4_000..=384_000).contains(&rate),
                        "the WAV file is damaged"
                    );
                    let width = usize::from(bits / 8);
                    let one = |b: &[u8]| -> f32 {
                        match (kind, bits) {
                            (1, 8) => (f32::from(b[0]) - 128.0) / 128.0,
                            (1, 16) => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
                            (1, 24) => {
                                i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0
                            }
                            (1, 32) => {
                                i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32
                                    / 2_147_483_648.0
                            }
                            _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                        }
                    };
                    if !matches!((kind, bits), (1, 8 | 16 | 24 | 32) | (3, 32)) {
                        bail!("this kind of WAV file is not supported");
                    }
                    let samples = body
                        .chunks_exact(width * channels)
                        .map(|f| {
                            let v = f.chunks_exact(width).map(one).sum::<f32>() / channels as f32;
                            if v.is_finite() { v } else { 0.0 }
                        })
                        .collect();
                    return Ok(Self { rate, samples });
                }
                _ => {}
            }
            at = end + (size & 1);
        }
        bail!("the WAV file holds no sound")
    }

    /// A WAV file with 16 bit numbers.
    pub fn wav(&self) -> Vec<u8> {
        let size = 2 * self.samples.len() as u32;
        let mut out = Vec::with_capacity(44 + size as usize);
        out.extend(b"RIFF");
        out.extend((36 + size).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend([1, 0, 1, 0]);
        out.extend(self.rate.to_le_bytes());
        out.extend((2 * self.rate).to_le_bytes());
        out.extend([2, 0, 16, 0]);
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        for v in &self.samples {
            out.extend(((v.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
        }
        out
    }

    /// The same sound at another rate, by a windowed sinc filter.
    pub fn at_rate(&self, rate: u32) -> Self {
        if rate == self.rate {
            return self.clone();
        }
        let step = f64::from(self.rate) / f64::from(rate);
        // Going down, tones the new rate cannot hold are filtered out.
        let cut = (1.0 / step).min(1.0) * 0.95;
        let reach = (16.0 / cut).ceil();
        let count = (self.samples.len() as f64 / step) as usize;
        let samples = (0..count)
            .map(|i| {
                let center = i as f64 * step;
                let first = (center - reach).ceil().max(0.0) as usize;
                let last = ((center + reach) as usize).min(self.samples.len() - 1);
                (first..=last)
                    .map(|j| {
                        let t = j as f64 - center;
                        let sinc = if t == 0.0 {
                            1.0
                        } else {
                            (PI * t * cut).sin() / (PI * t * cut)
                        };
                        let window = 0.5 + 0.5 * (PI * t / reach).cos();
                        f64::from(self.samples[j]) * sinc * window * cut
                    })
                    .sum::<f64>() as f32
            })
            .collect();
        Self { rate, samples }
    }

    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.rate)
    }
}

const FFT: usize = 400;
const HOP: usize = 160;
const BINS: usize = FFT / 2 + 1;

/// Loudness in `bands` pitch bands, 100 times a second, for sound at 16 kHz.
pub struct Mel {
    bands: usize,
    waves: Linear,
    filters: Linear,
}

impl Mel {
    pub fn new(bands: usize) -> Self {
        // Cosine and sine of every pitch, already times the window.
        let waves: Vec<f32> = (0..2 * BINS)
            .flat_map(|row| {
                (0..FFT).map(move |i| {
                    let window = 0.5 - 0.5 * (2.0 * PI * i as f64 / FFT as f64).cos();
                    let turn = 2.0 * PI * ((row / 2 * i) % FFT) as f64 / FFT as f64;
                    let wave = if row % 2 == 0 { turn.cos() } else { turn.sin() };
                    (wave * window) as f32
                })
            })
            .collect();
        // The scale is even below 1 kHz and logarithmic above.
        let to_mel = |hz: f64| {
            if hz < 1000.0 {
                hz * 3.0 / 200.0
            } else {
                15.0 + (hz / 1000.0).ln() * 27.0 / 6.4f64.ln()
            }
        };
        let to_hz = |mel: f64| {
            if mel < 15.0 {
                mel * 200.0 / 3.0
            } else {
                1000.0 * ((mel - 15.0) * 6.4f64.ln() / 27.0).exp()
            }
        };
        let top = to_mel(8000.0);
        let edges: Vec<f64> = (0..bands + 2)
            .map(|i| to_hz(top * i as f64 / (bands + 1) as f64))
            .collect();
        let filters: Vec<f32> = edges
            .windows(3)
            .flat_map(|e| {
                let (a, b, c) = (e[0], e[1], e[2]);
                (0..BINS).map(move |i| {
                    let hz = i as f64 * 16_000.0 / FFT as f64;
                    let v = ((hz - a) / (b - a)).min((c - hz) / (c - b)).max(0.0);
                    (v * 2.0 / (c - a)) as f32
                })
            })
            .collect();
        Self {
            bands,
            waves: Linear::new(2 * BINS, FFT, &waves, None),
            filters: Linear::new(bands, BINS, &filters, None),
        }
    }

    /// One row of `bands` values for every 160 samples.
    pub fn run(&self, samples: &[f32]) -> Vec<f32> {
        let n = samples.len();
        let rows = n / HOP;
        // The start and end are mirrored so every row has a full window.
        let at = |i: isize| -> f32 {
            let i = i.unsigned_abs();
            let i = if i >= n {
                (2 * n).saturating_sub(2 + i)
            } else {
                i
            };
            samples.get(i).copied().unwrap_or(0.0)
        };
        let mut out = Vec::with_capacity(rows * self.bands);
        for first in (0..rows).step_by(512) {
            let frames: Vec<f32> = (first..(first + 512).min(rows))
                .flat_map(|r| {
                    let start = (r * HOP) as isize - (FFT / 2) as isize;
                    (0..FFT as isize).map(move |i| start + i)
                })
                .map(at)
                .collect();
            let waves = self.waves.run(&frames);
            let power: Vec<f32> = waves
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[a, b]| a * a + b * b)
                .collect();
            out.extend(self.filters.run(&power));
        }
        let mut max = f32::NEG_INFINITY;
        for v in &mut out {
            *v = v.max(1e-10).log10();
            max = max.max(*v);
        }
        for v in &mut out {
            *v = (v.max(max - 8.0) + 4.0) / 4.0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64, count: usize) -> Sound {
        let samples = (0..count)
            .map(|i| (0.5 * (2.0 * PI * hz * i as f64 / f64::from(rate)).sin()) as f32)
            .collect();
        Sound { rate, samples }
    }

    #[test]
    fn wav_files_survive_and_damaged_ones_are_refused() {
        let sound = tone(24_000, 440.0, 999);
        let raw = sound.wav();
        let back = Sound::read_wav(&raw).unwrap();
        assert_eq!((back.rate, back.samples.len()), (24_000, 999));
        for (a, b) in back.samples.iter().zip(&sound.samples) {
            assert!((a - b).abs() < 1e-4);
        }
        assert_eq!(Sound::read_wav(&raw[..500]).unwrap().samples.len(), 228);
        for cut in [0, 11, 30, 40] {
            assert!(Sound::read_wav(&raw[..cut]).is_err(), "{cut}");
        }
    }

    #[test]
    fn another_rate_keeps_the_tone() {
        for (from, to) in [(24_000, 16_000), (44_100, 16_000), (8_000, 16_000)] {
            let got = tone(from, 440.0, from as usize / 2).at_rate(to);
            let want = tone(to, 440.0, got.samples.len());
            let middle = 1000..got.samples.len() - 1000;
            for (a, b) in got.samples[middle.clone()]
                .iter()
                .zip(&want.samples[middle])
            {
                assert!((a - b).abs() < 0.01, "{from} to {to}: {a} {b}");
            }
        }
    }
}

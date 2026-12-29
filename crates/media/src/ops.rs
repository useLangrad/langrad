//! The calculations all three models share, on the processor. Rows are places
//! (tokens, moments, pixels) and columns are channels.

use crate::weights::{Stored, Weights};
use anyhow::{Result, ensure};
use rayon::prelude::*;

/// Output rows worked on together, and tokens worked on together.
const LANES: usize = 16;
const TOKENS: usize = 4;

/// Columns worked on together, so that a panel stays in the fastest memory.
const BLOCK: usize = 768;

#[inline(always)]
fn fma(a: f32, b: f32, c: f32) -> f32 {
    // Without the instruction, `mul_add` would be a slow function call.
    if cfg!(any(target_arch = "aarch64", target_feature = "fma")) {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

/// `sum[token][lane] += x[token] . panel[..][lane]` for up to four tokens.
#[cfg(not(target_arch = "aarch64"))]
fn kernel<const T: usize>(x: [&[f32]; T], panel: &[[f32; LANES]], sum: &mut [[f32; LANES]]) {
    let x = x.map(|x| &x[..panel.len()]);
    let mut acc: [[f32; LANES]; T] = std::array::from_fn(|t| sum[t]);
    for (c, p) in panel.iter().enumerate() {
        for t in 0..T {
            let v = x[t][c];
            for l in 0..LANES {
                acc[t][l] = fma(p[l], v, acc[t][l]);
            }
        }
    }
    sum[..T].copy_from_slice(&acc);
}

/// The same with the vector unit every such processor has.
#[cfg(target_arch = "aarch64")]
fn kernel<const T: usize>(x: [&[f32]; T], panel: &[[f32; LANES]], sum: &mut [[f32; LANES]]) {
    use std::arch::aarch64::*;
    assert!(sum.len() >= T && x.iter().all(|x| x.len() >= panel.len()));
    // SAFETY: the lengths were checked, and each row has 4 x 4 numbers.
    unsafe {
        let mut acc = [[vdupq_n_f32(0.0); 4]; T];
        for (acc, sum) in acc.iter_mut().zip(&*sum) {
            for (q, a) in acc.iter_mut().enumerate() {
                *a = vld1q_f32(sum.as_ptr().add(4 * q));
            }
        }
        for (c, p) in panel.iter().enumerate() {
            let p: [_; 4] = std::array::from_fn(|q| vld1q_f32(p.as_ptr().add(4 * q)));
            for t in 0..T {
                let v = vdupq_n_f32(*x[t].get_unchecked(c));
                for q in 0..4 {
                    acc[t][q] = vfmaq_f32(acc[t][q], p[q], v);
                }
            }
        }
        for (acc, sum) in acc.iter().zip(sum) {
            for (q, a) in acc.iter().enumerate() {
                vst1q_f32(sum.as_mut_ptr().add(4 * q), *a);
            }
        }
    }
}

/// All tokens against one panel. `put(token, lanes)` receives the results.
fn panel(x: &[f32], cols: usize, p: &[[f32; LANES]], mut put: impl FnMut(usize, &[f32; LANES])) {
    let n = x.len() / cols;
    let mut sums = vec![[0f32; LANES]; n];
    for (b, p) in p.chunks(BLOCK).enumerate() {
        let row = |t: usize| &x[t * cols + b * BLOCK..(t + 1) * cols];
        let mut t = 0;
        while t + TOKENS <= n {
            kernel(
                [row(t), row(t + 1), row(t + 2), row(t + 3)],
                p,
                &mut sums[t..],
            );
            t += TOKENS;
        }
        for t in t..n {
            kernel([row(t)], p, &mut sums[t..]);
        }
    }
    for (t, s) in sums.iter().enumerate() {
        put(t, s);
    }
}

fn pack(
    rows: usize,
    cols: usize,
    first: usize,
    get: impl Fn(usize, &mut [f32]),
) -> Vec<[f32; LANES]> {
    let mut out = vec![[0f32; LANES]; cols];
    let mut row = vec![0f32; cols];
    for l in 0..LANES.min(rows - first) {
        get(first + l, &mut row);
        for (o, v) in out.iter_mut().zip(&row) {
            o[l] = *v;
        }
    }
    out
}

enum Source {
    /// Ready to use, in memory
    Packed(Vec<Vec<[f32; LANES]>>),
    /// Read from the file whenever it is used; for matrices too large to keep
    File(Stored),
}

/// A layer `y = x W^T + b`.
pub struct Linear {
    pub rows: usize,
    pub cols: usize,
    source: Source,
    bias: Option<Vec<f32>>,
}

impl Linear {
    pub fn new(rows: usize, cols: usize, w: &[f32], bias: Option<Vec<f32>>) -> Self {
        let get = |r: usize, out: &mut [f32]| out.copy_from_slice(&w[r * cols..(r + 1) * cols]);
        let packed = (0..rows)
            .into_par_iter()
            .step_by(LANES)
            .map(|first| pack(rows, cols, first, get))
            .collect();
        Self {
            rows,
            cols,
            source: Source::Packed(packed),
            bias,
        }
    }

    pub fn load(w: &Weights, name: &str, rows: usize, cols: usize) -> Result<Self> {
        let bias = format!("{name}.bias");
        let bias = w.has(&bias).then(|| w.get(&bias, &[rows])).transpose()?;
        let m = w.get(&format!("{name}.weight"), &[rows, cols])?;
        Ok(Self::new(rows, cols, &m, bias))
    }

    /// Leave the matrix in its file.
    pub fn mapped(w: &Weights, name: &str, rows: usize, cols: usize) -> Result<Self> {
        let s = w.stored(&format!("{name}.weight"))?;
        ensure!(
            s.shape == [rows, cols],
            "tensor {name} has shape {:?}, expected {:?}",
            s.shape,
            [rows, cols]
        );
        s.soon();
        Ok(Self {
            rows,
            cols,
            source: Source::File(s.clone()),
            bias: None,
        })
    }

    pub fn run(&self, x: &[f32]) -> Vec<f32> {
        assert!(x.len().is_multiple_of(self.cols), "wrong input size");
        let n = x.len() / self.cols;
        let mut out = vec![0f32; n * self.rows];
        let place = Shared(out.as_mut_ptr());
        (0..self.rows.div_ceil(LANES))
            .into_par_iter()
            .for_each(|i| {
                let first = i * LANES;
                let read;
                let p = match &self.source {
                    Source::Packed(all) => &all[i],
                    Source::File(s) => {
                        let get = |r: usize, out: &mut [f32]| s.read(r * self.cols, out);
                        read = pack(self.rows, self.cols, first, get);
                        &read
                    }
                };
                let width = LANES.min(self.rows - first);
                panel(x, self.cols, p, |t, lanes| {
                    // SAFETY: each panel writes its own columns, inside `out`.
                    unsafe {
                        let to = place.at(t * self.rows + first);
                        std::ptr::copy_nonoverlapping(lanes.as_ptr(), to, width);
                    }
                });
            });
        self.add_bias(&mut out);
        out
    }

    /// The same without using other threads.
    pub fn run_alone(&self, x: &[f32], out: &mut [f32]) {
        let Source::Packed(all) = &self.source else {
            unreachable!("only packed layers are used here")
        };
        for (i, p) in all.iter().enumerate() {
            let first = i * LANES;
            let width = LANES.min(self.rows - first);
            panel(x, self.cols, p, |t, lanes| {
                let at = t * self.rows + first;
                out[at..at + width].copy_from_slice(&lanes[..width]);
            });
        }
        self.add_bias(out);
    }

    fn add_bias(&self, out: &mut [f32]) {
        if let Some(b) = &self.bias {
            for row in out.chunks_exact_mut(self.rows) {
                add(row, b);
            }
        }
    }
}

struct Shared(*mut f32);
// SAFETY: users write to separate places only.
unsafe impl Sync for Shared {}
impl Shared {
    unsafe fn at(&self, i: usize) -> *mut f32 {
        unsafe { self.0.add(i) }
    }
}

/// Convolution in one dimension over rows of channels.
pub struct Conv1d {
    kernel: usize,
    pub stride: usize,
    pub pad: usize,
    pub dilation: usize,
    input: usize,
    linear: Linear,
}

/// `[out][in][k]` as published to `[out][k][in]` as used here.
fn channels_last(w: &[f32], out: usize, input: usize, k: usize) -> Vec<f32> {
    let mut v = vec![0f32; w.len()];
    for o in 0..out {
        for i in 0..input {
            for j in 0..k {
                v[(o * k + j) * input + i] = w[(o * input + i) * k + j];
            }
        }
    }
    v
}

impl Conv1d {
    pub fn new(out: usize, input: usize, kernel: usize, w: &[f32], bias: Option<Vec<f32>>) -> Self {
        let w = channels_last(w, out, input, kernel);
        Self {
            kernel,
            stride: 1,
            pad: 0,
            dilation: 1,
            input,
            linear: Linear::new(out, kernel * input, &w, bias),
        }
    }

    pub fn shaped(mut self, stride: usize, pad: usize, dilation: usize) -> Self {
        (self.stride, self.pad, self.dilation) = (stride, pad, dilation);
        self
    }

    pub fn run(&self, x: &[f32]) -> Vec<f32> {
        let (n, c) = (x.len() / self.input, self.input);
        let reach = self.dilation * (self.kernel - 1) + 1;
        let count = (n + 2 * self.pad + self.stride - reach) / self.stride;
        let width = self.linear.cols;
        let mut out = vec![0f32; count * self.linear.rows];
        out.par_chunks_mut(64 * self.linear.rows)
            .enumerate()
            .for_each(|(block, out)| {
                let mut seen = vec![0f32; out.len() / self.linear.rows * width];
                for (i, to) in seen.chunks_exact_mut(width).enumerate() {
                    let start = (block * 64 + i) * self.stride;
                    for (j, to) in to.chunks_exact_mut(c).enumerate() {
                        let p = start + j * self.dilation;
                        if p >= self.pad && p - self.pad < n {
                            to.copy_from_slice(&x[(p - self.pad) * c..(p - self.pad + 1) * c]);
                        }
                    }
                }
                self.linear.run_alone(&seen, out);
            });
        out
    }
}

/// Convolution in two dimensions, stride 1 or 2.
pub struct Conv2d {
    kernel: usize,
    input: usize,
    linear: Linear,
}

impl Conv2d {
    pub fn load(w: &Weights, name: &str, out: usize, input: usize, k: usize) -> Result<Self> {
        let m = w.get(&format!("{name}.weight"), &[out, input, k, k])?;
        let bias = format!("{name}.bias");
        let bias = w.has(&bias).then(|| w.get(&bias, &[out])).transpose()?;
        let m = channels_last(&m, out, input, k * k);
        Ok(Self {
            kernel: k,
            input,
            linear: Linear::new(out, k * k * input, &m, bias),
        })
    }

    /// Same size in and out, edges filled with zeros.
    pub fn run(&self, x: &[f32], width: usize) -> Vec<f32> {
        self.moved(x, width, 1, self.kernel / 2)
    }

    /// Half the size, with zeros around all edges.
    pub fn run_halved(&self, x: &[f32], width: usize) -> Vec<f32> {
        self.moved(x, width, 2, self.kernel / 2)
    }

    /// Half the size, with one row and column of zeros only at the end, as this decoder's counterpart was trained.
    pub fn run_end_halved(&self, x: &[f32], width: usize) -> Vec<f32> {
        self.moved(x, width, 2, 0)
    }

    fn moved(&self, x: &[f32], width: usize, step: usize, before: usize) -> Vec<f32> {
        let (c, k) = (self.input, self.kernel);
        let height = x.len() / c / width;
        let (w, h) = (width / step, height / step);
        let cols = self.linear.cols;
        let mut out = vec![0f32; w * h * self.linear.rows];
        out.par_chunks_mut(64 * self.linear.rows)
            .enumerate()
            .for_each(|(block, out)| {
                let mut seen = vec![0f32; out.len() / self.linear.rows * cols];
                for (i, to) in seen.chunks_exact_mut(cols).enumerate() {
                    let at = block * 64 + i;
                    let (top, left) = (at / w * step, at % w * step);
                    for (j, to) in to.chunks_exact_mut(c).enumerate() {
                        let (y, x_) = (top + j / k, left + j % k);
                        if y >= before && x_ >= before {
                            let (y, x_) = (y - before, x_ - before);
                            if y < height && x_ < width {
                                let p = (y * width + x_) * c;
                                to.copy_from_slice(&x[p..p + c]);
                            }
                        }
                    }
                }
                self.linear.run_alone(&seen, out);
            });
        out
    }
}

pub fn add(x: &mut [f32], y: &[f32]) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += b;
    }
}

pub fn softmax(x: &mut [f32]) {
    let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for v in x.iter_mut() {
        *v = (*v - max).exp();
        sum += *v;
    }
    x.iter_mut().for_each(|v| *v /= sum);
}

/// Mean 0 and variance 1 in every row.
pub fn layer_norm(x: &mut [f32], width: usize, eps: f32) {
    x.par_chunks_exact_mut(width).for_each(|row| {
        let mean = row.iter().sum::<f32>() / width as f32;
        let var = row.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / width as f32;
        let s = 1.0 / (var + eps).sqrt();
        row.iter_mut().for_each(|v| *v = (*v - mean) * s);
    });
}

/// Scale and shift every row.
pub fn affine(x: &mut [f32], scale: &[f32], shift: &[f32]) {
    x.par_chunks_exact_mut(scale.len()).for_each(|row| {
        for ((v, a), b) in row.iter_mut().zip(scale).zip(shift) {
            *v = fma(*v, *a, *b);
        }
    });
}

pub fn rms_norm(x: &mut [f32], weight: &[f32], eps: f32) {
    x.par_chunks_exact_mut(weight.len()).for_each(|row| {
        let mean = row.iter().map(|v| v * v).sum::<f32>() / row.len() as f32;
        let s = 1.0 / (mean + eps).sqrt();
        for (v, w) in row.iter_mut().zip(weight) {
            *v *= s * w;
        }
    });
}

/// Every group of channels gets mean 0 and variance 1 over the whole picture.
/// With one channel per group this is the instance norm of the voice model.
pub fn group_norm(x: &mut [f32], channels: usize, groups: usize, eps: f32) {
    let each = channels / groups;
    let n = (x.len() / channels * each) as f64;
    let zero = || vec![0f64; groups];
    let sum = |f: &(dyn Fn(usize, f32) -> f64 + Sync)| {
        x.par_chunks(channels * 1024)
            .map(|part| {
                let mut s = zero();
                for row in part.chunks_exact(channels) {
                    for (g, row) in row.chunks_exact(each).enumerate() {
                        s[g] += row.iter().map(|v| f(g, *v)).sum::<f64>();
                    }
                }
                s
            })
            .reduce(zero, |mut a, b| {
                a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
                a
            })
    };
    let mean: Vec<f64> = sum(&|_, v| f64::from(v)).iter().map(|s| s / n).collect();
    let var = sum(&|g, v| (f64::from(v) - mean[g]).powi(2));
    let s: Vec<f32> = var
        .iter()
        .map(|v| (1.0 / (v / n + f64::from(eps)).sqrt()) as f32)
        .collect();
    x.par_chunks_exact_mut(channels).for_each(|row| {
        for (g, row) in row.chunks_exact_mut(each).enumerate() {
            row.iter_mut()
                .for_each(|v| *v = (*v - mean[g] as f32) * s[g]);
        }
    });
}

/// Attention of `q` over `k` and `v`. `allowed(query)` is how many of the
/// first keys it may see.
pub fn attention(
    [q, k, v]: [&[f32]; 3],
    heads: usize,
    width: usize,
    allowed: impl Fn(usize) -> usize + Sync,
) -> Vec<f32> {
    Known::new(k, v, heads, width).seen_by(q, allowed)
}

/// Keys and values ready to be looked at, also many times.
pub struct Known {
    heads: Vec<[Linear; 2]>,
    width: usize,
}

/// The numbers of one head, row after row.
fn head(x: &[f32], h: usize, d: usize, width: usize) -> Vec<f32> {
    x.chunks_exact(width)
        .flat_map(|r| &r[h * d..(h + 1) * d])
        .copied()
        .collect()
}

impl Known {
    pub fn new(k: &[f32], v: &[f32], heads: usize, width: usize) -> Self {
        let (d, m) = (width / heads, k.len() / width);
        let heads = (0..heads)
            .into_par_iter()
            .map(|h| {
                let keys = Linear::new(m, d, &head(k, h, d, width), None);
                let v = head(v, h, d, width);
                let mut by_channel = vec![0f32; v.len()];
                for (i, row) in v.chunks_exact(d).enumerate() {
                    for (c, x) in row.iter().enumerate() {
                        by_channel[c * m + i] = *x;
                    }
                }
                [keys, Linear::new(d, m, &by_channel, None)]
            })
            .collect();
        Self { heads, width }
    }

    /// Each head is spread over all threads.
    pub fn seen_by(&self, q: &[f32], allowed: impl Fn(usize) -> usize + Sync) -> Vec<f32> {
        let width = self.width;
        let d = width / self.heads.len();
        let scale = 1.0 / (d as f32).sqrt();
        let mut out = vec![0f32; q.len()];
        let place = Shared(out.as_mut_ptr());
        self.heads
            .par_iter()
            .enumerate()
            .for_each(|(h, [keys, values])| {
                let m = keys.rows;
                let q = head(q, h, d, width);
                q.par_chunks(64 * d).enumerate().for_each(|(block, q)| {
                    let rows = q.len() / d;
                    let mut w = vec![0f32; rows * m];
                    keys.run_alone(q, &mut w);
                    for (i, w) in w.chunks_exact_mut(m).enumerate() {
                        let see = allowed(block * 64 + i).min(m);
                        w[..see].iter_mut().for_each(|v| *v *= scale);
                        softmax(&mut w[..see]);
                        w[see..].fill(0.0);
                    }
                    let mut mixed = vec![0f32; rows * d];
                    values.run_alone(&w, &mut mixed);
                    for (i, row) in mixed.chunks_exact(d).enumerate() {
                        // SAFETY: each head and block writes its own places in `out`.
                        unsafe {
                            let to = place.at((block * 64 + i) * width + h * d);
                            std::ptr::copy_nonoverlapping(row.as_ptr(), to, d);
                        }
                    }
                });
            });
        out
    }
}

pub fn gelu(x: &mut [f32]) {
    x.par_iter_mut().with_min_len(4096).for_each(|v| {
        *v = 0.5 * *v * (1.0 + erf(*v / std::f32::consts::SQRT_2));
    });
}

/// Error function, within 2e-7 (Numerical Recipes, `erfcc` with Chebyshev fit).
fn erf(x: f32) -> f32 {
    let z = f64::from(x.abs());
    let t = 1.0 / (1.0 + 0.5 * z);
    let terms = [
        0.170_872_77,
        -0.822_152_23,
        1.488_515_87,
        -1.135_203_98,
        0.278_868_07,
        -0.186_288_06,
        0.096_784_18,
        0.374_091_96,
        1.000_023_68,
        -1.265_512_23,
    ];
    let p = terms.iter().fold(0.0, |a, c| a * t + c);
    let r = 1.0 - t * (-z * z + p).exp();
    (if x < 0.0 { -r } else { r }) as f32
}

pub fn silu_of(v: f32) -> f32 {
    v / (1.0 + (-v).exp())
}

pub fn silu(x: &mut [f32]) {
    x.par_iter_mut()
        .with_min_len(4096)
        .for_each(|v| *v = silu_of(*v));
}

/// Random numbers that are the same again for the same start.
pub struct Random(pub u64);

impl Random {
    pub fn uniform(&mut self) -> f64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn normal(&mut self) -> f64 {
        (-2.0 * (1.0 - self.uniform()).ln()).sqrt()
            * (2.0 * std::f64::consts::PI * self.uniform()).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / 8_388_608.0 - 1.0
            })
            .collect()
    }

    #[test]
    fn layers_match_the_definition() {
        let (rows, cols, n) = (37, 29, 11);
        let (w, x) = (numbers(rows * cols, 1), numbers(n * cols, 2));
        let b = numbers(rows, 3);
        let y = Linear::new(rows, cols, &w, Some(b.clone())).run(&x);
        for t in 0..n {
            for r in 0..rows {
                let sum: f32 = (0..cols).map(|c| w[r * cols + c] * x[t * cols + c]).sum();
                assert!((y[t * rows + r] - sum - b[r]).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn convolution_matches_the_definition() {
        let (out, input, k, n) = (5, 3, 3, 40);
        let (w, x) = (numbers(out * input * k, 4), numbers(n * input, 5));
        let (stride, pad, dilation) = (2, 3, 3);
        let y = Conv1d::new(out, input, k, &w, None)
            .shaped(stride, pad, dilation)
            .run(&x);
        let count = (n + 2 * pad - dilation * (k - 1) - 1) / stride + 1;
        assert_eq!(y.len(), count * out);
        for t in 0..count {
            for o in 0..out {
                let mut sum = 0.0;
                for j in 0..k {
                    let p = (t * stride + j * dilation) as isize - pad as isize;
                    if (0..n as isize).contains(&p) {
                        for i in 0..input {
                            sum += w[(o * input + i) * k + j] * x[p as usize * input + i];
                        }
                    }
                }
                assert!((y[t * out + o] - sum).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn attention_sees_only_what_it_may() {
        let (width, n) = (8, 6);
        let (q, k, mut v) = (
            numbers(n * width, 6),
            numbers(n * width, 7),
            numbers(n * width, 8),
        );
        let before = attention([&q, &k, &v], 2, width, |i| i + 1);
        v[(n - 1) * width..].fill(9.0);
        let after = attention([&q, &k, &v], 2, width, |i| i + 1);
        assert_eq!(before[..(n - 1) * width], after[..(n - 1) * width]);
        assert_ne!(before[(n - 1) * width..], after[(n - 1) * width..]);
    }

    #[test]
    fn error_function() {
        for (x, y) in [
            (0.0, 0.0),
            (0.5, 0.520_499_9),
            (-1.0, -0.842_700_8),
            (2.0, 0.995_322_3),
        ] {
            assert!((erf(x) - y).abs() < 3e-7);
        }
    }
}

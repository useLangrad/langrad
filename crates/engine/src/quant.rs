//! Weights in 8 or 4 bits. Every 32 neighbours in a row form a block that
//! shares one scale: `weight = scale * code`. A block is the scale as a
//! little-endian f16, then its codes: 32 signed bytes, or 16 bytes that hold
//! code + 8 of weight `i` in the low half and of weight `i + 16` in the high
//! half. GGUF files use the same layout, so exported rows need no conversion.

use anyhow::{Result, ensure};

pub const BLOCK: usize = 32;

/// How the numbers of a matrix are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// bfloat16, as models are published
    Full,
    Eight,
    Four,
}

impl Format {
    pub fn from_bits(bits: u32) -> Result<Self> {
        match bits {
            16 => Ok(Self::Full),
            8 => Ok(Self::Eight),
            4 => Ok(Self::Four),
            _ => anyhow::bail!("choose 16, 8 or 4 bits"),
        }
    }

    /// Format of the word table when the other matrices use this one.
    pub(crate) fn for_words(self) -> Self {
        if self == Self::Four {
            Self::Eight
        } else {
            self
        }
    }

    /// Bytes of one row.
    pub(crate) fn stride(self, cols: usize) -> usize {
        match self {
            Self::Full => 2 * cols,
            Self::Eight => cols / BLOCK * 34,
            Self::Four => cols / BLOCK * 18,
        }
    }
}

pub(crate) fn from_half(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let (exponent, fraction) = (u32::from(h >> 10) & 31, u32::from(h & 1023));
    let size = match exponent {
        // Too small for a normal f16: the fraction counts steps of 2^-24.
        0 => (fraction as f32 / 16_777_216.0).to_bits(),
        31 => 0x7f80_0000 | fraction << 13,
        _ => (exponent + 112) << 23 | fraction << 13,
    };
    f32::from_bits(sign | size)
}

/// Nearest f16; ties go to the even one.
pub(crate) fn to_half(v: f32) -> u16 {
    let sign = ((v.to_bits() >> 16) & 0x8000) as u16;
    let v = v.abs();
    if v < 1.0 / 16_384.0 {
        // The product is exact, and rounding up to 1024 gives the first normal.
        return sign | (v * 16_777_216.0).round_ties_even() as u16;
    }
    let bits = v.to_bits() - (112 << 23);
    let (kept, rest) = (bits >> 13, bits & 0x1fff);
    let up = rest > 0x1000 || rest == 0x1000 && kept & 1 == 1;
    sign | (kept + u32::from(up)).min(0x7c00) as u16
}

fn nearest(v: f32, scale: f32, low: f32, high: f32) -> f32 {
    if scale == 0.0 {
        0.0
    } else {
        (v / scale).round().clamp(low, high)
    }
}

/// Scale for 4 bits. The codes reach from -8 to 7, so the largest weight sets
/// the sign. Giving up some of its precision often helps the other 31.
fn four_bit_scale(w: &[f32; BLOCK]) -> f32 {
    let largest = w
        .iter()
        .fold(0f32, |m, v| if v.abs() > m.abs() { *v } else { m });
    let mut best = (f32::INFINITY, 0.0);
    for step in 0..12 {
        let first = largest / -8.0 * (1.0 - 0.04 * step as f32);
        // The best scale for the codes this one leads to, by least squares
        let (mut wq, mut qq) = (0.0, 0.0);
        for v in w {
            let q = nearest(*v, first, -8.0, 7.0);
            wq += v * q;
            qq += q * q;
        }
        let fitted = if qq > 0.0 { wq / qq } else { 0.0 };
        for scale in [first, fitted].map(|s| from_half(to_half(s))) {
            let off = w
                .iter()
                .map(|v| (v - scale * nearest(*v, scale, -8.0, 7.0)).powi(2))
                .sum();
            if off < best.0 {
                best = (off, scale);
            }
        }
    }
    best.1
}

/// Append one row in the wanted format.
pub(crate) fn encode(row: &[f32], format: Format, out: &mut Vec<u8>) -> Result<()> {
    ensure!(
        row.iter().all(|v| v.is_finite() && v.abs() < 60_000.0),
        "a weight is too large or damaged"
    );
    if format == Format::Full {
        for v in row {
            // Nearest bfloat16; ties go to the even one.
            let bits = v.to_bits();
            let up = bits & 0xffff > 0x8000 || bits & 0x1_ffff == 0x1_8000;
            out.extend((((bits >> 16) + u32::from(up)) as u16).to_le_bytes());
        }
        return Ok(());
    }
    let (blocks, rest) = row.as_chunks::<BLOCK>();
    ensure!(
        rest.is_empty(),
        "8 and 4 bits need rows of a multiple of {BLOCK} weights"
    );
    for w in blocks {
        if format == Format::Eight {
            let largest = w.iter().fold(0f32, |m, v| m.max(v.abs()));
            let half = to_half(largest / 127.0);
            let scale = from_half(half);
            out.extend(half.to_le_bytes());
            out.extend(w.map(|v| nearest(v, scale, -127.0, 127.0) as i8 as u8));
        } else {
            let scale = four_bit_scale(w);
            let code = |v| (nearest(v, scale, -8.0, 7.0) + 8.0) as u8;
            out.extend(to_half(scale).to_le_bytes());
            out.extend((0..16).map(|i| code(w[i]) | code(w[i + 16]) << 4));
        }
    }
    Ok(())
}

/// Scale and codes of every block in a row.
fn blocks(row: &[u8], format: Format) -> impl Iterator<Item = (f32, [i8; BLOCK])> + '_ {
    row.chunks_exact(format.stride(BLOCK)).map(move |b| {
        let (scale, codes) = b.split_at(2);
        let codes = if format == Format::Eight {
            std::array::from_fn(|i| codes[i] as i8)
        } else {
            std::array::from_fn(|i| ((codes[i % 16] >> (i / 16 * 4)) & 15) as i8 - 8)
        };
        (from_half(u16::from_le_bytes([scale[0], scale[1]])), codes)
    })
}

pub(crate) fn decode(row: &[u8], format: Format) -> Vec<f32> {
    blocks(row, format)
        .flat_map(|(scale, codes)| codes.map(|c| scale * f32::from(c)))
        .collect()
}

/// For the graphics card: all codes, then all scales as f32, padded to 16 bytes.
pub(crate) fn for_gpu(all: &[u8], format: Format) -> Vec<u8> {
    let block = format.stride(BLOCK);
    let mut out = Vec::with_capacity(all.len() / block * (block + 2) + 16);
    for b in all.chunks_exact(block) {
        out.extend(&b[2..]);
    }
    for b in all.chunks_exact(block) {
        out.extend(from_half(u16::from_le_bytes([b[0], b[1]])).to_le_bytes());
    }
    out.resize(out.len().next_multiple_of(16), 0);
    out
}

/// Dot product of a stored row and `x`, with a fixed summation order.
#[cfg(target_arch = "aarch64")]
pub(crate) fn dot(row: &[u8], format: Format, x: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let block = format.stride(BLOCK);
    // SAFETY: NEON is part of the aarch64 baseline. Every load stays inside its
    // block of 34 or 18 bytes, or inside the 32 floats that belong to it.
    unsafe {
        let mut total = [vdupq_n_f32(0.0); 4];
        for (b, x) in row.chunks_exact(block).zip(x.as_chunks::<BLOCK>().0) {
            let scale = from_half(u16::from_le_bytes([b[0], b[1]]));
            let at = b.as_ptr().add(2);
            let halves = if format == Format::Eight {
                [vld1q_s8(at.cast()), vld1q_s8(at.add(16).cast())]
            } else {
                let both = vld1q_u8(at);
                let low = vandq_u8(both, vdupq_n_u8(15));
                [low, vshrq_n_u8::<4>(both)]
                    .map(|v| vsubq_s8(vreinterpretq_s8_u8(v), vdupq_n_s8(8)))
            };
            let mut sum = [vdupq_n_f32(0.0); 4];
            for (half, codes) in halves.into_iter().enumerate() {
                let (a, b) = (vmovl_s8(vget_low_s8(codes)), vmovl_high_s8(codes));
                let parts = [
                    vmovl_s16(vget_low_s16(a)),
                    vmovl_high_s16(a),
                    vmovl_s16(vget_low_s16(b)),
                    vmovl_high_s16(b),
                ];
                for (i, part) in parts.into_iter().enumerate() {
                    let x = vld1q_f32(x.as_ptr().add(16 * half + 4 * i));
                    sum[i] = vfmaq_f32(sum[i], vcvtq_f32_s32(part), x);
                }
            }
            for (total, sum) in total.iter_mut().zip(sum) {
                *total = vfmaq_n_f32(*total, sum, scale);
            }
        }
        vaddvq_f32(vaddq_f32(
            vaddq_f32(total[0], total[1]),
            vaddq_f32(total[2], total[3]),
        ))
    }
}

/// The same for web pages.
#[cfg(target_feature = "simd128")]
pub(crate) fn dot(row: &[u8], format: Format, x: &[f32]) -> f32 {
    use std::arch::wasm32::*;
    let mut total = [f32x4_splat(0.0); 4];
    for (b, x) in row
        .chunks_exact(format.stride(BLOCK))
        .zip(x.as_chunks::<BLOCK>().0)
    {
        let scale = f32x4_splat(from_half(u16::from_le_bytes([b[0], b[1]])));
        // SAFETY: every load stays inside its block of 34 or 18 bytes, or
        // inside the 32 floats that belong to it. No load needs alignment.
        let load = |at: usize| unsafe { v128_load(b.as_ptr().add(at).cast()) };
        let float = |at: usize| unsafe { v128_load(x.as_ptr().add(at).cast()) };
        let halves = if format == Format::Eight {
            [load(2), load(18)]
        } else {
            let both = load(2);
            [v128_and(both, u8x16_splat(15)), u8x16_shr(both, 4)]
                .map(|v| i8x16_sub(v, i8x16_splat(8)))
        };
        let mut sum = [f32x4_splat(0.0); 4];
        for (half, codes) in halves.into_iter().enumerate() {
            let a = i16x8_extend_low_i8x16(codes);
            let b = i16x8_extend_high_i8x16(codes);
            let parts = [
                i32x4_extend_low_i16x8(a),
                i32x4_extend_high_i16x8(a),
                i32x4_extend_low_i16x8(b),
                i32x4_extend_high_i16x8(b),
            ];
            for (i, part) in parts.into_iter().enumerate() {
                let term = f32x4_mul(f32x4_convert_i32x4(part), float(16 * half + 4 * i));
                sum[i] = f32x4_add(sum[i], term);
            }
        }
        for (total, sum) in total.iter_mut().zip(sum) {
            *total = f32x4_add(*total, f32x4_mul(sum, scale));
        }
    }
    let all = f32x4_add(f32x4_add(total[0], total[1]), f32x4_add(total[2], total[3]));
    f32x4_extract_lane::<0>(all)
        + f32x4_extract_lane::<1>(all)
        + f32x4_extract_lane::<2>(all)
        + f32x4_extract_lane::<3>(all)
}

#[cfg(not(any(target_arch = "aarch64", target_feature = "simd128")))]
pub(crate) use dot_plain as dot;

#[cfg_attr(
    any(target_arch = "aarch64", target_feature = "simd128"),
    allow(dead_code)
)]
pub(crate) fn dot_plain(row: &[u8], format: Format, x: &[f32]) -> f32 {
    let mut total = [0f32; 16];
    for ((scale, codes), x) in blocks(row, format).zip(x.as_chunks::<BLOCK>().0) {
        for i in 0..16 {
            let sum = f32::from(codes[i]) * x[i] + f32::from(codes[i + 16]) * x[i + 16];
            total[i] += scale * sum;
        }
    }
    total.iter().sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(n: usize, k: f32) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * k).sin() * 0.3).collect()
    }

    #[test]
    fn every_half_survives_a_round_trip() {
        for h in (0..=u16::MAX).filter(|h| h & 0x7c00 != 0x7c00) {
            assert_eq!(to_half(from_half(h)), h);
        }
        assert_eq!(from_half(0x3c00), 1.0);
        assert_eq!(from_half(0xc000), -2.0);
        assert_eq!(to_half(65_504.0), 0x7bff);
        assert_eq!(to_half(1e9), 0x7c00);
        // Halfway between two values: the even one.
        assert_eq!(to_half(1.0 + 1.0 / 2048.0), 0x3c00);
        assert_eq!(to_half(1.0 + 3.0 / 2048.0), 0x3c02);
    }

    #[test]
    fn stored_weights_stay_close() {
        let w = wave(320, 0.7);
        for (format, limit) in [(Format::Eight, 0.3 / 250.0), (Format::Four, 0.3 / 7.0)] {
            let mut raw = Vec::new();
            encode(&w, format, &mut raw).unwrap();
            assert_eq!(raw.len(), format.stride(320));
            for (a, b) in w.iter().zip(decode(&raw, format)) {
                assert!((a - b).abs() <= limit, "{format:?}: {a} became {b}");
            }
        }
    }

    #[test]
    fn layout_is_the_published_one() {
        // 0.5 * (-8, -7, .. 7), twice: exact in both formats' code range.
        let w: Vec<f32> = (0..32).map(|i| 0.5 * ((i % 16) as f32 - 8.0)).collect();
        let mut four = Vec::new();
        encode(&w, Format::Four, &mut four).unwrap();
        let mut want = 0x3800u16.to_le_bytes().to_vec();
        want.extend((0..16u8).map(|i| i | i << 4));
        assert_eq!(four, want);
        assert_eq!(decode(&four, Format::Four), w);
    }

    #[test]
    fn dots_agree_and_empty_blocks_work() {
        for format in [Format::Eight, Format::Four] {
            let (w, x) = (wave(256, 0.37), wave(256, 1.3));
            let mut raw = Vec::new();
            encode(&w, format, &mut raw).unwrap();
            let want: f32 = decode(&raw, format)
                .iter()
                .zip(&x)
                .map(|(a, b)| a * b)
                .sum();
            assert!((dot(&raw, format, &x) - want).abs() < 1e-5);
            assert!((dot_plain(&raw, format, &x) - want).abs() < 1e-5);
            raw.clear();
            encode(&[0.0; 32], format, &mut raw).unwrap();
            assert_eq!(decode(&raw, format), [0.0; 32]);
        }
        let mut raw = Vec::new();
        assert!(encode(&[0.0; 31], Format::Four, &mut raw).is_err());
        assert!(encode(&[f32::NAN; 32], Format::Four, &mut raw).is_err());
    }

    #[test]
    fn full_rounds_to_the_nearest() {
        let mut raw = Vec::new();
        let v = f32::from_bits(0x3f80_8001);
        encode(&[1.0, v, -2.5], Format::Full, &mut raw).unwrap();
        assert_eq!(raw, [0x80, 0x3f, 0x81, 0x3f, 0x20, 0xc0]);
    }
}

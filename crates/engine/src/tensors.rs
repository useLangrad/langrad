//! Reader for the safetensors format. Data only: no code in a checkpoint is
//! ever executed.

use anyhow::{Context, Result, bail, ensure};
use memmap2::Mmap;
use serde::Deserialize;
use std::{collections::HashMap, fs::File, path::Path, sync::Arc};

#[derive(Deserialize)]
struct Entry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

pub struct Checkpoint {
    map: Arc<Mmap>,
    data_start: usize,
    entries: HashMap<String, Entry>,
}

/// A bfloat16 matrix that stays memory-mapped, so the OS can reclaim it.
#[derive(Clone)]
pub struct Matrix {
    map: Arc<Mmap>,
    offset: usize,
    pub rows: usize,
    pub cols: usize,
}

impl Checkpoint {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: model files live in the content-addressed store and are never
        // modified in place after import.
        let map = unsafe { Mmap::map(&file)? };
        ensure!(map.len() >= 8, "checkpoint is truncated");
        let header_len = usize::try_from(u64::from_le_bytes(map[..8].try_into()?))?;
        ensure!(
            header_len <= 100_000_000 && header_len <= map.len() - 8,
            "checkpoint header length is invalid"
        );
        let data_start = 8 + header_len;
        let mut raw: HashMap<String, serde_json::Value> =
            serde_json::from_slice(&map[8..data_start]).context("checkpoint header")?;
        raw.remove("__metadata__");
        let mut entries = HashMap::new();
        for (name, value) in raw {
            let e: Entry = serde_json::from_value(value).with_context(|| name.clone())?;
            let [a, b] = e.data_offsets;
            ensure!(
                a <= b && b <= map.len() - data_start,
                "tensor {name} points outside the file"
            );
            let width = match e.dtype.as_str() {
                "BF16" => 2,
                other => bail!("tensor {name} has unsupported type {other}"),
            };
            let bytes = e
                .shape
                .iter()
                .try_fold(width, |n: usize, d| n.checked_mul(*d));
            ensure!(bytes == Some(b - a), "tensor {name} has the wrong size");
            entries.insert(name, e);
        }
        Ok(Self {
            map: Arc::new(map),
            data_start,
            entries,
        })
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    fn entry(&self, name: &str, shape: &[usize]) -> Result<usize> {
        let e = self
            .entries
            .get(name)
            .with_context(|| format!("checkpoint has no tensor {name}"))?;
        ensure!(
            e.shape == shape,
            "tensor {name} has shape {:?}, expected {shape:?}",
            e.shape
        );
        Ok(self.data_start + e.data_offsets[0])
    }

    pub fn matrix(&self, name: &str, rows: usize, cols: usize) -> Result<Matrix> {
        Ok(Matrix {
            offset: self.entry(name, &[rows, cols])?,
            map: self.map.clone(),
            rows,
            cols,
        })
    }

    pub fn vector(&self, name: &str, len: usize) -> Result<Vec<f32>> {
        let at = self.entry(name, &[len])?;
        Ok(widen(&self.map[at..at + 2 * len]).collect())
    }
}

fn widen(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from_bits(u32::from(u16::from_le_bytes(*b)) << 16))
}

impl Matrix {
    fn row_bytes(&self, i: usize) -> &[u8] {
        let start = self.offset + 2 * self.cols * i;
        &self.map[start..start + 2 * self.cols]
    }

    pub fn row(&self, i: usize) -> Vec<f32> {
        widen(self.row_bytes(i)).collect()
    }

    pub fn dot_row(&self, i: usize, x: &[f32]) -> f32 {
        assert_eq!(x.len(), self.cols);
        dot_bf16(self.row_bytes(i), x)
    }
}

/// Dot product in 16 independent lanes with a fixed summation order, so results
/// are reproducible. This loop is nearly all of the engine's running time.
#[cfg(target_arch = "aarch64")]
fn dot_bf16(row: &[u8], x: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let (rows, row_tail) = row.as_chunks::<32>();
    let (xs, x_tail) = x.as_chunks::<16>();
    // SAFETY: NEON is part of the aarch64 baseline, and every load stays inside
    // the fixed-size chunk it reads from. vld1q_u8 has no alignment needs.
    let body = unsafe {
        let mut acc = [vdupq_n_f32(0.0); 4];
        for (r, v) in rows.iter().zip(xs) {
            for half in 0..2 {
                let w = vreinterpretq_u16_u8(vld1q_u8(r.as_ptr().add(16 * half)));
                let lo = vreinterpretq_f32_u32(vshll_n_u16::<16>(vget_low_u16(w)));
                let hi = vreinterpretq_f32_u32(vshll_high_n_u16::<16>(w));
                let p = v.as_ptr().add(8 * half);
                acc[2 * half] = vfmaq_f32(acc[2 * half], lo, vld1q_f32(p));
                acc[2 * half + 1] = vfmaq_f32(acc[2 * half + 1], hi, vld1q_f32(p.add(4)));
            }
        }
        vaddvq_f32(vaddq_f32(
            vaddq_f32(acc[0], acc[1]),
            vaddq_f32(acc[2], acc[3]),
        ))
    };
    body + dot_bf16_scalar(row_tail, x_tail)
}

#[cfg(not(target_arch = "aarch64"))]
use dot_bf16_scalar as dot_bf16;

fn dot_bf16_scalar(row: &[u8], x: &[f32]) -> f32 {
    widen(row).zip(x).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(header: &str, data: &[u8]) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "ns-tensors-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let mut b = (header.len() as u64).to_le_bytes().to_vec();
        b.extend(header.as_bytes());
        b.extend(data);
        std::fs::write(&p, b).unwrap();
        p
    }

    #[test]
    fn dot_covers_lanes_and_tail() {
        let one = 0x3f80u16.to_le_bytes();
        let data: Vec<u8> = one.repeat(19);
        let p = write(
            r#"{"w":{"dtype":"BF16","shape":[1,19],"data_offsets":[0,38]}}"#,
            &data,
        );
        let m = Checkpoint::open(&p).unwrap().matrix("w", 1, 19).unwrap();
        let x: Vec<f32> = (1..=19).map(|v| v as f32).collect();
        assert_eq!(m.dot_row(0, &x), 190.0);
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn fast_dot_agrees_with_plain_dot() {
        for n in [0, 1, 15, 16, 17, 31, 64, 100] {
            let v = |i: usize, k: usize| ((i * k + 7) % 23) as f32 - 11.0;
            let row: Vec<u8> = (0..n)
                .flat_map(|i| ((v(i, 5).to_bits() >> 16) as u16).to_le_bytes())
                .collect();
            let x: Vec<f32> = (0..n).map(|i| v(i, 3)).collect();
            assert_eq!(dot_bf16(&row, &x), dot_bf16_scalar(&row, &x), "length {n}");
        }
    }

    #[test]
    fn rejects_malformed_files() {
        for (header, data) in [
            (
                r#"{"w":{"dtype":"BF16","shape":[4],"data_offsets":[0,8]}}"#,
                &[0u8; 4][..],
            ),
            (
                r#"{"w":{"dtype":"BF16","shape":[3],"data_offsets":[0,8]}}"#,
                &[0u8; 8][..],
            ),
            (
                r#"{"w":{"dtype":"F64","shape":[1],"data_offsets":[0,8]}}"#,
                &[0u8; 8][..],
            ),
            ("not json", &[][..]),
        ] {
            let p = write(header, data);
            assert!(Checkpoint::open(&p).is_err(), "{header}");
            std::fs::remove_file(p).unwrap();
        }
    }
}

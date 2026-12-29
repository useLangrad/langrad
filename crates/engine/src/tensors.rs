//! Reader for the safetensors format. Data only: no code in a checkpoint is
//! ever executed.

use crate::{
    Config,
    adapter::Lora,
    quant::{self, Format},
};
use anyhow::{Context, Result, bail, ensure};
use memmap2::Mmap;
use rayon::prelude::*;
use serde::Deserialize;
use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::Arc,
};

#[derive(Deserialize)]
struct Entry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

/// One or more safetensors files read as a single set of tensors.
#[derive(Default)]
pub struct Checkpoint {
    entries: HashMap<String, Stored>,
}

/// The bytes of a file: memory-mapped, or handed over by a web page.
type Bytes = Arc<dyn std::ops::Deref<Target = [u8]> + Send + Sync>;

struct Stored {
    map: Bytes,
    offset: usize,
    shape: Vec<usize>,
    /// Rows of 8 or 4 bit blocks, saved as plain bytes
    small: bool,
}

/// A matrix that stays memory-mapped, so the OS can reclaim it.
#[derive(Clone)]
pub struct Matrix {
    map: Bytes,
    offset: usize,
    pub rows: usize,
    pub cols: usize,
    pub format: Format,
}

impl Checkpoint {
    /// Open `model.safetensors`, or the parts named by its index file.
    pub fn open_dir(dir: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct Index {
            weight_map: HashMap<String, String>,
        }
        let index = dir.join("model.safetensors.index.json");
        if !index.exists() {
            return Self::open(&dir.join("model.safetensors"));
        }
        let index: Index = serde_json::from_slice(&std::fs::read(index)?).context("model index")?;
        let mut all = Self::default();
        for part in index.weight_map.into_values().collect::<BTreeSet<_>>() {
            ensure!(
                Path::new(&part).file_name() == Some(part.as_ref()),
                "model index names a file outside its folder: {part:?}"
            );
            for (name, entry) in Self::open(&dir.join(part))?.entries {
                ensure!(
                    all.entries.insert(name.clone(), entry).is_none(),
                    "tensor {name} appears in two files"
                );
            }
        }
        Ok(all)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: model files live in the content-addressed store and are never
        // modified in place after import.
        Self::read(Arc::new(unsafe { Mmap::map(&file)? }))
    }

    /// Read a checkpoint that is already in memory.
    pub fn read(map: Bytes) -> Result<Self> {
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
                "U8" => 1,
                other => bail!("tensor {name} has unsupported type {other}"),
            };
            let bytes = e
                .shape
                .iter()
                .try_fold(width, |n: usize, d| n.checked_mul(*d));
            ensure!(bytes == Some(b - a), "tensor {name} has the wrong size");
            let stored = Stored {
                map: map.clone(),
                offset: data_start + a,
                shape: e.shape,
                small: width == 1,
            };
            entries.insert(name, stored);
        }
        Ok(Self { entries })
    }

    /// Every tensor's name and shape in numbers, sorted by name.
    pub(crate) fn names(&self) -> Vec<(&str, &[usize])> {
        let mut all: Vec<_> = self
            .entries
            .iter()
            .map(|(name, s)| (name.as_str(), s.shape.as_slice()))
            .collect();
        all.sort();
        all
    }

    fn entry(&self, name: &str) -> Result<&Stored> {
        self.entries
            .get(name)
            .with_context(|| format!("checkpoint has no tensor {name}"))
    }

    pub fn matrix(&self, name: &str, rows: usize, cols: usize) -> Result<Matrix> {
        let s = self.entry(name)?;
        let fits = |f: &Format| s.shape == [rows, f.stride(cols)] && cols.is_multiple_of(32);
        let format = if s.small {
            [Format::Eight, Format::Four].into_iter().find(fits)
        } else {
            (s.shape == [rows, cols]).then_some(Format::Full)
        };
        let format = format.with_context(|| {
            format!(
                "tensor {name} has shape {:?}, expected {:?}",
                s.shape,
                [rows, cols]
            )
        })?;
        Ok(Matrix {
            map: s.map.clone(),
            offset: s.offset,
            rows,
            cols,
            format,
        })
    }

    pub fn vector(&self, name: &str, len: usize) -> Result<Vec<f32>> {
        let s = self.entry(name)?;
        ensure!(
            s.shape == [len] && !s.small,
            "tensor {name} has shape {:?}, expected {:?}",
            s.shape,
            [len]
        );
        Ok(widen(&s.map[s.offset..s.offset + 2 * len]).collect())
    }
}

/// Copy a published model's weights with its matrices in fewer bits.
pub(crate) fn shrink(dir: &Path, format: Format, path: &Path) -> Result<()> {
    let from = Checkpoint::open_dir(dir)?;
    let one_table = Config::load(dir)?.tie_word_embeddings;
    let mut header = serde_json::Map::new();
    let (mut at, mut all) = (0, Vec::new());
    for (name, shape) in from.names() {
        // Some files repeat the word table under a second name.
        if one_table && name == "lm_head.weight" {
            continue;
        }
        let (m, format) = match *shape {
            [rows, cols] => {
                let words = name.starts_with("model.embed_tokens") || name.starts_with("lm_head");
                let format = if words { format.for_words() } else { format };
                ensure!(
                    cols.is_multiple_of(quant::BLOCK),
                    "this model's layers do not divide into blocks of {}",
                    quant::BLOCK
                );
                (from.matrix(name, rows, cols)?, format)
            }
            // Short lists of numbers stay as they are.
            [len] => {
                let s = from.entry(name)?;
                let one = Matrix {
                    map: s.map.clone(),
                    offset: s.offset,
                    rows: 1,
                    cols: len,
                    format: Format::Full,
                };
                (one, Format::Full)
            }
            _ => bail!("tensor {name} has an unexpected shape"),
        };
        let stride = format.stride(m.cols);
        let end = at + stride * m.rows;
        let (kind, shape) = match shape {
            [len] => ("BF16", vec![*len]),
            _ => ("U8", vec![m.rows, stride]),
        };
        let entry = serde_json::json!({"dtype": kind, "shape": shape, "data_offsets": [at, end]});
        header.insert(name.into(), entry);
        at = end;
        all.push((m, format));
    }
    let mut header = serde_json::to_vec(&header)?;
    header.resize(header.len().next_multiple_of(8), b' ');
    let mut f = BufWriter::new(File::create(path)?);
    f.write_all(&(header.len() as u64).to_le_bytes())?;
    f.write_all(&header)?;
    for (m, format) in all {
        f.write_all(&m.rewrite(format, None)?)?;
    }
    f.into_inner()?.sync_all()?;
    Ok(())
}

/// Write f32 vectors and one metadata string, replacing `path` in one step.
pub fn save_f32(path: &Path, note: &str, tensors: &[(String, &[f32])]) -> Result<()> {
    let temporary = path.with_extension("partial");
    let mut f = BufWriter::new(File::create(&temporary)?);
    write_f32(&mut f, note, tensors)?;
    f.into_inner()?.sync_all()?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// Like `save_f32`, for places without a disk.
pub fn write_f32(f: &mut dyn Write, note: &str, tensors: &[(String, &[f32])]) -> Result<()> {
    let mut header = serde_json::Map::new();
    header.insert("__metadata__".into(), serde_json::json!({ "note": note }));
    let mut at = 0;
    for (name, data) in tensors {
        let end = at + 4 * data.len();
        header.insert(
            name.clone(),
            serde_json::json!({"dtype": "F32", "shape": [data.len()], "data_offsets": [at, end]}),
        );
        at = end;
    }
    let mut header = serde_json::to_vec(&header)?;
    header.resize(header.len().next_multiple_of(8), b' ');
    f.write_all(&(header.len() as u64).to_le_bytes())?;
    f.write_all(&header)?;
    for v in tensors.iter().flat_map(|(_, data)| *data) {
        f.write_all(&v.to_le_bytes())?;
    }
    Ok(())
}

/// Read a file written by `save_f32`.
pub fn load_f32(path: &Path) -> Result<(String, HashMap<String, Vec<f32>>)> {
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    read_f32(&raw)
}

/// Like `load_f32`, from the contents of the file.
pub fn read_f32(raw: &[u8]) -> Result<(String, HashMap<String, Vec<f32>>)> {
    let (len, rest) = raw.split_first_chunk::<8>().context("file is truncated")?;
    let len = usize::try_from(u64::from_le_bytes(*len))?;
    ensure!(len <= rest.len(), "file is truncated");
    let (header, data) = rest.split_at(len);
    let mut header: HashMap<String, serde_json::Value> = serde_json::from_slice(header)?;
    let note = header
        .remove("__metadata__")
        .and_then(|m| Some(m.get("note")?.as_str()?.to_string()))
        .context("file has no description")?;
    let mut out = HashMap::new();
    for (name, value) in header {
        let e: Entry = serde_json::from_value(value)?;
        let [a, b] = e.data_offsets;
        ensure!(
            e.dtype == "F32"
                && a <= b
                && b <= data.len()
                && e.shape == [(b - a) / 4]
                && (b - a) % 4 == 0,
            "tensor {name} is damaged"
        );
        let values = data[a..b]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| f32::from_le_bytes(*v))
            .collect();
        out.insert(name, values);
    }
    Ok((note, out))
}

fn widen(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from_bits(u32::from(u16::from_le_bytes(*b)) << 16))
}

impl Matrix {
    /// The whole matrix in another format, with a trained add-on worked in.
    pub(crate) fn rewrite(&self, format: Format, addon: Option<(&Lora, f32)>) -> Result<Vec<u8>> {
        if format == self.format && addon.is_none() {
            return Ok(self.bytes().to_vec());
        }
        ensure!(
            self.format == Format::Full,
            "start from the 16 bit model; this one already lost precision"
        );
        let rows: Vec<Vec<u8>> = (0..self.rows)
            .into_par_iter()
            .map(|i| {
                let mut row = self.row(i);
                if let Some((l, scale)) = addon {
                    let b = &l.b[i * l.rank..(i + 1) * l.rank];
                    for (b, a) in b.iter().zip(l.a.chunks_exact(self.cols)) {
                        row.iter_mut().zip(a).for_each(|(w, a)| *w += scale * b * a);
                    }
                }
                let mut out = Vec::with_capacity(format.stride(self.cols));
                quant::encode(&row, format, &mut out)?;
                Ok(out)
            })
            .collect::<Result<_>>()?;
        Ok(rows.concat())
    }

    /// Every row, as stored.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.map[self.offset..self.offset + self.format.stride(self.cols) * self.rows]
    }

    pub(crate) fn row_bytes(&self, i: usize) -> &[u8] {
        let stride = self.format.stride(self.cols);
        let start = self.offset + stride * i;
        &self.map[start..start + stride]
    }

    pub fn row(&self, i: usize) -> Vec<f32> {
        match self.format {
            Format::Full => widen(self.row_bytes(i)).collect(),
            small => quant::decode(self.row_bytes(i), small),
        }
    }

    /// `out += scale * row(i)`
    pub(crate) fn add_row(&self, i: usize, scale: f32, out: &mut [f32]) {
        if self.format == Format::Full {
            for (o, w) in out.iter_mut().zip(widen(self.row_bytes(i))) {
                *o += scale * w;
            }
        } else {
            for (o, w) in out.iter_mut().zip(self.row(i)) {
                *o += scale * w;
            }
        }
    }

    pub fn dot_row(&self, i: usize, x: &[f32]) -> f32 {
        assert_eq!(x.len(), self.cols);
        match self.format {
            Format::Full => dot_bf16(self.row_bytes(i), x),
            small => quant::dot(self.row_bytes(i), small, x),
        }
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

/// Written so that compilers can use the wide instructions of any processor.
fn dot_bf16_scalar(row: &[u8], x: &[f32]) -> f32 {
    let (rows, row_tail) = row.as_chunks::<32>();
    let (xs, x_tail) = x.as_chunks::<16>();
    let mut acc = [0f32; 16];
    for (r, x) in rows.iter().zip(xs) {
        for i in 0..16 {
            let w = u32::from(u16::from_le_bytes([r[2 * i], r[2 * i + 1]])) << 16;
            acc[i] += f32::from_bits(w) * x[i];
        }
    }
    let tail: f32 = widen(row_tail).zip(x_tail).map(|(a, b)| a * b).sum();
    acc.iter().sum::<f32>() + tail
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
    fn split_models_load_and_cannot_point_elsewhere() {
        let dir = std::env::temp_dir().join(format!("ns-split-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (file, name) in [("a.safetensors", "x"), ("b.safetensors", "y")] {
            let header =
                format!(r#"{{"{name}":{{"dtype":"BF16","shape":[1],"data_offsets":[0,2]}}}}"#);
            std::fs::rename(write(&header, &[0x80, 0x3f]), dir.join(file)).unwrap();
        }
        let index = |b: &str| {
            let text = format!(r#"{{"weight_map":{{"x":"a.safetensors","y":"{b}"}}}}"#);
            std::fs::write(dir.join("model.safetensors.index.json"), text).unwrap();
            Checkpoint::open_dir(&dir)
        };
        let both = index("b.safetensors").unwrap();
        assert_eq!(both.vector("x", 1).unwrap(), [1.0]);
        assert_eq!(both.vector("y", 1).unwrap(), [1.0]);
        assert!(index("../b.safetensors").is_err());
        assert!(index("missing.safetensors").is_err());
        std::fs::remove_dir_all(dir).unwrap();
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

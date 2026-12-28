//! Reader for the safetensors format. Data only: no code in a checkpoint is
//! ever executed.

use anyhow::{Context, Result, bail, ensure};
use memmap2::Mmap;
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
    /// Tensor name to its file, shape and byte offset in that file.
    entries: HashMap<String, (Arc<Mmap>, Vec<usize>, usize)>,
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
        let map = Arc::new(unsafe { Mmap::map(&file)? });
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
            entries.insert(name, (map.clone(), e.shape, data_start + a));
        }
        Ok(Self { entries })
    }

    fn entry(&self, name: &str, shape: &[usize]) -> Result<(&Arc<Mmap>, usize)> {
        let (map, actual, offset) = self
            .entries
            .get(name)
            .with_context(|| format!("checkpoint has no tensor {name}"))?;
        ensure!(
            actual == shape,
            "tensor {name} has shape {actual:?}, expected {shape:?}"
        );
        Ok((map, *offset))
    }

    pub fn matrix(&self, name: &str, rows: usize, cols: usize) -> Result<Matrix> {
        let (map, offset) = self.entry(name, &[rows, cols])?;
        Ok(Matrix {
            map: map.clone(),
            offset,
            rows,
            cols,
        })
    }

    pub fn vector(&self, name: &str, len: usize) -> Result<Vec<f32>> {
        let (map, at) = self.entry(name, &[len])?;
        Ok(widen(&map[at..at + 2 * len]).collect())
    }
}

/// Write f32 vectors and one metadata string, replacing `path` in one step.
pub fn save_f32(path: &Path, note: &str, tensors: &[(String, &[f32])]) -> Result<()> {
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
    let temporary = path.with_extension("partial");
    let mut f = BufWriter::new(File::create(&temporary)?);
    f.write_all(&(header.len() as u64).to_le_bytes())?;
    f.write_all(&header)?;
    for v in tensors.iter().flat_map(|(_, data)| *data) {
        f.write_all(&v.to_le_bytes())?;
    }
    f.into_inner()?.sync_all()?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// Read a file written by `save_f32`.
pub fn load_f32(path: &Path) -> Result<(String, HashMap<String, Vec<f32>>)> {
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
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
    /// Every row, as little-endian bfloat16.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.map[self.offset..self.offset + 2 * self.rows * self.cols]
    }

    fn row_bytes(&self, i: usize) -> &[u8] {
        let start = self.offset + 2 * self.cols * i;
        &self.map[start..start + 2 * self.cols]
    }

    pub fn row(&self, i: usize) -> Vec<f32> {
        widen(self.row_bytes(i)).collect()
    }

    /// `out += scale * row(i)`
    pub(crate) fn add_row(&self, i: usize, scale: f32, out: &mut [f32]) {
        for (o, w) in out.iter_mut().zip(widen(self.row_bytes(i))) {
            *o += scale * w;
        }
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

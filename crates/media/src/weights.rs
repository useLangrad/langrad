//! Reads weights from safetensors files and from PyTorch archives. A PyTorch
//! archive describes its tensors with a small program for Python's `pickle`.
//! Here that program is only read for names, shapes and places: nothing in it
//! is ever run, and anything unexpected is refused.

use anyhow::{Context, Result, bail, ensure};
use memmap2::Mmap;
use serde::Deserialize;
use std::{collections::HashMap, fs::File, path::Path, sync::Arc};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    F32,
    F16,
    Bf16,
}

impl Kind {
    fn width(self) -> usize {
        if self == Self::F32 { 4 } else { 2 }
    }
}

#[derive(Clone)]
pub struct Stored {
    map: Arc<Mmap>,
    at: usize,
    pub kind: Kind,
    pub shape: Vec<usize>,
}

impl Stored {
    pub fn len(&self) -> usize {
        self.shape.iter().product()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Lets the system read this in large pieces before it is used. Without
    /// this, a computer short of memory reads it again page by page.
    pub fn soon(&self) {
        // Only a hint, so nothing depends on whether it worked.
        #[cfg(unix)]
        let _ = self.map.advise_range(
            memmap2::Advice::WillNeed,
            self.at,
            self.len() * self.kind.width(),
        );
    }

    /// Numbers `from..from + out.len()` as f32.
    pub fn read(&self, from: usize, out: &mut [f32]) {
        let w = self.kind.width();
        let bytes = &self.map[self.at + from * w..self.at + (from + out.len()) * w];
        match self.kind {
            Kind::F32 => {
                for (o, b) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
                    *o = f32::from_le_bytes(*b);
                }
            }
            Kind::Bf16 => {
                for (o, b) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
                    *o = f32::from_bits(u32::from(u16::from_le_bytes(*b)) << 16);
                }
            }
            Kind::F16 => {
                for (o, b) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
                    *o = half(u16::from_le_bytes(*b));
                }
            }
        }
    }

    pub fn all(&self) -> Vec<f32> {
        let mut v = vec![0.0; self.len()];
        self.read(0, &mut v);
        v
    }
}

fn half(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let (e, f) = (u32::from(h >> 10) & 31, u32::from(h & 1023));
    let size = match e {
        0 => (f as f32 / 16_777_216.0).to_bits(),
        31 => 0x7f80_0000 | f << 13,
        _ => (e + 112) << 23 | f << 13,
    };
    f32::from_bits(sign | size)
}

#[derive(Default)]
pub struct Weights {
    all: HashMap<String, Stored>,
}

impl Weights {
    /// Open one or more files as a single set of tensors.
    pub fn open(paths: &[&Path]) -> Result<Self> {
        let mut out = Self::default();
        for path in paths {
            let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
            // SAFETY: installed model files are never modified in place.
            let map = Arc::new(unsafe { Mmap::map(&file)? });
            let part = if map.starts_with(b"PK\x03\x04") {
                torch(&map)
            } else {
                safetensors(&map)
            }
            .with_context(|| format!("reading {}", path.display()))?;
            for (name, stored) in part {
                ensure!(
                    out.all.insert(name.clone(), stored).is_none(),
                    "tensor {name} appears twice"
                );
            }
        }
        Ok(out)
    }

    pub fn has(&self, name: &str) -> bool {
        self.all.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.all.keys().map(String::as_str)
    }

    /// Announce all tensors whose names begin like this.
    pub fn soon(&self, prefix: &str) {
        for (name, s) in &self.all {
            if name.starts_with(prefix) {
                s.soon();
            }
        }
    }

    pub fn stored(&self, name: &str) -> Result<&Stored> {
        self.all
            .get(name)
            .with_context(|| format!("the model has no tensor {name}"))
    }

    /// A tensor of exactly this shape.
    pub fn get(&self, name: &str, shape: &[usize]) -> Result<Vec<f32>> {
        let s = self.stored(name)?;
        ensure!(
            s.shape == shape,
            "tensor {name} has shape {:?}, expected {shape:?}",
            s.shape
        );
        Ok(s.all())
    }
}

fn place(map: &Arc<Mmap>, at: usize, kind: Kind, shape: Vec<usize>) -> Result<Stored> {
    let bytes = shape
        .iter()
        .try_fold(kind.width(), |n: usize, d| n.checked_mul(*d))
        .and_then(|n| n.checked_add(at));
    ensure!(
        bytes.is_some_and(|end| end <= map.len()),
        "a tensor points outside the file"
    );
    Ok(Stored {
        map: map.clone(),
        at,
        kind,
        shape,
    })
}

fn safetensors(map: &Arc<Mmap>) -> Result<Vec<(String, Stored)>> {
    #[derive(Deserialize)]
    struct Entry {
        dtype: String,
        shape: Vec<usize>,
        data_offsets: [usize; 2],
    }
    let (len, rest) = map.split_first_chunk::<8>().context("file is truncated")?;
    let len = usize::try_from(u64::from_le_bytes(*len))?;
    ensure!(len <= rest.len(), "file is truncated");
    let mut header: HashMap<String, serde_json::Value> = serde_json::from_slice(&rest[..len])?;
    header.remove("__metadata__");
    let mut out = Vec::new();
    for (name, value) in header {
        let e: Entry = serde_json::from_value(value).with_context(|| name.clone())?;
        let kind = match e.dtype.as_str() {
            "F32" => Kind::F32,
            "F16" => Kind::F16,
            "BF16" => Kind::Bf16,
            // Counters that only training needs
            "I64" | "I32" => continue,
            other => bail!("tensor {name} has unsupported type {other}"),
        };
        let start = e.data_offsets[0]
            .checked_add(8 + len)
            .context("a tensor points outside the file")?;
        let stored = place(map, start, kind, e.shape)?;
        ensure!(
            e.data_offsets[1].checked_sub(e.data_offsets[0]) == Some(stored.len() * kind.width()),
            "tensor {name} has the wrong size"
        );
        out.push((name, stored));
    }
    Ok(out)
}

/// Files inside an uncompressed zip archive: name and place of the bytes.
fn unzip(map: &[u8]) -> Result<HashMap<String, (usize, usize)>> {
    let u16_at = |i: usize| -> Result<usize> {
        let b = map.get(i..i + 2).context("archive is truncated")?;
        Ok(usize::from(u16::from_le_bytes(b.try_into()?)))
    };
    let u32_at = |i: usize| -> Result<usize> {
        let b = map.get(i..i + 4).context("archive is truncated")?;
        Ok(u32::from_le_bytes(b.try_into()?) as usize)
    };
    let tail = map.len().saturating_sub(65_557);
    let end = map[tail..]
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .context("archive has no list of files")?
        + tail;
    let (count, mut at) = (u16_at(end + 10)?, u32_at(end + 16)?);
    let mut out = HashMap::new();
    for _ in 0..count {
        ensure!(u32_at(at)? == 0x0201_4b50, "archive list is damaged");
        ensure!(u16_at(at + 10)? == 0, "archive is compressed");
        let (size, name, extra, note) = (
            u32_at(at + 24)?,
            u16_at(at + 28)?,
            u16_at(at + 30)?,
            u16_at(at + 32)?,
        );
        let head = u32_at(at + 42)?;
        let text = map.get(at + 46..at + 46 + name).context("damaged")?;
        let start = head + 30 + u16_at(head + 26)? + u16_at(head + 28)?;
        ensure!(
            start.checked_add(size).is_some_and(|e| e <= map.len()),
            "archive is truncated"
        );
        out.insert(String::from_utf8(text.to_vec())?, (start, size));
        at += 46 + name + extra + note;
    }
    Ok(out)
}

/// The few kinds of values a file of tensors is made of.
#[derive(Clone, Debug)]
enum Value {
    Mark,
    None,
    Int(i64),
    Text(String),
    /// The name of something in Python; never looked up
    Global(String),
    Tuple(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    /// Type and file of the numbers
    Storage(Kind, String),
    Tensor {
        kind: Kind,
        file: String,
        offset: usize,
        shape: Vec<usize>,
    },
}

fn tensor(args: Vec<Value>) -> Result<Value> {
    let ints = |v: &Value| -> Result<Vec<usize>> {
        let Value::Tuple(v) = v else {
            bail!("a tensor's shape is damaged")
        };
        v.iter()
            .map(|v| match v {
                Value::Int(i) => Ok(usize::try_from(*i)?),
                _ => bail!("a tensor's shape is damaged"),
            })
            .collect()
    };
    let [
        Value::Storage(kind, file),
        Value::Int(offset),
        shape,
        steps,
        ..,
    ] = args.as_slice()
    else {
        bail!("a tensor is described in an unknown way")
    };
    let (shape, steps) = (ints(shape)?, ints(steps)?);
    let mut step = 1;
    for (n, s) in shape.iter().zip(&steps).rev() {
        ensure!(*n == 1 || *s == step, "a tensor is not stored in order");
        step *= n;
    }
    Ok(Value::Tensor {
        kind: *kind,
        file: file.clone(),
        offset: usize::try_from(*offset)?,
        shape,
    })
}

fn unpickle(code: &[u8]) -> Result<Value> {
    let mut stack: Vec<Value> = Vec::new();
    let mut memo: HashMap<usize, Value> = HashMap::new();
    let mut at = 0;
    let mut take = |n: usize| -> Result<&[u8]> {
        let b = code.get(at..at + n).context("description is truncated")?;
        at += n;
        Ok(b)
    };
    fn pop(s: &mut Vec<Value>) -> Result<Value> {
        s.pop().context("description is damaged")
    }
    fn group(s: &mut Vec<Value>) -> Result<Vec<Value>> {
        let m = s
            .iter()
            .rposition(|v| matches!(v, Value::Mark))
            .context("description is damaged")?;
        let v = s.split_off(m + 1);
        s.pop();
        Ok(v)
    }
    let int = |b: &[u8]| b.iter().rev().fold(0usize, |n, b| n << 8 | usize::from(*b));
    loop {
        let op = take(1)?[0];
        match op {
            0x80 => {
                take(1)?;
            }
            b'(' => stack.push(Value::Mark),
            b'}' => stack.push(Value::Dict(Vec::new())),
            b')' => stack.push(Value::Tuple(Vec::new())),
            b'N' => stack.push(Value::None),
            0x88 | 0x89 => stack.push(Value::Int(i64::from(op == 0x88))),
            b'K' => {
                let v = int(take(1)?);
                stack.push(Value::Int(v as i64));
            }
            b'M' => {
                let v = int(take(2)?);
                stack.push(Value::Int(v as i64));
            }
            b'J' => {
                let v = i32::from_le_bytes(take(4)?.try_into()?);
                stack.push(Value::Int(v.into()));
            }
            0x8a => {
                let n = int(take(1)?);
                ensure!(n < 8, "a number is too large");
                let v = int(take(n)?);
                stack.push(Value::Int(v as i64));
            }
            b'X' => {
                let n = int(take(4)?);
                let v = String::from_utf8(take(n)?.to_vec())?;
                stack.push(Value::Text(v));
            }
            b'c' => {
                let mut name = String::new();
                for _ in 0..2 {
                    loop {
                        let b = take(1)?[0];
                        if b == b'\n' {
                            break;
                        }
                        name.push(char::from(b));
                    }
                    name.push(' ');
                }
                stack.push(Value::Global(name.trim_end().to_string()));
            }
            b'q' | b'r' => {
                let i = int(take(if op == b'q' { 1 } else { 4 })?);
                memo.insert(i, stack.last().context("description is damaged")?.clone());
            }
            b'h' | b'j' => {
                let i = int(take(if op == b'h' { 1 } else { 4 })?);
                stack.push(memo.get(&i).context("description is damaged")?.clone());
            }
            b't' => {
                let v = group(&mut stack)?;
                stack.push(Value::Tuple(v));
            }
            0x85..=0x87 => {
                let n = usize::from(op - 0x84);
                ensure!(stack.len() >= n, "description is damaged");
                let v = stack.split_off(stack.len() - n);
                stack.push(Value::Tuple(v));
            }
            b'Q' => {
                let Value::Tuple(v) = pop(&mut stack)? else {
                    bail!("description is damaged")
                };
                let [_, Value::Global(kind), Value::Text(file), ..] = v.as_slice() else {
                    bail!("numbers are described in an unknown way")
                };
                let kind = match kind.as_str() {
                    "torch FloatStorage" => Kind::F32,
                    "torch HalfStorage" => Kind::F16,
                    "torch BFloat16Storage" => Kind::Bf16,
                    // Counters that only training needs; as wide as nothing we read
                    "torch LongStorage" => Kind::F32,
                    other => bail!("unsupported numbers: {other}"),
                };
                stack.push(Value::Storage(kind, file.clone()));
            }
            b'R' => {
                let Value::Tuple(args) = pop(&mut stack)? else {
                    bail!("description is damaged")
                };
                let Value::Global(what) = pop(&mut stack)? else {
                    bail!("description is damaged")
                };
                stack.push(match what.as_str() {
                    "collections OrderedDict" => Value::Dict(Vec::new()),
                    "torch._utils _rebuild_tensor_v2" => tensor(args)?,
                    other => bail!("the file asks for {other}, which is refused"),
                });
            }
            b's' | b'u' => {
                let items = if op == b'u' {
                    group(&mut stack)?
                } else {
                    let v = pop(&mut stack)?;
                    vec![pop(&mut stack)?, v]
                };
                let Some(Value::Dict(d)) = stack.last_mut() else {
                    bail!("description is damaged")
                };
                let mut items = items.into_iter();
                while let (Some(k), Some(v)) = (items.next(), items.next()) {
                    d.push((k, v));
                }
            }
            // Extra attributes of a dictionary, such as version numbers
            b'b' => {
                pop(&mut stack)?;
            }
            b'.' => return pop(&mut stack),
            other => bail!("the file uses step {other:#x}, which is refused"),
        }
    }
}

fn torch(map: &Arc<Mmap>) -> Result<Vec<(String, Stored)>> {
    let files = unzip(map)?;
    let (name, (at, size)) = files
        .iter()
        .find(|(n, _)| n.ends_with("/data.pkl"))
        .context("not a PyTorch file")?;
    let folder = name.trim_end_matches("data.pkl");
    let mut out = Vec::new();
    let mut open = vec![(String::new(), unpickle(&map[*at..at + size])?)];
    while let Some((path, v)) = open.pop() {
        match v {
            Value::Dict(d) => {
                for (k, v) in d {
                    let Value::Text(k) = k else {
                        bail!("a tensor has no name")
                    };
                    // Models trained on several cards repeat this word.
                    let k = k.strip_prefix("module.").unwrap_or(&k);
                    let path = if path.is_empty() {
                        k.to_string()
                    } else {
                        format!("{path}.{k}")
                    };
                    open.push((path, v));
                }
            }
            Value::Tensor {
                kind,
                file,
                offset,
                shape,
            } => {
                // Single counters are not needed.
                if shape.is_empty() {
                    continue;
                }
                let (start, size) = files
                    .get(&format!("{folder}data/{file}"))
                    .context("the numbers of a tensor are missing")?;
                let s = place(map, start + offset * kind.width(), kind, shape)?;
                ensure!(
                    offset * kind.width() + s.len() * kind.width() <= *size,
                    "a tensor is larger than its numbers"
                );
                out.push((path, s));
            }
            _ => bail!("the file holds something other than tensors"),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_in_a_file_are_refused() {
        // What `pickle` would run as os.system("true")
        let bad = b"\x80\x02cos\nsystem\nX\x04\x00\x00\x00true\x85R.";
        let e = unpickle(bad).unwrap_err().to_string();
        assert!(e.contains("os system, which is refused"), "{e}");
        assert!(unpickle(b"\x80\x02}").is_err());
        assert!(unpickle(b"\x80\x02}.").is_ok());
    }

    #[test]
    fn half_numbers() {
        assert_eq!(
            [0x3c00, 0xc000, 0x0001, 0x3555].map(half),
            [1.0, -2.0, 5.960_464_5e-8, 0.333_251_95]
        );
    }
}

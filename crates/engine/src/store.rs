//! Verified model storage. A model becomes visible only once every file matches
//! the SHA-256 pinned in its manifest.

use crate::{quant::Format, tensors::shrink};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub name: String,
    pub license: String,
    pub source: String,
    pub revision: String,
    pub files: Vec<ManifestFile>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManifestFile {
    pub path: String,
    /// Where the source keeps it, if that is not `path`: a path there, or a
    /// whole address
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// If the source keeps it cut into parts: their paths there, in order
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    pub size: u64,
    pub sha256: String,
}

/// Files that are installed with a model if it has them.
pub const MAY_COME: [&str; 7] = [
    "tokenizer_config.json",
    "generation_config.json",
    "chat_template.jinja",
    "LICENSE",
    "LICENSE.txt",
    "LICENSE.md",
    "NOTICE",
];

/// Where everybody can get a model
const PUBLIC: [&str; 2] = ["https://huggingface.co/", "https://langrad.com/"];

/// Names become path components, so only plain ones are allowed.
pub fn plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

impl Manifest {
    pub fn read(path: &Path) -> Result<Self> {
        let raw = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let m: Self = serde_json::from_slice(&raw).context("model manifest")?;
        m.check()?;
        Ok(m)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            plain(&self.name),
            "manifest name {:?} is not allowed",
            self.name
        );
        for f in &self.files {
            ensure!(plain(&f.path), "file name {:?} is not allowed", f.path);
        }
        Ok(())
    }

    /// Whether others can get the same model, from a place that is known.
    pub fn is_public(&self) -> bool {
        let known = |at: &str| PUBLIC.iter().any(|p| at.starts_with(p));
        let near = |f: &ManifestFile| {
            f.from
                .as_deref()
                .is_none_or(|a| !a.contains("://") || known(a))
        };
        (known(&self.source) || (self.source == "built-in" && self.name == "langrad-tiny"))
            && self.files.iter().all(near)
    }

    /// Whether both are the same model: its settings, its words and its weights.
    pub fn same_model(&self, other: &Self) -> bool {
        let parts = |m: &Self| {
            let matters = |f: &&ManifestFile| {
                ["config.json", "tokenizer.json"].contains(&f.path.as_str())
                    || f.path.ends_with(".safetensors")
            };
            let mut all: Vec<_> = m.files.iter().filter(matters).collect();
            all.sort_by(|a, b| a.path.cmp(&b.path));
            all.into_iter()
                .map(|f| (f.path.clone(), f.sha256.to_lowercase()))
                .collect::<Vec<_>>()
        };
        parts(self) == parts(other)
    }
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(home: &Path) -> Self {
        Self {
            root: home.join("models"),
        }
    }

    pub fn list(&self) -> Result<Vec<Manifest>> {
        let mut out = Vec::new();
        let Ok(dir) = fs::read_dir(&self.root) else {
            return Ok(out);
        };
        for e in dir {
            let p = e?.path().join("manifest.json");
            if p.is_file() {
                out.push(Manifest::read(&p)?);
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn path(&self, name: &str) -> Result<PathBuf> {
        ensure!(plain(name), "model name {name:?} is not allowed");
        let p = self.root.join(name);
        ensure!(
            p.join("manifest.json").is_file(),
            "model {name} is not installed; run `langrad models import`"
        );
        Ok(p)
    }

    /// Re-hash an installed model.
    pub fn verify(&self, name: &str) -> Result<()> {
        let dir = self.path(name)?;
        for f in Manifest::read(&dir.join("manifest.json"))?.files {
            let mut file = fs::File::open(dir.join(&f.path))
                .with_context(|| format!("{} is missing", f.path))?;
            check(&f, copy_hashed(&mut file, &mut std::io::sink())?)?;
        }
        Ok(())
    }

    /// Install a model. `open` supplies each file's bytes.
    pub fn import(
        &self,
        m: &Manifest,
        open: impl FnMut(&ManifestFile) -> Result<Box<dyn Read>>,
    ) -> Result<PathBuf> {
        self.import_watched(m, open, |_| Ok(()))
    }

    /// Like `import`, telling `seen` how many bytes came in. An error from it
    /// ends the installation and removes what was written.
    pub fn import_watched(
        &self,
        m: &Manifest,
        mut open: impl FnMut(&ManifestFile) -> Result<Box<dyn Read>>,
        seen: impl Fn(u64) -> std::io::Result<()>,
    ) -> Result<PathBuf> {
        m.check()?;
        let dest = self.root.join(&m.name);
        if dest.exists() {
            bail!("model {} is already installed", m.name);
        }
        let staging = self
            .root
            .join(format!(".incoming-{}-{}", m.name, std::process::id()));
        fs::create_dir_all(&staging)?;
        let result = (|| {
            for f in &m.files {
                // Never read past the declared size, whatever the source sends.
                let mut src = Watched(open(f)?.take(f.size + 1), &seen);
                let mut dst = fs::File::create(staging.join(&f.path))?;
                check(f, copy_hashed(&mut src, &mut dst)?)?;
                dst.sync_all()?;
            }
            fs::write(staging.join("manifest.json"), serde_json::to_vec_pretty(m)?)?;
            fs::rename(&staging, &dest)?;
            Ok(dest)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }
}

impl Store {
    /// Install the model files in `dir` (made on this computer) as `name`.
    pub fn add(&self, name: &str, dir: &Path, license: &str, source: &str) -> Result<PathBuf> {
        let m = Self::describe(name, dir, license, source)?;
        self.import(&m, |f| Ok(Box::new(fs::File::open(dir.join(&f.path))?)))
    }

    /// Pin the model files in `dir`. Weights may be cut into several files.
    pub fn describe(name: &str, dir: &Path, license: &str, source: &str) -> Result<Manifest> {
        let index = "model.safetensors.index.json";
        let mut names: Vec<String> = vec!["config.json".into()];
        if dir.join(index).is_file() {
            let raw = fs::read(dir.join(index))?;
            let v: serde_json::Value = serde_json::from_slice(&raw).context("model index")?;
            let parts = v["weight_map"].as_object().context("model index")?;
            let parts: BTreeSet<_> = parts.values().filter_map(|p| p.as_str()).collect();
            names.extend(parts.into_iter().map(String::from));
            names.push(index.into());
        } else {
            names.push("model.safetensors".into());
        }
        names.push("tokenizer.json".into());
        let more = MAY_COME.iter().filter(|p| dir.join(p).is_file());
        names.extend(more.map(|p| p.to_string()));
        let mut files = Vec::new();
        for path in names {
            ensure!(plain(&path), "file name {path:?} is not allowed");
            let mut file = fs::File::open(dir.join(&path))
                .with_context(|| format!("{} is missing {path}", dir.display()))?;
            let (size, sha256) = copy_hashed(&mut file, &mut std::io::sink())?;
            files.push(ManifestFile {
                from: None,
                parts: Vec::new(),
                path,
                size,
                sha256,
            });
        }
        Ok(Manifest {
            name: name.into(),
            license: license.into(),
            source: source.into(),
            revision: files[1].sha256.clone(),
            files,
        })
    }

    /// Take an installed model away.
    pub fn remove(&self, name: &str) -> Result<()> {
        Ok(fs::remove_dir_all(self.path(name)?)?)
    }

    /// Install a copy of a model with its weights in 8 or 4 bits.
    pub fn shrink(&self, name: &str, bits: u32) -> Result<Manifest> {
        let format = Format::from_bits(bits)?;
        ensure!(format != Format::Full, "choose 8 or 4 bits");
        let dir = self.path(name)?;
        let from = Manifest::read(&dir.join("manifest.json"))?;
        let new = format!("{name}-{bits}bit");
        let dest = self.root.join(&new);
        ensure!(!dest.exists(), "model {new} is already installed");
        self.verify(name)?;
        let staging = self
            .root
            .join(format!(".incoming-{new}-{}", std::process::id()));
        fs::create_dir_all(&staging)?;
        let result = (|| {
            let weights = "model.safetensors";
            let mut names = vec![weights.to_string()];
            for f in from.files {
                if !f.path.contains(".safetensors") {
                    fs::copy(dir.join(&f.path), staging.join(&f.path))?;
                    names.push(f.path);
                }
            }
            shrink(&dir, format, &staging.join(weights))?;
            let mut files = Vec::new();
            for path in names {
                let mut file = fs::File::open(staging.join(&path))?;
                let (size, sha256) = copy_hashed(&mut file, &mut std::io::sink())?;
                files.push(ManifestFile {
                    path,
                    from: None,
                    parts: Vec::new(),
                    size,
                    sha256,
                });
            }
            let m = Manifest {
                name: new,
                license: from.license,
                source: format!("made on this computer from {name}, {}", from.source),
                revision: from.revision,
                files,
            };
            fs::write(
                staging.join("manifest.json"),
                serde_json::to_vec_pretty(&m)?,
            )?;
            fs::rename(&staging, &dest)?;
            Ok(m)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }
}

struct Watched<R, F>(R, F);

impl<R: Read, F: Fn(u64) -> std::io::Result<()>> Read for Watched<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(buf)?;
        (self.1)(n as u64)?;
        Ok(n)
    }
}

fn copy_hashed(src: &mut dyn Read, dst: &mut dyn Write) -> Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    let mut total = 0;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        dst.write_all(&buf[..n])?;
        total += n as u64;
    }
    Ok((total, format!("{:x}", hash.finalize())))
}

fn check(f: &ManifestFile, (size, digest): (u64, String)) -> Result<()> {
    ensure!(
        size == f.size && digest == f.sha256,
        "{} does not match its pinned digest; the model was not accepted",
        f.path
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        Manifest {
            name: "tiny".into(),
            license: "test".into(),
            source: String::new(),
            revision: String::new(),
            files: vec![ManifestFile {
                path: "w.bin".into(),
                from: None,
                parts: Vec::new(),
                size: 5,
                sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".into(),
            }],
        }
    }

    #[test]
    fn corrupt_files_are_rejected_and_leave_nothing_behind() {
        let home = std::env::temp_dir().join(format!("ns-store-{}", std::process::id()));
        let store = Store::new(&home);
        for bad in ["hellO", "hell", "hello world"] {
            assert!(
                store
                    .import(&manifest(), |_| Ok(Box::new(bad.as_bytes())))
                    .is_err()
            );
            assert!(store.path("tiny").is_err());
            assert_eq!(fs::read_dir(home.join("models")).unwrap().count(), 0);
        }
        let stop = |_| Err(std::io::Error::other("stopped"));
        let stopped = store.import_watched(&manifest(), |_| Ok(Box::new(&b"hello"[..])), stop);
        assert!(stopped.is_err() && store.path("tiny").is_err());
        let dir = store
            .import(&manifest(), |_| Ok(Box::new(&b"hello"[..])))
            .unwrap();
        store.verify("tiny").unwrap();
        fs::write(dir.join("w.bin"), "jello").unwrap();
        assert!(store.verify("tiny").is_err());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn path_tricks_are_rejected() {
        for bad in ["../x", "/etc", "a/b", "..", ""] {
            assert!(!plain(bad), "{bad}");
        }
    }
}

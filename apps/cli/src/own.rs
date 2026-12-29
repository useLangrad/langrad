//! Bringing a model of one's own: from a folder or a GGUF file on this computer,
//! from Ollama, or from a public page on Hugging Face. It is tried before it
//! stays installed.

use crate::{adult, conditions, download::Fetch, ollama};
use anyhow::{Context, Result, bail, ensure};
use engine::{
    Chat, Config, Device,
    store::{MAY_COME, Manifest, ManifestFile, Store, plain},
    ungguf,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    ops::ControlFlow,
    path::{Path, PathBuf},
};

const HUB: &str = "https://huggingface.co/";
/// Small files are read whole to pin their digest.
const SMALL: u64 = 64 << 20;
const INDEX: &str = "model.safetensors.index.json";

pub struct Wanted {
    /// A folder, a GGUF file, `ollama:name`, `owner/name`, or an address on
    /// Hugging Face
    pub from: String,
    /// How it is called here
    pub name: Option<String>,
    pub license: Option<String>,
}

/// Told how far the work is; an error ends it.
pub type Say<'a> = &'a dyn Fn(Value) -> Result<()>;

pub fn add(home: &Path, fetch: Fetch, w: &Wanted, device: Device, say: Say) -> Result<Manifest> {
    let store = Store::new(home);
    let from = w.from.trim();
    ensure!(!from.is_empty(), "say where the model is");
    if let Some(name) = from.strip_prefix(ollama::MARK) {
        let found = ollama::find(name)?;
        let name = name.trim().trim_end_matches(":latest");
        let license = found.license.as_deref();
        return unpacked(&store, home, &found.weights, name, license, w, device, say);
    }
    let folder = PathBuf::from(from);
    if folder.is_file() {
        ensure!(
            folder
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("gguf")),
            "give the folder of a model, or a file that ends in .gguf"
        );
        let name = folder.file_stem().unwrap_or_default().to_string_lossy();
        return unpacked(&store, home, &folder, &name, None, w, device, say);
    }
    let m = if folder.is_dir() {
        let name = match &w.name {
            Some(n) => n.clone(),
            None => named(
                &folder
                    .canonicalize()?
                    .file_name()
                    .map_or_else(|| "my-model".into(), |n| n.to_string_lossy().into_owned()),
            ),
        };
        free(&store, &name)?;
        Config::load(&folder)?;
        let license = w.license.as_deref().unwrap_or("not stated");
        say(json!({"reading": name}))?;
        Store::describe(&name, &folder, license, "a folder on this computer")?
    } else {
        let repo = repo(from).with_context(|| {
            format!("{from:?} is neither a folder or GGUF file here nor a model on Hugging Face such as Qwen/Qwen3-0.6B")
        })?;
        let name = match &w.name {
            Some(n) => n.clone(),
            None => named(repo.split('/').next_back().unwrap_or(&repo)),
        };
        // Its own name decides which rules a model gets, so it cannot lose them.
        ensure!(
            adult::kind(&named(&repo)) == adult::kind(&name),
            "keep the words of its name that say what kind of model it is"
        );
        free(&store, &name)?;
        say(json!({"reading": name}))?;
        look_up(&repo, name, w.license.clone(), fetch)?
    };
    keep(&store, home, m, device, say, |m, f| {
        if folder.is_dir() {
            return Ok(Box::new(fs::File::open(folder.join(&f.path))?));
        }
        fetch(m, f)
    })
}

/// Install it, and take it away again if it does not run.
fn keep(
    store: &Store,
    home: &Path,
    m: Manifest,
    device: Device,
    say: Say,
    open: impl Fn(&Manifest, &ManifestFile) -> Result<Box<dyn Read>>,
) -> Result<Manifest> {
    m.check()?;
    adult::check(home, &m.name, "", std::iter::empty())?;
    fits(&m, conditions::memory())?;
    install(store, &m, say, |f| open(&m, f))?;
    say(json!({"trying": m.name}))?;
    if let Err(e) = try_it(store, &m.name, device) {
        store.remove(&m.name)?;
        return Err(e.context("this model does not run in Langrad, so it was removed again"));
    }
    Ok(m)
}

/// A model in one GGUF file, which is first turned into the usual files.
#[allow(clippy::too_many_arguments)]
fn unpacked(
    store: &Store,
    home: &Path,
    file: &Path,
    own_name: &str,
    license: Option<&str>,
    w: &Wanted,
    device: Device,
    say: Say,
) -> Result<Manifest> {
    let own_name = named(own_name);
    let name = w.name.clone().unwrap_or_else(|| own_name.clone());
    // As with Hugging Face, a new name must not hide what kind of model it is.
    ensure!(
        adult::kind(&own_name) == adult::kind(&name),
        "keep the words of its name that say what kind of model it is"
    );
    ensure!(plain(&name), "the name {name:?} is not allowed");
    free(store, &name)?;
    say(json!({"reading": name}))?;
    let work = home.join(format!("unpacking-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let result = (|| {
        ungguf::unpack(file, &work)?;
        let given = w.license.as_deref().filter(|l| !l.trim().is_empty());
        let license = given.or(license);
        let m = Store::describe(
            &name,
            &work,
            license.unwrap_or("not stated"),
            "a GGUF file on this computer",
        )?;
        keep(store, home, m, device, say, |_, f| {
            Ok(Box::new(fs::File::open(work.join(&f.path))?))
        })
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

fn free(store: &Store, name: &str) -> Result<()> {
    ensure!(
        store.path(name).is_err(),
        "a model named {name} is already installed; choose another name"
    );
    Ok(())
}

/// Install and tell how much came in, in percent.
pub fn install(
    store: &Store,
    m: &Manifest,
    say: Say,
    open: impl FnMut(&ManifestFile) -> Result<Box<dyn Read>>,
) -> Result<()> {
    let total: u64 = m.files.iter().map(|f| f.size).sum();
    let (done, shown) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    store.import_watched(m, open, |n| {
        done.set(done.get() + n);
        let percent = done.get() * 100 / total.max(1);
        if percent > shown.replace(percent) {
            say(json!({ "percent": percent })).map_err(std::io::Error::other)?;
        }
        Ok(())
    })?;
    Ok(())
}

fn fits(m: &Manifest, memory: Option<u64>) -> Result<()> {
    let size: u64 = m.files.iter().map(|f| f.size).sum();
    let gb = |b: u64| b as f64 / 1e9;
    if let Some(memory) = memory {
        ensure!(
            size < memory / 10 * 8,
            "this model is {:.1} GB and this computer has {:.1} GB of memory; choose a smaller one",
            gb(size),
            gb(memory)
        );
    }
    Ok(())
}

/// A few words show that every part of it can be read and used.
fn try_it(store: &Store, name: &str, device: Device) -> Result<()> {
    let mut chat = Chat::load(&store.path(name)?, device, 256, None)?;
    let go_on = |_: &str| ControlFlow::Continue(());
    let a = chat.ask("Say hello.", 8, crate::exam::GREEDY, go_on)?;
    ensure!(a.output_tokens > 0, "it gave no answer");
    Ok(())
}

/// `owner/name` from what a person may copy
fn repo(from: &str) -> Option<String> {
    let rest = match from.split_once("://") {
        Some(_) => from
            .strip_prefix(HUB)
            .or_else(|| from.strip_prefix("https://www.huggingface.co/"))?,
        None => from.strip_prefix("huggingface.co/").unwrap_or(from),
    };
    let rest = rest.split(['?', '#']).next()?;
    let mut parts = rest.trim_end_matches('/').split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    // After an address may follow `tree/main`; after a bare name nothing.
    let more = parts.next().is_some();
    (plain(owner) && plain(name) && (!more || from.contains("huggingface.co/")))
        .then(|| format!("{owner}/{name}"))
}

/// A name for the model here: small letters, digits, `.` and `-`
fn named(text: &str) -> String {
    let all: String = text
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let all = all.trim_matches(['-', '.']);
    if all.is_empty() {
        "my-model".into()
    } else {
        all.into()
    }
}

/// Pin everything needed of a model on Hugging Face at its present state.
fn look_up(repo: &str, name: String, license: Option<String>, fetch: Fetch) -> Result<Manifest> {
    let about = Manifest {
        name,
        license: String::new(),
        source: format!("{HUB}{repo}/resolve"),
        revision: String::new(),
        files: Vec::new(),
    };
    let small = |m: &Manifest, path: &str, from: Option<String>| -> Result<Vec<u8>> {
        let f = ManifestFile {
            path: path.into(),
            from,
            parts: Vec::new(),
            size: 0,
            sha256: String::new(),
        };
        let mut raw = Vec::new();
        fetch(m, &f)?.take(SMALL + 1).read_to_end(&mut raw)?;
        ensure!(raw.len() as u64 <= SMALL, "{path} is too large");
        Ok(raw)
    };
    let page = format!("{HUB}api/models/{repo}?blobs=true");
    let raw = small(&about, "page", Some(page)).with_context(|| {
        format!("looking for {repo} on Hugging Face; is it public and spelled right?")
    })?;
    let v: Value = serde_json::from_slice(&raw).context("the page of the model")?;
    ensure!(
        v["gated"].as_bool() == Some(false) || v["gated"].is_null(),
        "this model is only given to people who agreed to its terms on Hugging Face. \
         Download it there and add the folder"
    );
    let revision = v["sha"].as_str().unwrap_or_default().to_string();
    ensure!(
        revision.len() == 40 && revision.bytes().all(|b| b.is_ascii_hexdigit()),
        "Hugging Face did not say which version this is"
    );
    let license = license
        .or_else(|| v["cardData"]["license_name"].as_str().map(String::from))
        .or_else(|| v["cardData"]["license"].as_str().map(String::from))
        .context("its page names no licence; look for it there and add --license")?;
    let mut m = Manifest {
        license,
        revision,
        ..about
    };
    let siblings = v["siblings"].as_array().context("the model has no files")?;
    let there = |path: &str| siblings.iter().find(|s| s["rfilename"] == path);
    // The engine is asked before gigabytes are.
    ensure!(there("config.json").is_some(), "it has no config.json");
    Config::read(&small(&m, "config.json", None)?)?;
    let mut wanted: BTreeSet<String> = ["config.json", "tokenizer.json"].map(String::from).into();
    if there("model.safetensors").is_some() {
        wanted.insert("model.safetensors".into());
    } else if there(INDEX).is_some() {
        let index: Value = serde_json::from_slice(&small(&m, INDEX, None)?)?;
        let parts = index["weight_map"].as_object().context("model index")?;
        wanted.extend(parts.values().filter_map(|p| p.as_str().map(String::from)));
        wanted.insert(INDEX.into());
    } else {
        bail!("it has no weights as model.safetensors");
    }
    let extra = MAY_COME.iter().filter(|p| there(p).is_some());
    wanted.extend(extra.map(|p| p.to_string()));
    for path in wanted {
        let s = there(&path).with_context(|| format!("it has no {path}"))?;
        ensure!(plain(&path), "file name {path:?} is not allowed");
        let (size, sha256) = match (s["lfs"]["size"].as_u64(), s["lfs"]["sha256"].as_str()) {
            (Some(size), Some(sha)) => (size, sha.to_string()),
            _ => {
                let raw = small(&m, &path, None)?;
                (raw.len() as u64, format!("{:x}", Sha256::digest(&raw)))
            }
        };
        m.files.push(ManifestFile {
            path,
            from: None,
            parts: Vec::new(),
            size,
            sha256,
        });
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let at = std::env::temp_dir().join(format!("langrad-own-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(&at).unwrap();
        at
    }

    fn tiny() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/langrad-tiny")
    }

    fn wanted(from: &str) -> Wanted {
        Wanted {
            from: from.into(),
            name: None,
            license: None,
        }
    }

    fn quiet(_: Value) -> Result<()> {
        Ok(())
    }

    #[test]
    fn addresses_people_copy() {
        for good in [
            "Qwen/Qwen3-0.6B",
            "https://huggingface.co/Qwen/Qwen3-0.6B",
            "https://huggingface.co/Qwen/Qwen3-0.6B/tree/main?x=1",
            "huggingface.co/Qwen/Qwen3-0.6B/",
        ] {
            assert_eq!(repo(good).as_deref(), Some("Qwen/Qwen3-0.6B"), "{good}");
        }
        for bad in [
            "https://evil.example/Qwen/Qwen3-0.6B",
            "https://huggingface.co.evil.example/a/b",
            "http://huggingface.co/a/b",
            "/Users/x/model",
            "../a",
            "a/b/c",
            "a",
        ] {
            assert_eq!(repo(bad), None, "{bad}");
        }
        assert_eq!(named("My Model_v2"), "my-model-v2");
    }

    #[test]
    fn a_folder_becomes_a_model_and_a_broken_one_leaves_nothing() {
        let home = home("folder");
        let nowhere: Fetch = |_, _| bail!("no network");
        let add = |w: &Wanted| add(&home, nowhere, w, Device::Cpu, &quiet);
        let m = add(&wanted(tiny().to_str().unwrap())).unwrap();
        assert_eq!(
            (m.name.as_str(), m.license.as_str()),
            ("langrad-tiny", "not stated")
        );
        Store::new(&home).verify("langrad-tiny").unwrap();
        assert!(add(&wanted(tiny().to_str().unwrap())).is_err(), "twice");

        let broken = home.join("broken");
        fs::create_dir(&broken).unwrap();
        for f in ["config.json", "tokenizer.json", "tokenizer_config.json"] {
            fs::copy(tiny().join(f), broken.join(f)).unwrap();
        }
        fs::write(broken.join("model.safetensors"), "not weights").unwrap();
        let e = add(&wanted(broken.to_str().unwrap())).unwrap_err();
        assert!(e.to_string().contains("removed again"), "{e:#}");
        assert!(Store::new(&home).path("broken").is_err());
        fs::remove_dir_all(&home).unwrap();
    }

    /// Answers like Hugging Face, from the files of the small model.
    fn hub(m: &Manifest, f: &ManifestFile) -> Result<Box<dyn Read>> {
        let raw = |p: &str| fs::read(tiny().join(p)).unwrap();
        let bytes = match f.from.as_deref() {
            Some(page) => {
                let gated = page.contains("/closed?");
                ensure!(page.starts_with("https://huggingface.co/api/models/me/"));
                let weights = raw("model.safetensors");
                let lfs = json!({"size": weights.len(), "sha256": format!("{:x}", Sha256::digest(&weights))});
                json!({"sha": "a".repeat(40), "gated": gated, "cardData": {"license": "mit"},
                       "siblings": [{"rfilename": "config.json"}, {"rfilename": "tokenizer.json"},
                                    {"rfilename": "tokenizer_config.json"}, {"rfilename": "train.py"},
                                    {"rfilename": "model.safetensors", "lfs": lfs}]})
                .to_string()
                .into_bytes()
            }
            None if m.source.ends_with("/other/resolve") && f.path == "config.json" => {
                br#"{"model_type": "gemma"}"#.to_vec()
            }
            None => raw(&f.path),
        };
        Ok(Box::new(std::io::Cursor::new(bytes)))
    }

    #[test]
    fn a_public_model_is_pinned_and_others_are_refused_early() {
        let home = home("hub");
        let add = |w: &Wanted| add(&home, hub, w, Device::Cpu, &quiet);
        let m = add(&wanted("me/Small")).unwrap();
        assert_eq!((m.name.as_str(), m.license.as_str()), ("small", "mit"));
        assert_eq!(m.source, "https://huggingface.co/me/Small/resolve");
        assert!(m.is_public());
        let files: Vec<_> = m.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            files,
            [
                "config.json",
                "model.safetensors",
                "tokenizer.json",
                "tokenizer_config.json"
            ]
        );
        let no = |from: &str| format!("{:#}", add(&wanted(from)).unwrap_err());
        assert!(no("me/closed").contains("agreed to its terms"));
        assert!(no("me/other").contains("gemma"));
        let mut hidden = wanted("me/x-uncensored");
        hidden.name = Some("nice".into());
        assert!(add(&hidden).is_err(), "it must keep its kind");
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_gguf_file_becomes_a_model() {
        let home = home("gguf");
        let nowhere: Fetch = |_, _| bail!("no network");
        let file = home.join("My Tiny.Q8_0.gguf");
        let full = engine::quant::Format::Eight;
        engine::gguf::write(&tiny(), None, full, "tiny", &file).unwrap();
        let mut w = wanted(file.to_str().unwrap());
        w.license = Some("mit".into());
        let m = add(&home, nowhere, &w, Device::Cpu, &quiet).unwrap();
        assert_eq!(
            (m.name.as_str(), m.license.as_str()),
            ("my-tiny.q8-0", "mit")
        );
        assert!(!m.is_public());
        Store::new(&home).verify(&m.name).unwrap();
        fs::write(home.join("bad.gguf"), "GGUF").unwrap();
        let bad = wanted(home.join("bad.gguf").to_str().unwrap());
        assert!(add(&home, nowhere, &bad, Device::Cpu, &quiet).is_err());
        let left = fs::read_dir(&home).unwrap().flatten();
        let left = left.filter(|e| e.file_name().to_string_lossy().starts_with("unpacking"));
        assert_eq!(left.count(), 0);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn too_large_for_the_memory() {
        let mut m: Manifest =
            serde_json::from_str(include_str!("../../../fixtures/qwen3-0.6b.json")).unwrap();
        assert!(fits(&m, Some(8 << 30)).is_ok());
        m.files[0].size = 9 << 30;
        assert!(fits(&m, Some(8 << 30)).is_err());
    }
}

//! Finds the models that Ollama keeps on this computer. Only its files are
//! read; Ollama itself does not have to run.

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

/// A model is written as `ollama:qwen3:0.6b`.
pub const MARK: &str = "ollama:";
const USUAL: &str = "registry.ollama.ai/library/";

pub struct Found {
    pub weights: PathBuf,
    pub license: Option<String>,
}

fn folder() -> Option<PathBuf> {
    let chosen = std::env::var_os("OLLAMA_MODELS").map(PathBuf::from);
    let own = std::env::home_dir().map(|h| h.join(".ollama/models"));
    // Where its installer for Linux keeps them
    let shared = Some(PathBuf::from("/usr/share/ollama/.ollama/models"));
    [chosen, own, shared]
        .into_iter()
        .flatten()
        .find(|f| f.join("manifests").is_dir())
}

/// Files below `at`, as paths from there with `/` between the names.
fn below(at: &Path, deep: usize, start: &str, out: &mut Vec<String>) {
    let Ok(dir) = fs::read_dir(at) else { return };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = format!("{start}{name}");
        if e.path().is_dir() {
            if deep > 0 {
                below(&e.path(), deep - 1, &format!("{path}/"), out);
            }
        } else {
            out.push(path);
        }
    }
}

/// The models there, called as Ollama calls them.
pub fn list() -> Vec<String> {
    folder().map(|f| names(&f)).unwrap_or_default()
}

fn names(models: &Path) -> Vec<String> {
    let mut all = Vec::new();
    below(&models.join("manifests"), 4, "", &mut all);
    let mut all: Vec<_> = all
        .iter()
        .filter_map(|p| p.strip_prefix(USUAL).unwrap_or(p).rsplit_once('/'))
        .map(|(name, tag)| format!("{name}:{tag}"))
        .collect();
    all.sort();
    all
}

pub fn find(name: &str) -> Result<Found> {
    find_in(
        &folder().context("Ollama has no models on this computer")?,
        name,
    )
}

fn find_in(models: &Path, name: &str) -> Result<Found> {
    let name = name.trim();
    // Without a tag, Ollama means the one called latest.
    let name = match name.rsplit_once(':') {
        Some((_, tag)) if !tag.contains('/') => name.to_string(),
        _ => format!("{name}:latest"),
    };
    let all = names(models);
    // Only names from the list become a path.
    ensure!(
        all.contains(&name),
        "Ollama has no model {name} here. It has: {}",
        if all.is_empty() {
            "none".into()
        } else {
            all.join(", ")
        }
    );
    let (path, tag) = name.rsplit_once(':').context("no tag")?;
    let manifests = models.join("manifests");
    let usual = manifests.join(USUAL).join(path).join(tag);
    let file = if usual.is_file() {
        usual
    } else {
        manifests.join(path).join(tag)
    };
    let about: Value = serde_json::from_slice(&fs::read(file)?).context("reading Ollama's list")?;
    let layers = about["layers"]
        .as_array()
        .context("reading Ollama's list")?;
    let blob = |kind: &str| -> Option<PathBuf> {
        let kind = format!("application/vnd.ollama.image.{kind}");
        let layer = layers.iter().find(|l| l["mediaType"] == kind)?;
        let digest = layer["digest"].as_str()?.strip_prefix("sha256:")?;
        let plain = digest.bytes().all(|b| b.is_ascii_hexdigit());
        plain.then(|| models.join("blobs").join(format!("sha256-{digest}")))
    };
    ensure!(
        blob("adapter").is_none(),
        "this model has an add-on of its own in Ollama, which is not read here"
    );
    let weights = blob("model").context("Ollama does not keep the weights of this model here")?;
    let license = blob("license").and_then(|p| fs::read_to_string(p).ok());
    Ok(Found {
        weights,
        license: license.as_deref().and_then(title),
    })
}

/// The first words of a licence say which one it is.
fn title(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    let title = match lines.next() {
        Some(version) if version.starts_with("Version ") => format!("{first}, {version}"),
        _ => first.to_string(),
    };
    Some(
        title
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_found_by_the_names_ollama_uses() {
        let at = std::env::temp_dir().join(format!("langrad-ollama-{}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        let layer = |kind: &str, digest: &str| {
            format!(
                r#"{{"mediaType":"application/vnd.ollama.image.{kind}","digest":"sha256:{digest}"}}"#
            )
        };
        let put = |path: &str, layers: &[String]| {
            let file = at.join("manifests").join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, format!(r#"{{"layers":[{}]}}"#, layers.join(","))).unwrap();
        };
        fs::create_dir_all(at.join("blobs")).unwrap();
        fs::write(
            at.join("blobs/sha256-0b"),
            "\n   Apache License\n  Version 2.0, January 2004\n",
        )
        .unwrap();
        put(
            "registry.ollama.ai/library/small/latest",
            &[layer("model", "0a"), layer("license", "0b")],
        );
        put("hf.co/me/other/q8", &[layer("model", "../../x")]);
        put(
            "registry.ollama.ai/library/tuned/latest",
            &[layer("model", "0a"), layer("adapter", "0c")],
        );
        assert_eq!(
            names(&at),
            ["hf.co/me/other:q8", "small:latest", "tuned:latest"]
        );
        let found = find_in(&at, "small").unwrap();
        assert_eq!(found.weights, at.join("blobs/sha256-0a"));
        assert_eq!(
            found.license.as_deref(),
            Some("Apache License, Version 2.0, January 2004")
        );
        for bad in ["hf.co/me/other:q8", "tuned", "../small", "missing"] {
            assert!(find_in(&at, bad).is_err(), "{bad}");
        }
        fs::remove_dir_all(at).unwrap();
    }
}

//! The list of every library in the program, in the CycloneDX format.

use crate::report::Report;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path};

#[derive(Deserialize)]
struct Lock {
    package: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

/// `[workspace.package]` holds the one version of everything here.
pub fn version(root: &Path) -> Result<String> {
    let text = fs::read_to_string(root.join("Cargo.toml"))?;
    let file: toml::Table = toml::from_str(&text).context("Cargo.toml")?;
    let version = file["workspace"]["package"]["version"].as_str();
    Ok(version.context("Cargo.toml has no version")?.to_string())
}

pub fn write(root: &Path, file: &Path) -> Result<()> {
    let list = make(root)?;
    let mut text = serde_json::to_string_pretty(&list)?;
    text.push('\n');
    fs::write(file, text).with_context(|| format!("writing {}", file.display()))?;
    println!("{} parts in {}", count(&list), file.display());
    Ok(())
}

pub fn count(list: &Value) -> usize {
    list["components"].as_array().map_or(0, Vec::len)
}

pub fn make(root: &Path) -> Result<Value> {
    let lock = fs::read_to_string(root.join("Cargo.lock")).context("Cargo.lock")?;
    let page = fs::read_to_string(root.join("docs/rights.md")).context("docs/rights.md")?;
    list(&lock, &licences(&page), &version(root)?)
}

/// The rows `| name | version | licence |` of docs/rights.md.
fn licences(page: &str) -> HashMap<(String, String), String> {
    let rows = page.split("<!-- made by tools/rights.py -->").nth(1);
    rows.unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let cells: Vec<_> = line.trim().trim_matches('|').split('|').collect();
            let [name, version, licence] = cells[..] else {
                return None;
            };
            Some((
                (name.trim().into(), version.trim().into()),
                // The old way to write a choice, which other tools no longer read.
                licence.trim().replace('/', " OR "),
            ))
        })
        .collect()
}

fn list(lock: &str, licences: &HashMap<(String, String), String>, own: &str) -> Result<Value> {
    let lock: Lock = toml::from_str(lock).context("Cargo.lock")?;
    let id = |p: &Package| match &p.source {
        Some(_) => format!("pkg:cargo/{}@{}", p.name, p.version),
        None => format!("langrad/{}@{}", p.name, p.version),
    };
    // Cargo.lock names a dependency as "name" or, if there are several, "name version".
    let find = |wanted: &str| -> Result<String> {
        let mut words = wanted.split(' ');
        let (name, version) = (words.next(), words.next());
        let mut hits = lock
            .package
            .iter()
            .filter(|p| Some(p.name.as_str()) == name)
            .filter(|p| version.is_none_or(|v| p.version == v));
        let hit = hits
            .next()
            .with_context(|| format!("Cargo.lock does not have {wanted}"))?;
        Ok(id(hit))
    };
    let mut components = Vec::new();
    let mut needs = Vec::new();
    for p in &lock.package {
        let mut part = json!({
            "type": "library",
            "bom-ref": id(p),
            "name": p.name,
            "version": p.version,
        });
        if let Some(source) = &p.source {
            ensure!(
                source.starts_with("registry+"),
                "{} comes from {source}, not from a registry",
                p.name
            );
            part["purl"] = json!(id(p));
            let digest = p
                .checksum
                .as_ref()
                .with_context(|| format!("{} {} has no digest in Cargo.lock", p.name, p.version))?;
            part["hashes"] = json!([{"alg": "SHA-256", "content": digest}]);
            let licence = licences
                .get(&(p.name.clone(), p.version.clone()))
                .with_context(|| {
                    format!(
                        "docs/rights.md has no licence for {} {}; run tools/rights.py",
                        p.name, p.version
                    )
                })?;
            part["licenses"] = json!([{"expression": licence}]);
        }
        components.push(part);
        let on: Result<Vec<String>> = p.dependencies.iter().map(|d| find(d)).collect();
        needs.push(json!({"ref": id(p), "dependsOn": on?}));
    }
    ensure!(!components.is_empty(), "Cargo.lock lists nothing");
    Ok(json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {"component": {
            "type": "application", "bom-ref": "langrad", "name": "Langrad", "version": own,
        }},
        "components": components,
        "dependencies": needs,
    }))
}

pub fn check(root: &Path, r: &mut Report) {
    let list = make(root).map(|l| format!("{} parts", count(&l)));
    r.add("list of parts", list);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = r#"
        version = 4
        [[package]]
        name = "own"
        version = "0.1.0"
        dependencies = ["a 2.0.0", "b"]
        [[package]]
        name = "a"
        version = "1.0.0"
        source = "registry+https://example.org/index"
        checksum = "aa"
        [[package]]
        name = "a"
        version = "2.0.0"
        source = "registry+https://example.org/index"
        checksum = "bb"
        [[package]]
        name = "b"
        version = "1.0.0"
        source = "registry+https://example.org/index"
        checksum = "cc"
        dependencies = ["a 1.0.0"]
    "#;
    const PAGE: &str = "x\n<!-- made by tools/rights.py -->\n| Library | Version | Licence |\n\
        |---|---|---|\n| a | 1.0.0 | MIT/Apache-2.0 |\n| a | 2.0.0 | MIT |\n| b | 1.0.0 | ISC |\n";

    #[test]
    fn every_package_is_listed_with_digest_licence_and_needs() {
        let l = list(LOCK, &licences(PAGE), "0.1.0").unwrap();
        assert_eq!(count(&l), 4);
        assert_eq!(
            l["components"][1]["licenses"][0]["expression"],
            "MIT OR Apache-2.0"
        );
        assert_eq!(l["components"][2]["hashes"][0]["content"], "bb");
        assert_eq!(l["components"][2]["purl"], "pkg:cargo/a@2.0.0");
        assert_eq!(
            l["dependencies"][0]["dependsOn"],
            json!(["pkg:cargo/a@2.0.0", "pkg:cargo/b@1.0.0"])
        );
        assert_eq!(
            l["dependencies"][3]["dependsOn"],
            json!(["pkg:cargo/a@1.0.0"])
        );
        assert!(l["components"][0].get("purl").is_none());
    }

    #[test]
    fn gaps_are_errors() {
        let e = |lock: &str, page: &str| list(lock, &licences(page), "1").unwrap_err().to_string();
        assert!(e(LOCK, &PAGE.replace("| b |", "| c |")).contains("no licence for b"));
        assert!(e(&LOCK.replace("checksum = \"cc\"", ""), PAGE).contains("no digest"));
        assert!(
            e(&LOCK.replace("a 1.0.0\"]", "a 3.0.0\"]"), PAGE).contains("does not have a 3.0.0")
        );
        assert!(e(&LOCK.replacen("registry+", "git+", 1), PAGE).contains("not from a registry"));
        assert!(e("package = []", PAGE).contains("lists nothing"));
    }
}

//! Makes and signs a release. Used by the person who publishes, not by the
//! installed program.

use crate::{FORMAT, MANIFEST, Manifest, Part, ReleaseFile, SIGNATURE, copy_hashed, plain_path};
use anyhow::{Context, Result, anyhow, ensure};
use ring::signature::{Ed25519KeyPair, KeyPair};
use semver::Version;
use std::{fs, fs::File, path::Path};

/// Describe `release/files`, sign that, and write both next to it. The key is
/// an Ed25519 private key in PKCS#8 DER form. If there is a `changes.txt` next
/// to `files`, users read it before they say yes. Returns the public half of
/// the key.
pub fn release(
    release: &Path,
    version: &str,
    platform: &str,
    contents: Vec<Part>,
    key: &Path,
) -> Result<Vec<u8>> {
    let folder = release
        .canonicalize()
        .with_context(|| format!("{} is missing", release.display()))?;
    let key = key
        .canonicalize()
        .with_context(|| format!("{} is missing", key.display()))?;
    ensure!(
        !key.starts_with(&folder),
        "the private key is inside the release folder; move it out first"
    );
    let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&fs::read(&key)?)
        .map_err(|e| anyhow!("the key file is not an Ed25519 key in PKCS#8 DER form: {e}"))?;

    let mut files = Vec::new();
    walk(&folder.join("files"), "", &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let changes = folder.join("changes.txt");
    let changes = if changes.is_file() {
        fs::read_to_string(changes).context("reading changes.txt")?
    } else {
        String::new()
    };
    let manifest = Manifest {
        format: FORMAT,
        version: Version::parse(version).context("version")?,
        platform: platform.into(),
        changes: changes.trim().into(),
        files,
        contents,
    };
    manifest.check()?;
    let raw = serde_json::to_vec_pretty(&manifest)?;
    fs::write(folder.join(MANIFEST), &raw)?;
    fs::write(folder.join(SIGNATURE), pair.sign(&raw).as_ref())?;
    Ok(pair.public_key().as_ref().to_vec())
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<ReleaseFile>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path = format!("{prefix}{}", entry.file_name().to_string_lossy());
        ensure!(plain_path(&path), "file name {path:?} is not allowed");
        // This does not follow links, so they are refused below.
        let meta = entry.metadata()?;
        if meta.is_dir() {
            walk(&entry.path(), &format!("{path}/"), out)?;
            continue;
        }
        ensure!(meta.is_file(), "{path} is not a normal file");
        let (size, sha256) = copy_hashed(&mut File::open(entry.path())?, &mut std::io::sink())?;
        out.push(ReleaseFile {
            path,
            size,
            sha256,
            executable: executable(&meta, &entry.path()),
        });
    }
    Ok(())
}

#[cfg(unix)]
fn executable(meta: &fs::Metadata, _: &Path) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &fs::Metadata, path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "exe")
}

/// Reads the rows `| name | version | licence |` of a page like docs/rights.md.
pub fn contents(page: &str) -> Vec<Part> {
    let rows = page
        .split_once("<!-- made by tools/rights.py -->")
        .map_or(page, |(_, rows)| rows);
    rows.lines()
        .filter_map(|line| {
            let cells: Vec<_> = line.trim().trim_matches('|').split('|').collect();
            let [name, version, license] = cells[..] else {
                return None;
            };
            Some(Part {
                name: name.trim().into(),
                version: version.trim().into(),
                license: license.trim().into(),
            })
        })
        .filter(|p| p.name != "Library" && !p.name.starts_with("---"))
        .collect()
}

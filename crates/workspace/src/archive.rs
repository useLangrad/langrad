//! A project as one file, and back.
//!
//! The file begins with one line, `LANGRAD PROJECT 1 LENGTH SHA256`, about the
//! manifest that follows as JSON. After it come the entries, in the order of
//! the manifest and with nothing between them. Nothing is ever unpacked into a
//! folder: restoring is one database transaction.

use crate::{
    Projects, Role,
    content::{
        self, ADDON_LIMIT, Entry, FILE_LIMIT, Kind, Sources, TaskData, VersionData, entries,
    },
    is_here,
    items::{self, MOST_ITEMS, MOST_STORED},
    line, long, name_taken, need, new_project,
};
use anyhow::{Context, Result, bail, ensure};
use learn::remove_secrets;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::Path,
};

const MAGIC: &str = "LANGRAD PROJECT";
const VERSION: u32 = 1;
const MANIFEST_LIMIT: u64 = 16 << 20;
const TOTAL_LIMIT: u64 = MOST_STORED as u64;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Listed {
    path: String,
    kind: Kind,
    bytes: u64,
    sha256: String,
    rights: String,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    /// Version of the app that wrote it
    app: String,
    made: i64,
    name: String,
    about: String,
    entries: Vec<Listed>,
    left_out: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Saved {
    pub bytes: u64,
    pub entries: usize,
    /// Digest of the whole file
    pub sha256: String,
    /// What is not in the archive, and why
    pub left_out: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Restored {
    pub id: String,
    pub name: String,
    pub entries: usize,
    /// What was already missing from the archive
    pub left_out: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Comparison {
    pub same: bool,
    pub checked: usize,
    pub differences: Vec<String>,
}

/// An entry and where to read it again.
struct Piece {
    listed: Listed,
    from: Entry,
    addon: bool,
}

/// The bytes of a piece. For an archive that leaves the project, passwords and
/// keys are removed; the count says how many.
fn load(
    sources: &Sources,
    e: &Entry,
    addon: bool,
    clean: bool,
) -> Result<Option<(Vec<u8>, usize)>> {
    let bytes = if addon {
        sources.addon(e)?
    } else {
        sources.main(e)?
    };
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    if clean && !addon && e.kind != Kind::File {
        return content::scrub(e.kind, bytes).map(Some);
    }
    Ok(Some((bytes, 0)))
}

/// List everything in a project, in a fixed order and without anything that is
/// different on another computer.
fn snapshot(
    db: &Connection,
    sources: &Sources,
    project: &str,
    clean: bool,
) -> Result<(Vec<Piece>, Vec<String>)> {
    let (mut pieces, mut left_out) = (Vec::new(), Vec::new());
    let mut numbers: HashMap<Kind, usize> = HashMap::new();
    let (mut total, mut linked) = (0, 0);
    for e in entries(db, project)? {
        let called = match (&e.reference, e.kind) {
            (_, Kind::File) => format!("file {}", e.name),
            (Some(r), k) => format!("{} {r}", k.name()),
            (None, k) => format!("a {}", k.name()),
        };
        let (bytes, removed) = match load(sources, &e, false, clean) {
            Ok(Some(b)) => b,
            Ok(None) => {
                left_out.push(format!("{called}: the original no longer exists"));
                continue;
            }
            Err(why) => {
                left_out.push(format!("{called}: {why:#}"));
                continue;
            }
        };
        if clean && e.kind == Kind::File {
            // A changed file could be a broken one, so it is all or nothing.
            let text = String::from_utf8_lossy(&bytes);
            if content::looks_secret(&e.name)
                || remove_secrets(&e.name).1 + remove_secrets(&text).1 > 0
            {
                left_out.push(format!("{called}: it seems to hold passwords or keys"));
                continue;
            }
        }
        if bytes.len() as u64 > FILE_LIMIT {
            left_out.push(format!(
                "{called}: it is larger than {} MB",
                FILE_LIMIT >> 20
            ));
            continue;
        }
        if removed > 0 {
            left_out.push(format!(
                "{called}: {removed} possible passwords or keys were removed"
            ));
        }
        linked += usize::from(e.folder.is_some());
        let n = numbers.entry(e.kind).or_default();
        *n += 1;
        let path = match e.kind {
            Kind::File => format!("files/{}", e.name),
            k => format!("{}s/{n}.json", k.name()),
        };
        let rights = content::rights(&e, &bytes);
        let listed = |path: String, bytes: &[u8]| Listed {
            path,
            kind: e.kind,
            bytes: bytes.len() as u64,
            sha256: content::digest(bytes),
            rights: rights.clone(),
        };
        total += bytes.len() as u64;
        let main = listed(path.clone(), &bytes);
        let mut addon = None;
        if e.kind == Kind::Version {
            match load(sources, &e, true, clean) {
                Ok(Some((b, _))) => {
                    total += b.len() as u64;
                    addon = Some(listed(path.replace(".json", ".safetensors"), &b));
                }
                Ok(None) => left_out.push(format!("{called}: its trained file no longer exists")),
                Err(why) => left_out.push(format!("{called}: its trained file: {why:#}")),
            }
        }
        ensure!(
            total <= TOTAL_LIMIT,
            "the project is larger than {} MB; take something out of it first",
            TOTAL_LIMIT >> 20
        );
        let again = addon.map(|listed| (listed, copy(&e)));
        pieces.push(Piece {
            listed: main,
            from: e,
            addon: false,
        });
        pieces.extend(again.map(|(listed, from)| Piece {
            listed,
            from,
            addon: true,
        }));
    }
    if linked > 0 {
        left_out.push(format!(
            "the link to the folder of {linked} files; the archive holds copies of the files"
        ));
    }
    left_out.push("the members and their roles".into());
    Ok((pieces, left_out))
}

fn copy(e: &Entry) -> Entry {
    Entry {
        id: e.id.clone(),
        project: e.project.clone(),
        kind: e.kind,
        reference: e.reference.clone(),
        folder: e.folder.clone(),
        name: e.name.clone(),
        rights: e.rights.clone(),
        added: e.added,
    }
}

/// Counts and digests what is written.
struct Counted<'a> {
    to: &'a mut dyn Write,
    bytes: u64,
    hash: sha2::Sha256,
}

impl Counted<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        sha2::Digest::update(&mut self.hash, bytes);
        self.bytes += bytes.len() as u64;
        Ok(self.to.write_all(bytes)?)
    }
}

fn check_manifest(m: &Manifest) -> Result<()> {
    ensure!(
        m.version == VERSION,
        "the archive disagrees about its version"
    );
    ensure!(
        m.entries.len() <= 2 * MOST_ITEMS as usize,
        "the archive lists too many entries"
    );
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut version_before = None;
    for e in &m.entries {
        content::check_path(&e.path)?;
        ensure!(seen.insert(&e.path), "{} is in the archive twice", e.path);
        let addon = e.kind == Kind::Version && e.path.ends_with(".safetensors");
        let folder = format!("{}s/", e.kind.name());
        ensure!(
            e.path.starts_with(&folder),
            "{} is in the wrong place in the archive",
            e.path
        );
        ensure!(
            !addon || version_before == Some(e.path.replace(".safetensors", ".json")),
            "{} is without its version",
            e.path
        );
        version_before = Some(e.path.clone());
        let most = if addon { ADDON_LIMIT } else { FILE_LIMIT };
        ensure!(
            e.bytes <= most,
            "{} is larger than {} MB",
            e.path,
            most >> 20
        );
        total += e.bytes;
        ensure!(
            total <= TOTAL_LIMIT,
            "the archive holds more than {} MB",
            TOTAL_LIMIT >> 20
        );
        ensure!(
            e.rights.chars().count() <= 1000,
            "the rights of {} are too long",
            e.path
        );
    }
    Ok(())
}

/// Read an archive, giving each entry to `each` once its digest was checked.
fn read(
    from: &mut dyn Read,
    mut each: impl FnMut(&Listed, Vec<u8>) -> Result<()>,
) -> Result<Manifest> {
    let mut first = Vec::new();
    while first.last() != Some(&b'\n') {
        let mut b = [0];
        ensure!(
            first.len() < 200 && from.read(&mut b)? == 1,
            "this is not a project archive"
        );
        first.push(b[0]);
    }
    let first = String::from_utf8_lossy(&first).into_owned();
    let rest = first
        .strip_prefix(MAGIC)
        .context("this is not a project archive")?;
    let parts: Vec<&str> = rest.split_whitespace().collect();
    let version = parts.first().and_then(|v| v.parse::<u32>().ok());
    ensure!(
        version == Some(VERSION),
        "this archive has version {}, which this app cannot read; update the app",
        parts.first().unwrap_or(&"?")
    );
    let [_, length, sha256] = parts[..] else {
        bail!("the archive is damaged");
    };
    let length: u64 = length.parse().context("the archive is damaged")?;
    ensure!(
        length <= MANIFEST_LIMIT,
        "the archive's manifest is too large"
    );
    let mut take = |bytes: u64, sha256: &str, what: &str| -> Result<Vec<u8>> {
        let mut out = Vec::new();
        (&mut *from).take(bytes).read_to_end(&mut out)?;
        ensure!(
            out.len() as u64 == bytes,
            "the archive is cut off in {what}"
        );
        ensure!(
            content::digest(&out) == sha256,
            "the archive is damaged in {what}"
        );
        Ok(out)
    };
    let manifest = take(length, sha256, "its manifest")?;
    let manifest: Manifest =
        serde_json::from_slice(&manifest).context("the archive's manifest cannot be read")?;
    check_manifest(&manifest)?;
    for e in &manifest.entries {
        each(e, take(e.bytes, &e.sha256, &e.path)?)?;
    }
    ensure!(
        from.read(&mut [0])? == 0,
        "the archive has something after its end"
    );
    Ok(manifest)
}

fn differences(a: &[Listed], b: &[Listed]) -> Comparison {
    let index = |all: &[Listed]| -> HashMap<String, Listed> {
        all.iter().map(|e| (e.path.clone(), e.clone())).collect()
    };
    let (left, right) = (index(a), index(b));
    let mut out = Vec::new();
    for e in a {
        match right.get(&e.path) {
            None => out.push(format!("{} is only in the first", e.path)),
            Some(o) if o.sha256 != e.sha256 || o.bytes != e.bytes || o.kind != e.kind => {
                out.push(format!("{} has different content", e.path));
            }
            Some(o) if o.rights != e.rights => {
                out.push(format!("{} has different rights", e.path));
            }
            Some(_) => {}
        }
    }
    for e in b.iter().filter(|e| !left.contains_key(&e.path)) {
        out.push(format!("{} is only in the second", e.path));
    }
    if out.is_empty() && a != b {
        out.push("the order is different".into());
    }
    Comparison {
        same: out.is_empty(),
        checked: a.len().max(b.len()),
        differences: out,
    }
}

fn listing(db: &Connection, home: &Path, project: &str, clean: bool) -> Result<Vec<Listed>> {
    let pieces = snapshot(db, &Sources::new(db, home), project, clean)?.0;
    Ok(pieces.into_iter().map(|p| p.listed).collect())
}

impl Projects {
    /// Write the whole project as one archive. It is not encrypted. Needs an
    /// editor: a viewer can look, but not carry everything away.
    pub fn export(
        &self,
        member: &str,
        project: &str,
        to: &mut dyn Write,
        now: i64,
    ) -> Result<Saved> {
        let tx = self.look()?;
        let p = need(&tx, member, project, Role::Editor)?;
        let sources = Sources::new(&tx, &self.home);
        let (pieces, left_out) = snapshot(&tx, &sources, project, true)?;
        let manifest = Manifest {
            version: VERSION,
            app: env!("CARGO_PKG_VERSION").into(),
            made: now,
            name: p.name,
            about: p.about,
            entries: pieces.iter().map(|p| p.listed.clone()).collect(),
            left_out: left_out.clone(),
        };
        let text = serde_json::to_vec_pretty(&manifest)?;
        ensure!(
            text.len() as u64 <= MANIFEST_LIMIT,
            "the project has too many items for one archive"
        );
        let mut out = Counted {
            to,
            bytes: 0,
            hash: sha2::Digest::new(),
        };
        let digest = content::digest(&text);
        out.put(format!("{MAGIC} {VERSION} {} {digest}\n", text.len()).as_bytes())?;
        out.put(&text)?;
        for p in &pieces {
            // Read again, so that a large project does not have to fit in memory.
            let again = load(&sources, &p.from, p.addon, true)?.map(|b| b.0);
            let bytes = again.filter(|b| content::digest(b) == p.listed.sha256);
            out.put(&bytes.with_context(|| {
                format!("{} changed while it was saved; try again", p.listed.path)
            })?)?;
        }
        out.to.flush()?;
        Ok(Saved {
            bytes: out.bytes,
            entries: pieces.len(),
            sha256: sha2::Digest::finalize(out.hash)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            left_out,
        })
    }

    /// Restore an archive as a new project of this member, named as before or
    /// `name`. Its chats, notes, workers and so on stay inside the project:
    /// nothing in an archive reaches training or other chats. Either all of it
    /// comes back exactly, or nothing does.
    pub fn restore(
        &mut self,
        member: &str,
        from: &mut dyn Read,
        name: Option<&str>,
        now: i64,
    ) -> Result<Restored> {
        let home = self.home.clone();
        let tx = self.change()?;
        is_here(&tx, member)?;
        let project = new_project(&tx, member, "restoring", "", now)?;
        // The version whose add-on may come next: its item and digest
        let mut version = None;
        let manifest = read(from, |e, bytes| {
            if e.path.ends_with(".safetensors") && e.kind == Kind::Version {
                let (item, sha256): (String, String) = version
                    .take()
                    .context("a trained file without its version")?;
                ensure!(
                    sha256 == e.sha256,
                    "{} does not belong to its version",
                    e.path
                );
                return items::store(&tx, &item, "data", &bytes);
            }
            content::check(e.kind, &bytes)
                .with_context(|| format!("{} is not a proper {}", e.path, e.kind.name()))?;
            let new = items::New {
                name: match e.kind {
                    Kind::File => e.path.strip_prefix("files/").unwrap_or_default(),
                    _ => "",
                },
                rights: &e.rights,
                ..items::New::default()
            };
            let item = items::insert(&tx, &project, e.kind, &new, now)?;
            if e.kind == Kind::Task {
                let t: TaskData = serde_json::from_slice(&bytes)?;
                return items::add_task_row(&tx, &item, &t);
            }
            items::store(&tx, &item, "main", &bytes)?;
            if e.kind == Kind::Version {
                let v: VersionData = serde_json::from_slice(&bytes)?;
                version = Some((item, v.sha256));
            }
            Ok(())
        })?;
        let back = listing(&tx, &home, &project, false)?;
        let compared = differences(&manifest.entries, &back);
        ensure!(
            compared.same,
            "the archive does not come back exactly, so nothing was restored: {}",
            compared.differences.join("; ")
        );
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM items WHERE project = ?1",
            [&project],
            |r| r.get(0),
        )?;
        ensure!(count <= MOST_ITEMS, "the archive holds too many things");
        let name = match name {
            Some(n) => {
                let n = line("the name", n, 100)?;
                ensure!(
                    !name_taken(&tx, member, &n, &project)?,
                    "you already have a project named {n}"
                );
                n
            }
            None => free_name(
                &tx,
                member,
                &project,
                &line("the name", &manifest.name, 100)?,
            )?,
        };
        let about = long("the description", &manifest.about, 2000)?;
        tx.execute(
            "UPDATE projects SET name = ?2, about = ?3 WHERE id = ?1",
            [&project, &name, &about],
        )?;
        tx.commit()?;
        Ok(Restored {
            id: project,
            name,
            entries: manifest.entries.len(),
            left_out: manifest.left_out,
        })
    }

    /// Whether two projects hold exactly the same.
    pub fn compare(&self, member: &str, a: &str, b: &str) -> Result<Comparison> {
        let tx = self.look()?;
        need(&tx, member, a, Role::Viewer)?;
        need(&tx, member, b, Role::Viewer)?;
        Ok(differences(
            &listing(&tx, &self.home, a, true)?,
            &listing(&tx, &self.home, b, true)?,
        ))
    }

    /// Whether a project holds exactly what an archive holds, which also
    /// checks that the archive is undamaged.
    pub fn compare_archive(
        &self,
        member: &str,
        project: &str,
        from: &mut dyn Read,
    ) -> Result<Comparison> {
        let tx = self.look()?;
        need(&tx, member, project, Role::Viewer)?;
        let manifest = read(from, |_, _| Ok(()))?;
        Ok(differences(
            &listing(&tx, &self.home, project, true)?,
            &manifest.entries,
        ))
    }
}

/// The name, or the first of "name (2)", "name (3)" that the member does not
/// own yet.
fn free_name(db: &Connection, member: &str, project: &str, name: &str) -> Result<String> {
    if !name_taken(db, member, name, project)? {
        return Ok(name.into());
    }
    let start: String = name.chars().take(90).collect();
    for n in 2..100_000 {
        let next = format!("{start} ({n})");
        if !name_taken(db, member, &next, project)? {
            return Ok(next);
        }
    }
    bail!("give the restored project another name")
}

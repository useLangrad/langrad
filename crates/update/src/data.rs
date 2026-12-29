//! Keeps the databases safe across versions of Langrad.
//!
//! ```text
//! data.json          which version of Langrad used the databases last
//! unfinished.json    a change to several databases that has to be completed
//! restored.json      databases that were put back and not looked at since
//! copies/ID/         consistent copies, described by copy.json
//! ```
//!
//! Before a version of Langrad changes a database for the first time, all of
//! them are copied. Nothing here deletes a database: what is replaced is kept
//! as a copy first.

use crate::{copy_hashed, plain_path, private_folder, remove, sync_dir, write_private};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, ErrorCode, OpenFlags, backup};
use semver::Version;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    time::Duration,
};

const STAMP: &str = "data.json";
const UNFINISHED: &str = "unfinished.json";
const RESTORED: &str = "restored.json";
const COPY: &str = "copy.json";
const COPIES: &str = "copies";
const KEEP_SECONDS: i64 = 30 * 86_400;

/// One database, and how this version of Langrad opens and updates it.
pub struct Store {
    /// File name in the folder of Langrad
    pub name: &'static str,
    /// What is in it, for the user
    pub what: &'static str,
    /// It holds keys or permissions, some of which were taken back since. Put
    /// back from a copy only if the user asks for this database.
    pub guarded: bool,
    pub open: fn(&Path) -> Result<()>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Ready,
    /// Made by a newer version of Langrad
    Newer,
    Damaged,
    /// Could not be updated; everything is as it was
    Failed,
}

#[derive(Serialize, Clone, Debug)]
pub struct Report {
    pub state: Health,
    pub note: String,
    pub databases: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Stamp {
    program: String,
    /// Tells builds of the same version apart
    build: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    BeforeUpdate,
    ByHand,
    /// What was there before something else was put back
    Replaced,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Copy {
    #[serde(skip)]
    pub id: String,
    pub at: i64,
    pub kind: Kind,
    pub why: String,
    /// The version of Langrad that used the databases
    pub program: String,
    /// The version that was about to change them
    pub before: Option<String>,
    pub files: Vec<Copied>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Copied {
    pub name: String,
    /// The version of its tables, or None if the database is damaged
    pub version: Option<i64>,
    pub size: u64,
    sha256: String,
}

impl Copy {
    /// Stands for exactly this copy, and has to be given to `restore`.
    pub fn approval(&self) -> String {
        let all: String = self
            .files
            .iter()
            .map(|f| format!("{} {}\n", f.name, f.sha256))
            .collect();
        let digest = Sha256::digest(format!("{}\n{all}", self.id));
        digest[..8].iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Unfinished {
    copy: String,
    /// The version that was updating the databases, or None when a copy was
    /// being put back
    updating: Option<String>,
    names: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Look {
    Missing,
    Fine(i64),
    Damaged(String),
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(raw) => Ok(Some(
            serde_json::from_slice(&raw).with_context(|| format!("reading {}", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    write_private(path, &serde_json::to_vec_pretty(value)?)
}

/// Only one program at a time copies, updates or restores.
fn lock(home: &Path) -> Result<File> {
    private_folder(home)?;
    let file = File::create(home.join("data.lock"))?;
    file.lock().context("waiting for another Langrad")?;
    Ok(file)
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    // Without the flag that would create a missing database
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_secs(10))?;
    Ok(db)
}

/// The version of the tables, after checking the whole file.
fn look(path: &Path) -> Result<Look> {
    if !path.try_exists()? {
        return Ok(Look::Missing);
    }
    let read = || -> rusqlite::Result<(i64, String)> {
        let db = open(path)?;
        Ok((
            db.query_row("PRAGMA user_version", [], |r| r.get(0))?,
            db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?,
        ))
    };
    match read() {
        Ok((version, check)) if check == "ok" => Ok(Look::Fine(version)),
        Ok((_, problem)) => Ok(Look::Damaged(problem)),
        Err(e)
            if matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
            ) =>
        {
            Ok(Look::Damaged(e.to_string()))
        }
        Err(e) => Err(e).with_context(|| format!("opening {}", path.display())),
    }
}

/// The version of the tables this program works with, found by making empty
/// databases.
fn known(home: &Path, stores: &[Store]) -> Result<BTreeMap<String, i64>> {
    let folder = home.join(".empty-databases");
    clear_folder(&folder)?;
    private_folder(&folder)?;
    let versions = stores
        .iter()
        .map(|s| {
            (s.open)(&folder)?;
            match look(&folder.join(s.name))? {
                Look::Fine(v) => Ok((s.name.to_string(), v)),
                _ => bail!("{} was not made", s.name),
            }
        })
        .collect();
    clear_folder(&folder)?;
    versions
}

fn clear_folder(folder: &Path) -> Result<()> {
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", folder.display()))
        }
        _ => Ok(()),
    }
}

/// Copy everything from one database to another in one step. Other programs
/// that have either of them open see the old or the new state, never a mix.
fn transfer(from: &Path, to: &Path) -> Result<()> {
    let source = open(from)?;
    let mut target = open(to)?;
    let work = backup::Backup::new(&source, &mut target)?;
    for _ in 0..100 {
        match work.step(-1)? {
            backup::StepResult::Done => return Ok(()),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    bail!(
        "{} is in use by another program; close Langrad everywhere and try again",
        to.display()
    )
}

fn private_file(path: &Path) -> Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .with_context(|| format!("creating {}", path.display()))?;
    Ok(())
}

fn side_file(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(end);
    name.into()
}

const SIDE_FILES: [&str; 3] = ["-journal", "-wal", "-shm"];

/// Copy the databases that exist. A damaged one is copied as it is.
fn make_copy(home: &Path, names: &[String], mut copy: Copy) -> Result<Copy> {
    let all = home.join(COPIES);
    private_folder(&all)?;
    copy.id = (1..)
        .map(|n| match n {
            1 => copy.at.to_string(),
            n => format!("{}-{n}", copy.at),
        })
        .find(|id| !all.join(id).exists())
        .expect("some number is free");
    let new = all.join(".new");
    clear_folder(&new)?;
    private_folder(&new)?;
    for name in names {
        ensure!(plain_path(name), "file name {name:?} is not allowed");
        let (from, to) = (home.join(name), new.join(name));
        let version = match look(&from)? {
            Look::Missing => continue,
            Look::Fine(v) => {
                private_folder(to.parent().context("no folder")?)?;
                private_file(&to)?;
                transfer(&from, &to)?;
                Some(v)
            }
            Look::Damaged(_) => {
                private_folder(to.parent().context("no folder")?)?;
                fs::copy(&from, &to)?;
                for end in SIDE_FILES {
                    let side = side_file(&from, end);
                    if side.exists() {
                        fs::copy(side, side_file(&to, end))?;
                    }
                }
                None
            }
        };
        let mut file = File::options().read(true).write(true).open(&to)?;
        file.sync_all()?;
        let (size, sha256) = copy_hashed(&mut file, &mut std::io::sink())?;
        copy.files.push(Copied {
            name: name.clone(),
            version,
            size,
            sha256,
        });
    }
    save(&new.join(COPY), &copy)?;
    fs::rename(&new, all.join(&copy.id))?;
    sync_dir(&all)?;
    Ok(copy)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_digit() || c == '-')
}

fn get(home: &Path, id: &str) -> Result<Copy> {
    ensure!(valid_id(id), "there is no copy {id:?}");
    let mut copy: Copy = load(&home.join(COPIES).join(id).join(COPY))?
        .with_context(|| format!("there is no copy {id}"))?;
    ensure!(
        copy.files.iter().all(|f| plain_path(&f.name)),
        "the list of copy {id} is damaged"
    );
    copy.id = id.into();
    Ok(copy)
}

/// All readable copies, newest first.
pub fn copies(home: &Path) -> Result<Vec<Copy>> {
    let mut all = Vec::new();
    let folder = match fs::read_dir(home.join(COPIES)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(all),
        folder => folder?,
    };
    for entry in folder {
        let name = entry?.file_name().to_string_lossy().into_owned();
        // One damaged copy must not hide the others.
        if valid_id(&name)
            && let Ok(copy) = get(home, &name)
        {
            all.push(copy);
        }
    }
    all.sort_by(|a, b| (b.at, b.id.len(), &b.id).cmp(&(a.at, a.id.len(), &a.id)));
    Ok(all)
}

/// Put databases of a copy back. `names` limits which. Safe to repeat.
fn put_back(home: &Path, copy: &Copy, names: &[String]) -> Result<()> {
    let folder = home.join(COPIES).join(&copy.id);
    let files: Vec<&Copied> = copy
        .files
        .iter()
        .filter(|f| names.contains(&f.name) && f.version.is_some())
        .collect();
    for f in &files {
        let mut file = File::open(folder.join(&f.name))
            .with_context(|| format!("{} is missing in the copy", f.name))?;
        let (size, sha256) = copy_hashed(&mut file, &mut std::io::sink())?;
        ensure!(
            size == f.size && sha256 == f.sha256,
            "{} in the copy is damaged; nothing was changed",
            f.name
        );
    }
    for f in files {
        let (from, to) = (folder.join(&f.name), home.join(&f.name));
        if let Look::Fine(_) = look(&to)? {
            transfer(&from, &to)?;
            continue;
        }
        let new = side_file(&to, ".new");
        remove(&new)?;
        private_file(&new)?;
        transfer(&from, &new)?;
        File::options().write(true).open(&new)?.sync_all()?;
        // Left behind, they would be applied to the restored database.
        for end in SIDE_FILES {
            remove(&side_file(&to, end))?;
        }
        fs::rename(&new, &to)?;
        sync_dir(to.parent().context("no folder")?)?;
    }
    Ok(())
}

/// The databases that are not as the copy has them, by version of the tables.
fn changed_since(home: &Path, copy: &Copy) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for f in copy.files.iter().filter(|f| f.version.is_some()) {
        if !matches!(look(&home.join(&f.name))?, Look::Fine(v) if Some(v) == f.version) {
            names.push(f.name.clone());
        }
    }
    Ok(names)
}

/// Finish what a killed program started. Returns the copy of an update that
/// this same version has to continue.
fn finish(home: &Path, program: &str) -> Result<Option<Copy>> {
    let Some(u) = load::<Unfinished>(&home.join(UNFINISHED))? else {
        return Ok(None);
    };
    let copy = get(home, &u.copy)?;
    match &u.updating {
        Some(by) if by == program => return Ok(Some(copy)),
        Some(_) => put_back(home, &copy, &changed_since(home, &copy)?)?,
        None => put_back(home, &copy, &u.names)?,
    }
    remove(&home.join(UNFINISHED))?;
    Ok(None)
}

fn list(names: &[String]) -> String {
    names.join(", ")
}

/// Call before anything opens a database. Copies them before this version
/// changes them for the first time, updates them, and puts the copy back if
/// that fails. With `check`, damage is looked for even if nothing is new.
pub fn prepare(
    home: &Path,
    program: &str,
    build: &str,
    stores: &[Store],
    check: bool,
    now: i64,
) -> Result<Report> {
    let ready = Report {
        state: Health::Ready,
        note: String::new(),
        databases: vec![],
    };
    // A damaged stamp only means that everything is looked at again.
    let stamp = || load::<Stamp>(&home.join(STAMP)).ok().flatten();
    let same = |s: &Option<Stamp>| {
        s.as_ref()
            .is_some_and(|s| s.program == program && s.build == build)
    };
    if !check && same(&stamp()) && !home.join(UNFINISHED).exists() {
        return Ok(ready);
    }
    let _lock = lock(home)?;
    clear_folder(&home.join(COPIES).join(".new"))?;
    let going_on = finish(home, program)?;
    let stamp = stamp();
    let known = known(home, stores)?;
    let mut newer = Vec::new();
    let mut damaged = Vec::new();
    let mut older = false;
    let mut present = Vec::new();
    for s in stores {
        match look(&home.join(s.name))? {
            Look::Missing => continue,
            Look::Fine(v) if v > known[s.name] => newer.push(s.name.to_string()),
            Look::Fine(v) => older |= v < known[s.name],
            Look::Damaged(_) => damaged.push(s.name.to_string()),
        }
        present.push(s.name.to_string());
    }
    if !newer.is_empty() {
        let by = match &stamp {
            Some(s) if s.program != program => format!("version {} of Langrad", s.program),
            _ => "a newer version of Langrad".into(),
        };
        return Ok(Report {
            state: Health::Newer,
            note: format!(
                "Your data was last used by {by}, and this is version {program}. Nothing was \
                 changed. Start the newer version, or put back a copy that this version can read"
            ),
            databases: newer,
        });
    }
    // An older program that can read everything leaves the stamp alone, so
    // that two versions used side by side do not make copies in turn.
    let parsed = |v: &str| Version::parse(v).ok();
    let outdated = !older
        && stamp
            .as_ref()
            .is_some_and(|s| parsed(&s.program) > parsed(program));
    if !same(&stamp) && !outdated || older {
        let first_time = stamp.as_ref().is_none_or(|s| s.program != program);
        if !present.is_empty() && (older || first_time) {
            let used_by = stamp.map_or("an earlier version".into(), |s| s.program);
            if let Err(e) = update(home, program, &used_by, stores, &present, going_on, now) {
                return Ok(Report {
                    state: Health::Failed,
                    note: format!(
                        "Your data could not be updated for version {program}: {e:#}. Everything \
                         is as it was. Go back to the version you used before"
                    ),
                    databases: present,
                });
            }
        }
        save(
            &home.join(STAMP),
            &Stamp {
                program: program.into(),
                build: build.into(),
            },
        )?;
    }
    remove(&home.join(UNFINISHED))?;
    retire(home, program, now)?;
    if damaged.is_empty() {
        return Ok(ready);
    }
    Ok(Report {
        state: Health::Damaged,
        note: format!(
            "{} cannot be read any more. It was not deleted. Put back a copy, or start with an \
             empty one; the damaged file is kept either way",
            list(&damaged)
        ),
        databases: damaged,
    })
}

fn update(
    home: &Path,
    program: &str,
    used_by: &str,
    stores: &[Store],
    present: &[String],
    going_on: Option<Copy>,
    now: i64,
) -> Result<()> {
    let copy = match going_on {
        Some(copy) => copy,
        None => {
            let copy = Copy {
                id: String::new(),
                at: now,
                kind: Kind::BeforeUpdate,
                why: format!("before version {program} used the data for the first time"),
                program: used_by.into(),
                before: Some(program.into()),
                files: vec![],
            };
            let copy = make_copy(home, present, copy).context("no copy could be made first")?;
            save(
                &home.join(UNFINISHED),
                &Unfinished {
                    copy: copy.id.clone(),
                    updating: Some(program.into()),
                    names: vec![],
                },
            )?;
            copy
        }
    };
    let opened = stores
        .iter()
        .filter(|s| {
            copy.files
                .iter()
                .any(|f| f.name == s.name && f.version.is_some())
        })
        .try_for_each(|s| (s.open)(home).with_context(|| s.name.to_string()));
    if let Err(e) = opened {
        put_back(home, &copy, &changed_since(home, &copy)?)
            .with_context(|| format!("{e:#}, and the copy could not be put back yet"))?;
        remove(&home.join(UNFINISHED))?;
        // The same as the databases now, and the next try makes a new one.
        clear_folder(&home.join(COPIES).join(&copy.id))?;
        return Err(e);
    }
    Ok(())
}

/// Erase old copies made before updates. The one for the version in use stays,
/// because going back needs it.
fn retire(home: &Path, program: &str, now: i64) -> Result<()> {
    let needed = copy_before(home, program)?.map(|c| c.id);
    for c in copies(home)? {
        if c.kind == Kind::BeforeUpdate
            && Some(&c.id) != needed.as_ref()
            && now - c.at > KEEP_SECONDS
        {
            clear_folder(&home.join(COPIES).join(&c.id))?;
        }
    }
    Ok(())
}

fn copy_before(home: &Path, program: &str) -> Result<Option<Copy>> {
    Ok(copies(home)?
        .into_iter()
        .find(|c| c.kind == Kind::BeforeUpdate && c.before.as_deref() == Some(program)))
}

/// The databases that will be put back when `left` is left, and since when.
pub fn would_take_back(home: &Path, left: &str) -> Result<Option<(i64, Vec<String>)>> {
    let Some(copy) = copy_before(home, left)? else {
        return Ok(None);
    };
    let names = changed_since(home, &copy)?;
    Ok((!names.is_empty()).then_some((copy.at, names)))
}

/// The user goes back from version `left`. Databases it changed so that older
/// versions cannot read them are put back; the others stay as they are.
pub fn take_back(home: &Path, left: &str, now: i64) -> Result<()> {
    let _lock = lock(home)?;
    finish(home, "")?;
    let Some(copy) = copy_before(home, left)? else {
        return Ok(());
    };
    let names = changed_since(home, &copy)?;
    if !names.is_empty() {
        replace(
            home,
            &copy,
            &names,
            &format!("version {left} was left"),
            left,
            now,
        )?;
    }
    save(
        &home.join(STAMP),
        &Stamp {
            program: copy.program.clone(),
            build: String::new(),
        },
    )
}

/// Keep what is there as another copy, then put back.
fn replace(
    home: &Path,
    copy: &Copy,
    names: &[String],
    why: &str,
    program: &str,
    now: i64,
) -> Result<()> {
    let kept = Copy {
        id: String::new(),
        at: now,
        kind: Kind::Replaced,
        why: format!("what was there when {why}"),
        program: program.into(),
        before: None,
        files: vec![],
    };
    make_copy(home, names, kept).context("what is there now could not be kept as a copy")?;
    save(
        &home.join(UNFINISHED),
        &Unfinished {
            copy: copy.id.clone(),
            updating: None,
            names: names.to_vec(),
        },
    )?;
    // Before anything changes, so that it is known even after a crash.
    let mut all = restored(home)?;
    all.extend(
        names
            .iter()
            .filter(|n| !all.contains(n))
            .cloned()
            .collect::<Vec<_>>(),
    );
    save(&home.join(RESTORED), &all)?;
    put_back(home, copy, names)?;
    remove(&home.join(UNFINISHED))
}

/// The databases that were put back from an older copy. Keys and permissions
/// that were taken back since may be valid again in them, so whoever uses them
/// next has to end those first, and then says so with `restored_seen`.
pub fn restored(home: &Path) -> Result<Vec<String>> {
    Ok(load(&home.join(RESTORED))?.unwrap_or_default())
}

pub fn restored_seen(home: &Path) -> Result<()> {
    remove(&home.join(RESTORED))
}

/// Make a copy because the user wants one.
pub fn copy_now(home: &Path, program: &str, stores: &[Store], now: i64) -> Result<Copy> {
    let _lock = lock(home)?;
    let names: Vec<String> = stores
        .iter()
        .filter(|s| home.join(s.name).exists())
        .map(|s| s.name.to_string())
        .collect();
    ensure!(!names.is_empty(), "there is nothing to copy yet");
    make_copy(
        home,
        &names,
        Copy {
            id: String::new(),
            at: now,
            kind: Kind::ByHand,
            why: "made by you".into(),
            program: program.into(),
            before: None,
            files: vec![],
        },
    )
}

/// Tells of a copy whether this version can read every database in it.
pub fn reader(home: &Path, stores: &[Store]) -> Result<impl Fn(&Copy) -> bool + use<>> {
    let _lock = lock(home)?;
    let known = known(home, stores)?;
    Ok(move |copy: &Copy| readable(copy, &known))
}

fn readable(copy: &Copy, known: &BTreeMap<String, i64>) -> bool {
    copy.files
        .iter()
        .all(|f| f.version.is_some_and(|v| known.get(&f.name) >= Some(&v)))
}

/// Put back a copy the user chose, or one database of it. `yes` is the
/// approval of exactly this copy.
pub fn restore(
    home: &Path,
    id: &str,
    yes: &str,
    only: Option<&str>,
    program: &str,
    stores: &[Store],
    now: i64,
) -> Result<()> {
    let _lock = lock(home)?;
    finish(home, "")?;
    let mut copy = get(home, id)?;
    ensure!(
        yes == copy.approval(),
        "not approved: this is not the copy you said yes to; nothing was changed"
    );
    let guarded = |name: &str| stores.iter().any(|s| s.name == name && s.guarded);
    match only {
        Some(name) => copy.files.retain(|f| f.name == name),
        None => copy.files.retain(|f| !guarded(&f.name)),
    }
    ensure!(
        !copy.files.is_empty(),
        "the copy has no {}",
        only.unwrap_or("database that can be put back without naming it")
    );
    let known = known(home, stores)?;
    ensure!(
        readable(&copy, &known),
        "version {program} cannot read this copy: it is damaged or from a newer version"
    );
    let names: Vec<String> = copy.files.iter().map(|f| f.name.clone()).collect();
    replace(home, &copy, &names, "a copy was put back", program, now)?;
    for s in stores.iter().filter(|s| names.iter().any(|n| n == s.name)) {
        (s.open)(home).with_context(|| format!("updating {}", s.name))?;
    }
    Ok(())
}

/// Start again with an empty database in place of a damaged one, which is
/// kept as a copy.
pub fn start_empty(
    home: &Path,
    name: &str,
    program: &str,
    stores: &[Store],
    now: i64,
) -> Result<()> {
    let _lock = lock(home)?;
    let store = stores
        .iter()
        .find(|s| s.name == name)
        .with_context(|| format!("there is no database {name:?}"))?;
    let path = home.join(store.name);
    ensure!(
        matches!(look(&path)?, Look::Damaged(_)),
        "{name} is not damaged; nothing was changed"
    );
    make_copy(
        home,
        &[name.to_string()],
        Copy {
            id: String::new(),
            at: now,
            kind: Kind::Replaced,
            why: "a damaged database".into(),
            program: program.into(),
            before: None,
            files: vec![],
        },
    )?;
    for end in SIDE_FILES {
        remove(&side_file(&path, end))?;
    }
    remove(&path)?;
    (store.open)(home)
}

/// The databases that are damaged right now, with what is wrong.
pub fn damaged(home: &Path, stores: &[Store]) -> Result<Vec<(String, String)>> {
    let mut all = Vec::new();
    for s in stores {
        if let Look::Damaged(problem) = look(&home.join(s.name))? {
            all.push((s.name.to_string(), problem));
        }
    }
    Ok(all)
}

/// Erase a copy for good.
pub fn forget(home: &Path, id: &str) -> Result<()> {
    let _lock = lock(home)?;
    let copy = get(home, id)?;
    if let Some(u) = load::<Unfinished>(&home.join(UNFINISHED))? {
        ensure!(
            u.copy != copy.id,
            "this copy is still needed to finish an update; start Langrad again first"
        );
    }
    clear_folder(&home.join(COPIES).join(&copy.id))
}

#[cfg(test)]
#[path = "data_tests.rs"]
mod tests;

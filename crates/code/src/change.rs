//! Proposed changes. The user's project is only touched by `apply` and `undo`,
//! and `apply` needs approval of exactly this change, which works once.

use policy::{Action, Gate};

use crate::{
    project::{digest, plain},
    source::{self, Function},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Proposed,
    /// Writing has started; finished by running apply or undo again
    Applying,
    Applied,
    Undone,
    Rejected,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileEdit {
    pub file: String,
    pub before: String,
    pub after: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Repair {
    pub file: String,
    pub function: String,
    /// What the model was asked
    pub question: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Change {
    pub id: u32,
    pub workspace: PathBuf,
    pub goal: String,
    pub worker: String,
    /// Every file it changes, each once
    pub files: Vec<FileEdit>,
    /// Every function it changes
    pub repairs: Vec<Repair>,
    /// Tests that failed before and pass now
    pub fixed: Vec<String>,
    /// Tests that still fail
    pub remaining: Vec<String>,
    /// What was done, in order
    pub steps: Vec<serde_json::Value>,
    pub state: State,
}

pub struct Changes {
    home: PathBuf,
    folder: PathBuf,
}

impl Changes {
    pub fn open(home: &Path) -> Result<Self> {
        let folder = home.join("changes");
        fs::create_dir_all(&folder)?;
        Ok(Self {
            home: home.to_path_buf(),
            folder,
        })
    }

    fn path(&self, id: u32) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }

    /// One change operation at a time, across all running programs.
    fn lock(&self) -> Result<fs::File> {
        let f = fs::File::create(self.folder.join("lock"))?;
        f.lock()?;
        Ok(f)
    }

    fn save(&self, change: &Change) -> Result<()> {
        write_safely(&self.path(change.id), &serde_json::to_vec_pretty(change)?)
    }

    /// Taken from the file names: a file that cannot be read must not keep a
    /// finished repair from being saved, and must not be overwritten.
    fn next_id(&self) -> Result<u32> {
        let mut last = 0;
        for e in fs::read_dir(&self.folder)? {
            let p = e?.path();
            let id = p.file_stem().and_then(|n| n.to_str()?.parse().ok());
            last = last.max(id.unwrap_or(0));
        }
        Ok(last + 1)
    }

    pub fn propose(&self, mut change: Change) -> Result<Change> {
        let _lock = self.lock()?;
        change.id = self.next_id()?;
        change.state = State::Proposed;
        change.workspace = change.workspace.canonicalize()?;
        self.save(&change)?;
        Ok(change)
    }

    pub fn list(&self) -> Result<Vec<Change>> {
        let mut out = Vec::new();
        for e in fs::read_dir(&self.folder)? {
            let p = e?.path();
            if p.extension().is_some_and(|x| x == "json") {
                out.push(
                    serde_json::from_slice(&fs::read(&p)?)
                        .with_context(|| format!("reading the saved change {}", p.display()))?,
                );
            }
        }
        out.sort_by_key(|c: &Change| c.id);
        Ok(out)
    }

    pub fn get(&self, id: u32) -> Result<Change> {
        let bytes = fs::read(self.path(id)).with_context(|| format!("there is no change {id}"))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Write the change into the project. `approval` is the code of the change
    /// the user looked at; it stops working once used.
    pub fn apply(&self, id: u32, approval: &str) -> Result<Change> {
        let _lock = self.lock()?;
        let mut c = self.get(id)?;
        ensure!(
            matches!(c.state, State::Proposed | State::Applying),
            "change {id} was already {}; ask the worker again for a new one",
            word(c.state)
        );
        let gate = Gate::open(&self.home, &format!("apply change {id}"))?;
        let (about, subject) = (c.about(), c.subject());
        gate.act_approved(Action::WriteProject, &about, &subject, approval, || {
            // All files are checked before the first one is written.
            let mut targets = Vec::new();
            for e in &c.files {
                let target = c.target(&e.file)?;
                let now = fs::read(&target)?;
                let resumed = c.state == State::Applying && now == e.after.as_bytes();
                ensure!(
                    resumed || now == e.before.as_bytes(),
                    "{} was edited since this change was made; nothing was changed",
                    e.file
                );
                targets.push(target);
            }
            c.state = State::Applying;
            self.save(&c)?;
            for (e, target) in c.files.iter().zip(&targets) {
                write_safely(target, e.after.as_bytes())?;
            }
            c.state = State::Applied;
            self.save(&c)?;
            Ok(c)
        })
    }

    /// Put the file back exactly as it was.
    pub fn undo(&self, id: u32) -> Result<Change> {
        let _lock = self.lock()?;
        let mut c = self.get(id)?;
        ensure!(
            matches!(c.state, State::Applied | State::Applying),
            "change {id} is not in use"
        );
        let mut targets = Vec::new();
        for e in &c.files {
            let target = c.target(&e.file)?;
            let now = fs::read(&target)?;
            ensure!(
                now == e.after.as_bytes() || now == e.before.as_bytes(),
                "{} was edited after this change; undoing would lose those edits, so nothing was changed",
                e.file
            );
            targets.push(target);
        }
        let gate = Gate::open(&self.home, &format!("undo change {id}"))?;
        gate.act(Action::Undo, &c.about(), || {
            // Recorded first, so that an interrupted undo can be finished.
            c.state = State::Applying;
            self.save(&c)?;
            for (e, target) in c.files.iter().zip(&targets) {
                write_safely(target, e.before.as_bytes())?;
            }
            c.state = State::Undone;
            self.save(&c)?;
            Ok(c)
        })
    }

    pub fn reject(&self, id: u32) -> Result<Change> {
        let _lock = self.lock()?;
        let mut c = self.get(id)?;
        ensure!(
            c.state == State::Proposed,
            "change {id} was already {}",
            word(c.state)
        );
        c.state = State::Rejected;
        self.save(&c)?;
        Ok(c)
    }
}

pub fn word(state: State) -> &'static str {
    match state {
        State::Proposed => "proposed",
        State::Applying => "partly applied",
        State::Applied => "applied",
        State::Undone => "undone",
        State::Rejected => "rejected",
    }
}

/// What the user made of one function a worker changed.
#[derive(Debug, PartialEq)]
pub struct Lesson {
    pub file: String,
    pub function: String,
    pub question: String,
    /// Digest of the file as it was with the problem
    pub source: String,
    pub wrong: String,
    pub right: String,
}

impl Change {
    /// Compare the worker's versions of the functions with the ones in the
    /// project now. Functions that are the same are left out.
    pub fn lessons(&self) -> Result<Vec<Lesson>> {
        let mut out = Vec::new();
        for r in &self.repairs {
            let e = self
                .files
                .iter()
                .find(|e| e.file == r.file)
                .context("the saved change is incomplete")?;
            let now = fs::read_to_string(self.target(&e.file)?)?;
            out.extend(lesson(r, e, &now)?);
        }
        Ok(out)
    }

    /// Identifies exactly these edits of exactly these files.
    fn subject(&self) -> String {
        let mut parts = vec![
            self.id.to_string(),
            self.workspace.to_string_lossy().into_owned(),
        ];
        for e in &self.files {
            parts.extend([
                e.file.clone(),
                digest(e.before.as_bytes()),
                digest(e.after.as_bytes()),
            ]);
        }
        parts.join("\0")
    }

    /// The code that approves writing this change into the project.
    pub fn approval(&self) -> String {
        policy::approval(Action::WriteProject, &self.subject())
    }

    /// What to look at before saying yes, besides the tests.
    pub fn doubts(&self) -> Vec<String> {
        let mut out = Vec::new();
        for r in &self.repairs {
            let Some(e) = self.files.iter().find(|e| e.file == r.file) else {
                continue;
            };
            let all = |text: &str| -> Vec<String> {
                source::functions(&e.file, text)
                    .iter()
                    .filter(|f| f.name == r.function && !f.is_test)
                    .map(|f| source::text_of(f, text))
                    .collect()
            };
            for (old, new) in all(&e.before).iter().zip(&all(&e.after)) {
                out.extend(source::doubts(&r.function, old, new));
            }
        }
        out
    }

    pub fn file_names(&self) -> String {
        let names: Vec<String> = self.files.iter().map(|e| plain(&e.file)).collect();
        names.join(", ")
    }

    pub fn function_names(&self) -> String {
        let names: Vec<&str> = self.repairs.iter().map(|r| r.function.as_str()).collect();
        names.join(", ")
    }

    fn about(&self) -> String {
        format!("{} in {}", self.file_names(), self.workspace.display())
    }

    /// The file to change, refusing anything outside the project.
    fn target(&self, file: &str) -> Result<PathBuf> {
        let p = self.workspace.join(file);
        let real = p
            .canonicalize()
            .with_context(|| format!("{file} no longer exists"))?;
        ensure!(
            real.starts_with(&self.workspace) && real == p,
            "{file} is outside the project"
        );
        Ok(real)
    }

    /// The changed lines with a little context. Hidden characters are written
    /// out, so that nothing looks different from what is approved.
    pub fn diff(&self) -> String {
        self.files.iter().map(FileEdit::diff).collect()
    }
}

impl FileEdit {
    fn diff(&self) -> String {
        // With line endings, as they can change too.
        let (a, b): (Vec<&str>, Vec<&str>) = (
            self.before.split_inclusive('\n').collect(),
            self.after.split_inclusive('\n').collect(),
        );
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let most = a.len().min(b.len()) - same;
        let tail = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take(most)
            .take_while(|(x, y)| x == y)
            .count();
        let (from, to) = (same.saturating_sub(3), (a.len() - tail + 3).min(a.len()));
        let mut out = format!(
            "--- {0}\n+++ {0}\n@@ -{1},{2} +{1},{3} @@\n",
            plain(&self.file),
            from + 1,
            to - from,
            to - from + b.len() - a.len()
        );
        for (mark, lines) in [
            (' ', &a[from..same]),
            ('-', &a[same..a.len() - tail]),
            ('+', &b[same..b.len() - tail]),
            (' ', &a[a.len() - tail..to]),
        ] {
            for l in lines {
                out += &format!("{mark}{}\n", plain(l.trim_end_matches('\n')));
                if !l.ends_with('\n') {
                    out += "\\ no line break at the end\n";
                }
            }
        }
        out
    }
}

/// `None` if the user kept the worker's version of this function.
fn lesson(r: &Repair, e: &FileEdit, now: &str) -> Result<Option<Lesson>> {
    let all = |text: &str| -> Vec<Function> {
        source::functions(&r.file, text)
            .into_iter()
            .filter(|f| f.name == r.function && !f.is_test)
            .collect()
    };
    // Functions can share a name; the changed one differs from before.
    let (old, new, mine) = (all(&e.before), all(&e.after), all(now));
    ensure!(
        old.len() == mine.len() && new.len() == mine.len(),
        "`{}` was renamed, removed or added since; the versions cannot be compared",
        r.function
    );
    for ((o, n), m) in old.iter().zip(&new).zip(&mine) {
        let (o, n) = (source::text_of(o, &e.before), source::text_of(n, &e.after));
        if o == n {
            continue;
        }
        let m = source::text_of(m, now);
        ensure!(
            source::meaning(&m) != source::meaning(&o),
            "`{}` is still the version with the problem; correct it in the project first",
            r.function
        );
        let same = source::meaning(&m) == source::meaning(&n);
        return Ok((!same).then(|| Lesson {
            file: r.file.clone(),
            function: r.function.clone(),
            question: r.question.clone(),
            source: digest(e.before.as_bytes()),
            wrong: n,
            right: m,
        }));
    }
    bail!("the change does not touch `{}`", r.function)
}

/// Replace a file in one step, so a crash leaves the old or the new one.
fn write_safely(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().context("no folder")?;
    let name = path.file_name().context("no file name")?.to_string_lossy();
    let temp = folder.join(format!(".{name}.langrad-{}", std::process::id()));
    let write = || -> Result<()> {
        let mut f = fs::File::create_new(&temp)?;
        f.write_all(bytes)?;
        if let Ok(old) = fs::metadata(path) {
            f.set_permissions(old.permissions())?;
        }
        f.sync_all()?;
        fs::rename(&temp, path)?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = fs::remove_file(&temp);
        bail!("could not write {}: {e:#}", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup(name: &str) -> (Folder, Changes, Change) {
        let root = std::env::temp_dir().join(format!("langrad-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("p/src")).unwrap();
        fs::write(root.join("p/src/lib.rs"), "a\nb\nc\n").unwrap();
        fs::write(root.join("outside.rs"), "a\nb\nc\n").unwrap();
        let changes = Changes::open(&root).unwrap();
        let change = Change {
            id: 0,
            workspace: root.join("p"),
            goal: String::new(),
            worker: String::new(),
            files: vec![FileEdit {
                file: "src/lib.rs".into(),
                before: "a\nb\nc\n".into(),
                after: "a\nB\nc\n".into(),
            }],
            repairs: vec![Repair {
                file: "src/lib.rs".into(),
                function: "f".into(),
                question: "q".into(),
            }],
            fixed: vec![],
            remaining: vec![],
            steps: vec![],
            state: State::Applied,
        };
        (Folder(root), changes, change)
    }

    #[test]
    fn approval_covers_one_exact_change_once() {
        let (root, changes, change) = setup("approve");
        let file = root.0.join("p/src/lib.rs");
        let one = changes.propose(change.clone()).unwrap();
        let mut other = change;
        other.files[0].after = "a\nX\nc\n".into();
        let two = changes.propose(other).unwrap();
        assert_eq!((one.state, two.id), (State::Proposed, 2));

        assert!(changes.apply(2, &one.approval()).is_err());
        assert!(changes.apply(1, "").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "a\nb\nc\n");

        changes.apply(1, &one.approval()).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "a\nB\nc\n");
        assert!(changes.apply(1, &one.approval()).is_err());
        // Change 2 was made for the old file.
        assert!(changes.apply(2, &two.approval()).is_err());

        changes.undo(1).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "a\nb\nc\n");
        assert!(changes.apply(1, &one.approval()).is_err());
        changes.reject(2).unwrap();
        assert!(changes.apply(2, &two.approval()).is_err());
    }

    #[test]
    fn an_unreadable_file_does_not_stop_a_new_change() {
        let (root, changes, change) = setup("unreadable");
        let old = root.0.join("changes/7.json");
        fs::write(&old, "{}").unwrap();
        assert_eq!(changes.propose(change).unwrap().id, 8);
        assert!(changes.get(8).is_ok());
        assert_eq!(fs::read_to_string(&old).unwrap(), "{}");
    }

    #[test]
    fn later_edits_are_never_overwritten() {
        let (root, changes, change) = setup("edits");
        let file = root.0.join("p/src/lib.rs");
        let c = changes.propose(change).unwrap();
        changes.apply(1, &c.approval()).unwrap();
        fs::write(&file, "mine").unwrap();
        assert!(changes.undo(1).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    }

    #[test]
    fn several_files_change_together_or_not_at_all() {
        let (root, changes, mut change) = setup("several");
        let (a, b) = (root.0.join("p/src/lib.rs"), root.0.join("p/src/b.rs"));
        let read = || [&a, &b].map(|p| fs::read_to_string(p).unwrap());
        change.files.push(FileEdit {
            file: "src/b.rs".into(),
            before: "1\n".into(),
            after: "2\n".into(),
        });
        let c = changes.propose(change).unwrap();
        fs::write(&b, "mine").unwrap();
        assert!(changes.apply(1, &c.approval()).is_err());
        assert_eq!(read(), ["a\nb\nc\n", "mine"]);
        fs::write(&b, "1\n").unwrap();
        changes.apply(1, &c.approval()).unwrap();
        assert_eq!(read(), ["a\nB\nc\n", "2\n"]);
        fs::write(&b, "mine").unwrap();
        assert!(changes.undo(1).is_err());
        assert_eq!(read(), ["a\nB\nc\n", "mine"]);
        // As after a crash between the two files.
        fs::write(&b, "1\n").unwrap();
        changes.undo(1).unwrap();
        assert_eq!(read(), ["a\nb\nc\n", "1\n"]);
        assert!(c.diff().contains("--- src/lib.rs") && c.diff().contains("--- src/b.rs"));
    }

    #[test]
    fn files_outside_the_project_are_refused() {
        let (root, changes, mut change) = setup("escape");
        change.files[0].file = "../outside.rs".into();
        let c = changes.propose(change.clone()).unwrap();
        assert!(changes.apply(c.id, &c.approval()).is_err());
        // Making a link needs special rights on Windows.
        #[cfg(unix)]
        {
            let inside = root.0.join("p/src/lib.rs");
            fs::remove_file(&inside).unwrap();
            std::os::unix::fs::symlink(root.0.join("outside.rs"), inside).unwrap();
            change.files[0].file = "src/lib.rs".into();
            let c = changes.propose(change).unwrap();
            assert!(changes.apply(c.id, &c.approval()).is_err());
        }
        let outside = fs::read_to_string(root.0.join("outside.rs")).unwrap();
        assert_eq!(outside, "a\nb\nc\n");
    }

    #[test]
    fn a_users_own_fix_becomes_a_lesson() {
        let (root, _, mut c) = setup("lesson");
        let file = root.0.join("p/src/lib.rs");
        let text =
            |body: &str| format!("fn a() {{}}\n\n/// F.\nfn f() -> i32 {{\n    {body}\n}}\n");
        (c.files[0].before, c.files[0].after) = (text("1"), text("2"));
        c.workspace = c.workspace.canonicalize().unwrap();
        fs::write(&file, text("1")).unwrap();
        assert!(c.lessons().is_err());
        fs::write(&file, text("2 // fine")).unwrap();
        assert_eq!(c.lessons().unwrap(), []);
        fs::write(
            &file,
            text("3").replace("fn a() {}", "fn a() { b() }\nfn b() {}"),
        )
        .unwrap();
        let l = c.lessons().unwrap().remove(0);
        assert_eq!(l.wrong, "/// F.\nfn f() -> i32 {\n    2\n}\n");
        assert_eq!(l.right, "/// F.\nfn f() -> i32 {\n    3\n}\n");
        fs::write(&file, "fn a() {}\n").unwrap();
        assert!(c.lessons().is_err());
    }

    #[test]
    fn diff_hides_nothing() {
        let (_root, _, mut c) = setup("hidden");
        c.files[0].after = "a\n// \u{202e}x\u{1b}[8m\nc".into();
        assert_eq!(
            c.diff(),
            "--- src/lib.rs\n+++ src/lib.rs\n@@ -1,3 +1,3 @@\n a\n-b\n-c\n\
             +// \\u{202e}x\\u{1b}[8m\n+c\n\\ no line break at the end\n"
        );
        (c.files[0].before, c.files[0].after) = ("a\r\n".into(), "a\n".into());
        assert!(c.diff().ends_with("-a\\u{d}\n+a\n"));
    }

    #[test]
    fn diff_shows_the_changed_lines() {
        let (_root, _, c) = setup("diff");
        assert_eq!(
            c.diff(),
            "--- src/lib.rs\n+++ src/lib.rs\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n"
        );
    }
}

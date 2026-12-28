//! Proposed changes. The user's project is only touched by `apply` and `undo`,
//! and `apply` needs approval of exactly this change, which works once.

use policy::{Action, Gate};

use crate::{
    project::digest,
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
pub struct Change {
    pub id: u32,
    pub workspace: PathBuf,
    pub goal: String,
    pub worker: String,
    pub file: String,
    pub function: String,
    /// What the model was asked; empty in changes made by older versions
    #[serde(default)]
    pub question: String,
    pub before: String,
    pub after: String,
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

    pub fn propose(&self, mut change: Change) -> Result<Change> {
        let _lock = self.lock()?;
        change.id = self.list()?.iter().map(|c| c.id).max().unwrap_or(0) + 1;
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
            let target = c.target()?;
            let now = fs::read(&target)?;
            let resumed = c.state == State::Applying && now == c.after.as_bytes();
            ensure!(
                resumed || now == c.before.as_bytes(),
                "{} was edited since this change was made; nothing was changed",
                c.file
            );
            c.state = State::Applying;
            self.save(&c)?;
            write_safely(&target, c.after.as_bytes())?;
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
        let target = c.target()?;
        let now = fs::read(&target)?;
        ensure!(
            now == c.after.as_bytes() || now == c.before.as_bytes(),
            "{} was edited after this change; undoing would lose those edits, so nothing was changed",
            c.file
        );
        let gate = Gate::open(&self.home, &format!("undo change {id}"))?;
        gate.act(Action::Undo, &c.about(), || {
            write_safely(&target, c.before.as_bytes())?;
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

/// What the user made of a worker's change.
#[derive(Debug, PartialEq)]
pub struct Lesson {
    pub wrong: String,
    pub right: String,
}

impl Change {
    /// Compare the worker's version of the function with the one in the
    /// project now. `None` means that they are the same.
    pub fn lesson(&self) -> Result<Option<Lesson>> {
        ensure!(
            !self.question.is_empty(),
            "this change was made by an older version, which did not record the question"
        );
        let now = fs::read_to_string(self.target()?)?;
        let all = |text: &str| -> Vec<Function> {
            source::functions(&self.file, text)
                .into_iter()
                .filter(|f| f.name == self.function && !f.is_test)
                .collect()
        };
        // Functions can share a name; the changed one differs from before.
        let (old, new, mine) = (all(&self.before), all(&self.after), all(&now));
        ensure!(
            old.len() == mine.len() && new.len() == mine.len(),
            "`{}` was renamed, removed or added since; the versions cannot be compared",
            self.function
        );
        for ((o, n), m) in old.iter().zip(&new).zip(&mine) {
            let (o, n) = (
                source::text_of(o, &self.before),
                source::text_of(n, &self.after),
            );
            if o == n {
                continue;
            }
            let m = source::text_of(m, &now);
            ensure!(
                source::meaning(&m) != source::meaning(&o),
                "`{}` is still the version with the problem; correct it in the project first",
                self.function
            );
            let same = source::meaning(&m) == source::meaning(&n);
            return Ok((!same).then_some(Lesson { wrong: n, right: m }));
        }
        bail!("the change does not touch `{}`", self.function)
    }

    /// Identifies exactly this edit of exactly this file.
    fn subject(&self) -> String {
        let parts = [
            self.id.to_string(),
            self.workspace.to_string_lossy().into_owned(),
            self.file.clone(),
            digest(self.before.as_bytes()),
            digest(self.after.as_bytes()),
        ];
        parts.join("\0")
    }

    /// The code that approves writing this change into the project.
    pub fn approval(&self) -> String {
        policy::approval(Action::WriteProject, &self.subject())
    }

    fn about(&self) -> String {
        format!("{} in {}", self.file, self.workspace.display())
    }

    /// The file to change, refusing anything outside the project.
    fn target(&self) -> Result<PathBuf> {
        let p = self.workspace.join(&self.file);
        let real = p
            .canonicalize()
            .with_context(|| format!("{} no longer exists", self.file))?;
        ensure!(
            real.starts_with(&self.workspace) && real == p,
            "{} is outside the project",
            self.file
        );
        Ok(real)
    }

    /// The changed lines with a little context.
    pub fn diff(&self) -> String {
        let (a, b): (Vec<&str>, Vec<&str>) =
            (self.before.lines().collect(), self.after.lines().collect());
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
            self.file,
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
                out += &format!("{mark}{l}\n");
            }
        }
        out
    }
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
            file: "src/lib.rs".into(),
            function: "f".into(),
            question: "q".into(),
            before: "a\nb\nc\n".into(),
            after: "a\nB\nc\n".into(),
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
        other.after = "a\nX\nc\n".into();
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
    fn files_outside_the_project_are_refused() {
        let (root, changes, mut change) = setup("escape");
        change.file = "../outside.rs".into();
        let c = changes.propose(change.clone()).unwrap();
        assert!(changes.apply(c.id, &c.approval()).is_err());
        fs::remove_file(root.0.join("p/src/lib.rs")).unwrap();
        std::os::unix::fs::symlink(root.0.join("outside.rs"), root.0.join("p/src/lib.rs")).unwrap();
        change.file = "src/lib.rs".into();
        let c = changes.propose(change).unwrap();
        assert!(changes.apply(c.id, &c.approval()).is_err());
        let outside = fs::read_to_string(root.0.join("outside.rs")).unwrap();
        assert_eq!(outside, "a\nb\nc\n");
    }

    #[test]
    fn a_users_own_fix_becomes_a_lesson() {
        let (root, _, mut c) = setup("lesson");
        let file = root.0.join("p/src/lib.rs");
        let text =
            |body: &str| format!("fn a() {{}}\n\n/// F.\nfn f() -> i32 {{\n    {body}\n}}\n");
        (c.before, c.after) = (text("1"), text("2"));
        c.workspace = c.workspace.canonicalize().unwrap();
        fs::write(&file, text("1")).unwrap();
        assert!(c.lesson().is_err());
        fs::write(&file, text("2 // fine")).unwrap();
        assert_eq!(c.lesson().unwrap(), None);
        fs::write(
            &file,
            text("3").replace("fn a() {}", "fn a() { b() }\nfn b() {}"),
        )
        .unwrap();
        let l = c.lesson().unwrap().unwrap();
        assert_eq!(l.wrong, "/// F.\nfn f() -> i32 {\n    2\n}\n");
        assert_eq!(l.right, "/// F.\nfn f() -> i32 {\n    3\n}\n");
        fs::write(&file, "fn a() {}\n").unwrap();
        assert!(c.lesson().is_err());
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

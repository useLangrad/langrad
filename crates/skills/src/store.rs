//! Where skills are kept: `skills/NAME/SKILL.md` in Langrad's folder, with a
//! small record beside it. Only that one file of a skill is ever read.

use crate::{
    MOST_BYTES,
    format::{Skill, check_name, fingerprint, parse, written},
    ours, together,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

const FILE: &str = "SKILL.md";
const RECORD: &str = "langrad.json";
/// Which skills are on in which saved chat
const CHATS: &str = "skill-chats.json";

/// One at a time changes what is kept.
static WRITING: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Maker {
    /// Written in Langrad's own form
    You,
    /// Came from somewhere else. Not checked by Langrad.
    Others,
    /// Comes with Langrad, and is not kept in a folder
    Langrad,
}

#[derive(Serialize, Deserialize)]
struct Record {
    fingerprint: String,
    made_by: Maker,
    /// It came with programs, which were not kept and are never run
    programs: bool,
    /// Where it came from, as the person was shown it
    #[serde(default)]
    source: String,
    /// The names of the other files it had. None of them was kept.
    #[serde(default)]
    came_with: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Stored {
    pub skill: Skill,
    /// The file word for word, as it is exported
    pub text: String,
    /// SHA-256 of the file
    pub fingerprint: String,
    pub made_by: Maker,
    pub programs: bool,
    /// The file is no longer the one that was saved
    pub changed: bool,
    /// Where it came from; empty for one made here
    pub source: String,
    /// The names of the other files it had, which were not kept
    pub came_with: Vec<String>,
}

/// A folder under `skills/`, readable or not
#[derive(Debug)]
pub struct Entry {
    pub folder: String,
    pub skill: Result<Stored, String>,
}

pub struct Skills {
    home: PathBuf,
    folder: PathBuf,
}

/// A real folder or file, not a link to one.
fn real(path: &Path, folder: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| if folder { m.is_dir() } else { m.is_file() })
}

/// One part of a path that names something inside a folder and nothing else.
fn inside(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0', ':']),
        "this is not the name of a skill: {name:?}"
    );
    Ok(())
}

fn write(path: &Path, text: &str) -> Result<()> {
    let part = path.with_extension("part");
    fs::write(&part, text).with_context(|| format!("writing {}", part.display()))?;
    fs::rename(&part, path).with_context(|| format!("writing {}", path.display()))
}

impl Skills {
    pub fn open(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            folder: home.join("skills"),
        }
    }

    fn read(&self, folder: &str) -> Result<Stored> {
        inside(folder)?;
        let dir = self.folder.join(folder);
        ensure!(real(&dir, true), "there is no skill {folder}");
        ensure!(
            ours::get(folder).is_none(),
            "this name belongs to a skill from Langrad; erase this folder or give it another name"
        );
        let file = dir.join(FILE);
        ensure!(
            real(&file, false),
            "the folder has no file SKILL.md, or it is a link"
        );
        let mut bytes = Vec::new();
        fs::File::open(&file)?
            .take(MOST_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MOST_BYTES,
            "SKILL.md is larger than {} KB; Langrad does not read it",
            MOST_BYTES / 1024
        );
        let text = String::from_utf8(bytes)
            .ok()
            .context("SKILL.md is not text")?;
        let skill = parse(&text)?;
        ensure!(
            skill.name == folder,
            "the name in SKILL.md is {:?}, and the format wants it to be the name of the folder",
            skill.name
        );
        let fingerprint = fingerprint(&text);
        let record: Option<Record> = match real(&dir.join(RECORD), false) {
            true => serde_json::from_slice(&fs::read(dir.join(RECORD))?).ok(),
            false => None,
        };
        // A folder that somebody put here by hand has no record.
        let programs = record.as_ref().is_some_and(|r| r.programs)
            || fs::symlink_metadata(dir.join("scripts")).is_ok();
        Ok(Stored {
            skill,
            text,
            changed: record
                .as_ref()
                .is_some_and(|r| r.fingerprint != fingerprint),
            fingerprint,
            // A record cannot make a skill one of Langrad's own.
            made_by: match record.as_ref().map(|r| r.made_by) {
                Some(Maker::You) => Maker::You,
                _ => Maker::Others,
            },
            programs,
            source: record
                .as_ref()
                .map(|r| r.source.clone())
                .unwrap_or_default(),
            came_with: record.map(|r| r.came_with).unwrap_or_default(),
        })
    }

    /// All skills by name. One that cannot be read is listed with the reason.
    pub fn list(&self) -> Result<Vec<Entry>> {
        let mut all = Vec::new();
        let folders = match fs::read_dir(&self.folder) {
            Ok(folders) => folders,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(all),
            Err(e) => return Err(e).context("reading the folder of skills"),
        };
        for f in folders {
            let f = f?;
            let Ok(folder) = f.file_name().into_string() else {
                continue;
            };
            if folder.starts_with('.') || !real(&f.path(), true) {
                continue;
            }
            let skill = self.read(&folder).map_err(|e| format!("{e:#}"));
            all.push(Entry { folder, skill });
        }
        all.sort_by(|a, b| a.folder.cmp(&b.folder));
        Ok(all)
    }

    pub fn get(&self, name: &str) -> Result<Stored> {
        check_name(name)?;
        match ours::get(name) {
            Some(ours) => Ok(ours),
            None => self.read(name),
        }
    }

    /// Keep the text of a skill exactly as it is. `came_with` names the other
    /// files it had: none of them is kept, and programs among them are noted.
    /// A skill of the same name is replaced only if asked, and only by one of
    /// the same maker.
    pub fn keep(
        &self,
        text: &str,
        came_with: &[String],
        source: &str,
        made_by: Maker,
        replace: bool,
    ) -> Result<Stored> {
        ensure!(
            text.len() as u64 <= MOST_BYTES,
            "SKILL.md is larger than {} KB; Langrad does not keep it",
            MOST_BYTES / 1024
        );
        ensure!(
            made_by != Maker::Langrad,
            "only Langrad's program holds its own skills"
        );
        let skill = parse(text)?;
        ensure!(
            !ours::imitates(&skill),
            "the name {:?} reads like a skill from Langrad; choose another name",
            crate::add::cleaned(skill.title())
        );
        let dir = self.folder.join(&skill.name);
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let there = fs::symlink_metadata(&dir).is_ok();
        ensure!(
            !there || replace,
            "there is already a skill named {}; delete it first or choose another name",
            skill.name
        );
        ensure!(
            !there || real(&dir, true),
            "{} is not a folder",
            dir.display()
        );
        if let Ok(old) = self.read(&skill.name) {
            ensure!(
                old.made_by == made_by,
                "the skill {} that is there was not made the same way; erase it first",
                skill.name
            );
        }
        fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        let record = Record {
            fingerprint: fingerprint(text),
            made_by,
            programs: came_with.iter().any(|f| crate::add::is_program(f)),
            source: source.to_string(),
            came_with: came_with.to_vec(),
        };
        ensure!(
            fs::symlink_metadata(dir.join(FILE)).map_or(true, |m| m.is_file()),
            "SKILL.md in {} is not a file",
            dir.display()
        );
        write(&dir.join(FILE), text)?;
        write(&dir.join(RECORD), &serde_json::to_string(&record)?)?;
        self.read(&skill.name)
    }

    /// Keep what a person wrote in the form: a name, when to use it, what to do.
    pub fn keep_own(&self, title: &str, when: &str, what: &str, replace: bool) -> Result<Stored> {
        self.keep(&written(title, when, what)?, &[], "", Maker::You, replace)
    }

    /// Erase a skill, or a folder here that is none, and turn it off everywhere.
    pub fn remove(&self, folder: &str) -> Result<()> {
        inside(folder)?;
        let dir = self.folder.join(folder);
        ensure!(real(&dir, true), "there is no skill {folder}");
        fs::remove_dir_all(&dir).with_context(|| format!("erasing {}", dir.display()))?;
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let mut chats = self.chats()?;
        for on in chats.values_mut() {
            on.retain(|n| n != folder);
        }
        self.write_chats(chats)
    }

    fn chats(&self) -> Result<BTreeMap<String, Vec<String>>> {
        match fs::read(self.home.join(CHATS)) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("reading which skills are on"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e).context("reading which skills are on"),
        }
    }

    fn write_chats(&self, mut chats: BTreeMap<String, Vec<String>>) -> Result<()> {
        chats.retain(|_, on| !on.is_empty());
        fs::create_dir_all(&self.home)?;
        write(&self.home.join(CHATS), &serde_json::to_string(&chats)?)
    }

    /// The skills that are on in a saved chat, in the order they were chosen.
    /// One that was erased since is no longer among them.
    pub fn on(&self, chat: i64) -> Result<Vec<String>> {
        let mut on = self.chats()?.remove(&chat.to_string()).unwrap_or_default();
        on.retain(|n| self.get(n).is_ok());
        Ok(on)
    }

    /// Choose the skills of a saved chat: at most three, and each one readable.
    pub fn turn_on(&self, chat: i64, names: &[String]) -> Result<()> {
        self.chosen(names)?;
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let mut chats = self.chats()?;
        chats.insert(chat.to_string(), names.to_vec());
        self.write_chats(chats)
    }

    /// A chat was erased.
    pub fn forget_chat(&self, chat: i64) -> Result<()> {
        self.turn_on(chat, &[])
    }

    /// The skills with these names, if they may be on together.
    pub fn chosen(&self, names: &[String]) -> Result<Vec<Stored>> {
        together(names)?;
        names
            .iter()
            .map(|n| match self.get(n) {
                Ok(s) => Ok(s),
                Err(e) if !real(&self.folder.join(n), true) => {
                    bail!("the skill {n} is no longer there; turn it off ({e})")
                }
                Err(e) => Err(e.context(format!("the skill {n} cannot be read"))),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let home =
            std::env::temp_dir().join(format!("langrad-skills-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        home
    }

    #[test]
    fn an_own_skill_is_kept_listed_exported_and_erased() {
        let home = home("own");
        let skills = Skills::open(&home);
        assert!(skills.list().unwrap().is_empty());
        let s = skills
            .keep_own(
                "Short letters",
                "When I ask for an email",
                "Three sentences.",
                false,
            )
            .unwrap();
        assert_eq!(s.skill.name, "short-letters");
        assert_eq!(
            (s.made_by, s.programs, s.changed),
            (Maker::You, false, false)
        );
        // The open format: the folder has the name, and the file reads back.
        let file = home.join("skills/short-letters/SKILL.md");
        assert_eq!(fs::read_to_string(&file).unwrap(), s.text);
        assert_eq!(parse(&s.text).unwrap(), s.skill);
        assert_eq!(s.fingerprint, fingerprint(&s.text));
        let twice = skills
            .keep_own("short letters", "w", "x", false)
            .unwrap_err();
        assert!(twice.to_string().contains("already"), "{twice}");
        let new = skills
            .keep_own("Short letters", "w", "Two sentences.", true)
            .unwrap();
        assert_eq!(new.skill.body, "Two sentences.");
        assert_ne!(new.fingerprint, s.fingerprint);
        assert_eq!(skills.list().unwrap().len(), 1);
        // A change by hand is seen.
        fs::write(&file, new.text.replace("Two", "Ten")).unwrap();
        assert!(skills.get("short-letters").unwrap().changed);
        skills.remove("short-letters").unwrap();
        assert!(skills.list().unwrap().is_empty());
        assert!(skills.get("short-letters").is_err());
        assert!(skills.remove("short-letters").is_err());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_skill_with_programs_is_kept_as_text_only_and_marked() {
        let home = home("programs");
        let skills = Skills::open(&home);
        let text = "---\nname: deploy\ndescription: Deploys things\nlicense: MIT\nallowed-tools: Bash(*)\n---\nRun scripts/go.sh\n";
        let s = skills
            .keep(
                text,
                &["scripts/go.sh".into(), "references/more.md".into()],
                "a test",
                Maker::Others,
                false,
            )
            .unwrap();
        assert!(s.programs);
        assert_eq!(s.made_by, Maker::Others);
        assert_eq!(s.text, text);
        assert_eq!(s.skill.ignored, ["allowed-tools"]);
        let kept: Vec<_> = fs::read_dir(home.join("skills/deploy"))
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(kept.contains(&"SKILL.md".into()) && kept.contains(&"langrad.json".into()));
        // A folder put there by hand: its programs are noticed and never read.
        let dir = home.join("skills/by-hand");
        fs::create_dir_all(dir.join("scripts")).unwrap();
        fs::write(dir.join("scripts/run.sh"), "#!/bin/sh\ntouch ran\n").unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: by-hand\ndescription: d\n---\nx\n",
        )
        .unwrap();
        let s = skills.get("by-hand").unwrap();
        assert_eq!(
            (s.programs, s.made_by, s.changed),
            (true, Maker::Others, false)
        );
        assert!(!dir.join("ran").exists() && !home.join("ran").exists());
        let plain = skills.keep(
            &text.replace("deploy", "plain"),
            &[],
            "",
            Maker::Others,
            false,
        );
        assert!(!plain.unwrap().programs);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn what_cannot_be_read_is_listed_with_the_reason_and_can_be_erased() {
        let home = home("broken");
        let skills = Skills::open(&home);
        let folder = home.join("skills");
        for (name, text) in [
            (
                "other-name",
                "---\nname: something\ndescription: d\n---\nx\n",
            ),
            ("no-fields", "Just do it.\n"),
            (
                "Not A Name",
                "---\nname: not-a-name\ndescription: d\n---\nx\n",
            ),
        ] {
            fs::create_dir_all(folder.join(name)).unwrap();
            fs::write(folder.join(name).join("SKILL.md"), text).unwrap();
        }
        fs::create_dir_all(folder.join("empty")).unwrap();
        fs::create_dir_all(folder.join("huge")).unwrap();
        let huge = format!(
            "---\nname: huge\ndescription: d\n---\n{}",
            "x".repeat(MOST_BYTES as usize)
        );
        fs::write(folder.join("huge/SKILL.md"), &huge).unwrap();
        fs::write(folder.join("a-file"), "not a skill").unwrap();
        let all = skills.list().unwrap();
        let why = |folder: &str| {
            let e = all.iter().find(|e| e.folder == folder).unwrap();
            e.skill.as_ref().unwrap_err().clone()
        };
        assert_eq!(all.len(), 5);
        assert!(why("other-name").contains("name of the folder"));
        assert!(why("no-fields").contains("begins with a line"));
        assert!(why("Not A Name").contains("name of the folder"));
        assert!(why("empty").contains("no file SKILL.md"));
        assert!(why("huge").contains("larger than 256 KB"));
        assert!(skills.keep(&huge, &[], "", Maker::Others, false).is_err());
        skills.remove("Not A Name").unwrap();
        for bad in ["", ".", "..", "../skills", "a/b", "a\\b"] {
            assert!(skills.remove(bad).is_err(), "{bad}");
            assert!(skills.get(bad).is_err(), "{bad}");
        }
        assert!(folder.exists());
        fs::remove_dir_all(&home).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let home = home("links");
        let skills = Skills::open(&home);
        let secret = home.join("secret.md");
        fs::create_dir_all(home.join("skills/linked")).unwrap();
        fs::write(&secret, "---\nname: linked\ndescription: d\n---\nsecret\n").unwrap();
        std::os::unix::fs::symlink(&secret, home.join("skills/linked/SKILL.md")).unwrap();
        assert!(
            skills
                .get("linked")
                .unwrap_err()
                .to_string()
                .contains("link")
        );
        // A link to a folder is no skill, and erasing it is refused.
        let elsewhere = home.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(
            elsewhere.join("SKILL.md"),
            "---\nname: away\ndescription: d\n---\nx\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&elsewhere, home.join("skills/away")).unwrap();
        assert!(skills.get("away").is_err());
        assert!(skills.remove("away").is_err());
        assert_eq!(skills.list().unwrap().len(), 1);
        assert!(elsewhere.join("SKILL.md").exists());
        let text = "---\nname: away\ndescription: d\n---\nx\n";
        assert!(skills.keep(text, &[], "", Maker::Others, true).is_err());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn at_most_three_skills_are_on_in_a_chat() {
        let home = home("on");
        let skills = Skills::open(&home);
        let names: Vec<String> = ["one", "two", "three", "four"].map(String::from).into();
        for n in &names {
            skills.keep_own(n, "when", "what", false).unwrap();
        }
        assert!(skills.on(7).unwrap().is_empty());
        skills.turn_on(7, &names[..3]).unwrap();
        assert_eq!(skills.on(7).unwrap(), names[..3]);
        let four = skills.turn_on(7, &names).unwrap_err().to_string();
        assert!(four.contains("at most 3"), "{four}");
        assert_eq!(skills.on(7).unwrap(), names[..3]);
        let gone = skills.turn_on(8, &["five".into()]).unwrap_err().to_string();
        assert!(gone.contains("no longer there"), "{gone}");
        assert!(skills.turn_on(8, &["../x".into()]).is_err());
        // Another chat has its own, and an erased skill is off everywhere.
        skills.turn_on(8, &names[3..]).unwrap();
        skills.remove("two").unwrap();
        assert_eq!(skills.on(7).unwrap(), ["one", "three"]);
        assert_eq!(skills.on(8).unwrap(), ["four"]);
        skills.forget_chat(7).unwrap();
        assert!(skills.on(7).unwrap().is_empty());
        let kept = fs::read_to_string(home.join("skill-chats.json")).unwrap();
        assert_eq!(kept, r#"{"8":["four"]}"#);
        fs::remove_dir_all(&home).unwrap();
    }
}

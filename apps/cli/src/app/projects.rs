//! What the window and the command line ask of projects. Everything goes in
//! and comes out as JSON.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufReader, BufWriter},
    path::{Path, PathBuf},
};
use workspace::{Kind, Projects, Query, Role, TaskChange, decode, read_file};

fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().with_context(|| format!("{k} is missing"))
}

/// `None` if it was left out; anything but text is a mistake.
fn maybe<'a>(v: &'a Value, k: &str) -> Result<Option<&'a str>> {
    match &v[k] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        _ => anyhow::bail!("{k} must be text"),
    }
}

fn maybe_number(v: &Value, k: &str) -> Result<Option<i64>> {
    match &v[k] {
        Value::Null => Ok(None),
        n => n
            .as_i64()
            .map(Some)
            .with_context(|| format!("{k} must be a whole number")),
    }
}

fn number(v: &Value, k: &str) -> Result<i64> {
    maybe_number(v, k)?.with_context(|| format!("{k} is missing"))
}

/// Write a new private file, all of it or none.
fn write_new<T>(
    out: &Path,
    write: impl FnOnce(&mut BufWriter<fs::File>) -> Result<T>,
) -> Result<T> {
    ensure!(
        out.symlink_metadata().is_err(),
        "{} already exists; choose another name",
        out.display()
    );
    let mut partial = out
        .file_name()
        .context("give the name of a file")?
        .to_owned();
    partial.push(format!(".{}.partial", std::process::id()));
    let partial = out.with_file_name(partial);
    let mut file = BufWriter::new(crate::corrections::private_file(&partial, false)?);
    let done = write(&mut file).and_then(|done| {
        file.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        fs::rename(&partial, out)?;
        Ok(done)
    });
    if done.is_err() {
        let _ = fs::remove_file(&partial);
    }
    done
}

fn open_archive(path: &Path) -> Result<BufReader<fs::File>> {
    let file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        "{} is not a file",
        path.display()
    );
    Ok(BufReader::new(file))
}

/// Answer one call, or `None` if `name` has nothing to do with projects.
/// `member` is who asks, as the caller knows it and never as the page says it;
/// empty means the person whose computer this is.
pub fn command(
    home: &Path,
    member: &str,
    name: &str,
    v: &Value,
    now: i64,
) -> Result<Option<Value>> {
    if !name.starts_with("project-") {
        return Ok(None);
    }
    let mut p = Projects::open(home, now)?;
    let here = p.here()?;
    let m: &str = if member.is_empty() { &here } else { member };
    // Paths are places on this computer, so other members cannot name them.
    let path = |k: &str| -> Result<PathBuf> {
        let path = PathBuf::from(text(v, k)?);
        ensure!(
            m == here,
            "only the person whose computer this is can choose a file or folder on it"
        );
        ensure!(path.is_absolute(), "give the whole path");
        Ok(path)
    };
    let project = || text(v, "project");
    let item = || text(v, "item");
    let or_empty = |k: &str| Ok::<_, anyhow::Error>(maybe(v, k)?.unwrap_or_default());
    Ok(Some(match name {
        "project-list" => json!(p.list(m)?),
        "project-new" => json!({"id": p.create(m, text(v, "name")?, or_empty("about")?, now)?}),
        "project-show" => json!(p.show(m, project()?)?),
        "project-rename" => {
            p.rename(m, project()?, text(v, "name")?, maybe(v, "about")?, now)?;
            json!({})
        }
        "project-archive" | "project-unarchive" => {
            p.archive(m, project()?, name == "project-archive", now)?;
            json!({})
        }
        "project-delete-ask" => json!(p.removal(m, project()?)?),
        "project-delete" => {
            p.delete(m, project()?, text(v, "approval")?)?;
            json!({})
        }
        "project-link" => {
            let kind: Kind = text(v, "kind")?.parse()?;
            json!({"id": p.link(m, project()?, kind, text(v, "reference")?, now)?})
        }
        "project-remove" => json!({"erased": p.remove(m, project()?, item()?, now)?}),
        "project-item" => json!(p.read(m, project()?, item()?)?),
        "project-rights" => {
            p.set_rights(m, project()?, item()?, text(v, "rights")?, now)?;
            json!({})
        }
        "project-chat-continue" => {
            json!({"chat": p.continue_chat(m, project()?, item()?, now)?})
        }
        "project-save-item" => {
            use std::io::Write;
            let out = path("path")?;
            let bytes = p.bytes(m, project()?, item()?)?;
            write_new(&out, |f| Ok(f.write_all(&bytes)?))?;
            json!({"bytes": bytes.len()})
        }
        "project-file-add" => {
            let (name, bytes) = if v["base64"].is_null() {
                let from = path("path")?;
                let own = from.file_name().and_then(|n| n.to_str());
                let name = maybe(v, "name")?.or(own).context("name is missing")?;
                (name.to_string(), read_file(&from)?)
            } else {
                (text(v, "name")?.into(), decode(text(v, "base64")?)?)
            };
            json!({"id": p.add_file(m, project()?, &name, &bytes, now)?})
        }
        "project-folder-add" => {
            json!({"id": p.allow_folder(m, project()?, &path("path")?, now)?})
        }
        "project-folder-remove" => {
            p.forget_folder(m, project()?, text(v, "folder")?, now)?;
            json!({})
        }
        "project-file-link" => {
            let (folder, inner) = (text(v, "folder")?, text(v, "path")?);
            json!({"id": p.link_file(m, project()?, folder, inner, now)?})
        }
        "project-task-new" => {
            let (title, detail) = (text(v, "title")?, or_empty("detail")?);
            json!({"id": p.add_task(m, project()?, title, detail, or_empty("worker")?, now)?})
        }
        "project-task-change" => {
            let own = |k: &str| Ok::<_, anyhow::Error>(maybe(v, k)?.map(String::from));
            let change = TaskChange {
                title: own("title")?,
                detail: own("detail")?,
                worker: own("worker")?,
                state: maybe(v, "state")?.map(str::parse).transpose()?,
            };
            let revision = number(v, "revision")?;
            json!({"revision": p.change_task(m, project()?, item()?, revision, &change, now)?})
        }
        "project-note" => {
            let words = text(v, "text")?;
            json!({"id": p.add_note(m, project()?, or_empty("worker")?, words, now)?})
        }
        "project-notes" => json!(p.own_notes(m)?),
        "project-note-for-all" => {
            p.note_for_all(m, number(v, "note")?, now)?;
            json!({})
        }
        "project-memory" => json!(p.memory(m, maybe(v, "project")?, or_empty("worker")?)?),
        "project-search" => {
            let usual = Query::default();
            let count = |k: &str, usual: usize| -> Result<usize> {
                maybe_number(v, k)?.map_or(Ok(usual), |n| {
                    n.try_into()
                        .with_context(|| format!("{k} cannot be less than 0"))
                })
            };
            json!(p.search(
                m,
                &Query {
                    words: text(v, "words")?.into(),
                    project: maybe(v, "project")?.map(String::from),
                    kind: maybe(v, "kind")?.map(String::from),
                    archived: v["archived"] == json!(true),
                    since: maybe_number(v, "since")?,
                    until: maybe_number(v, "until")?,
                    limit: count("limit", usual.limit)?,
                    skip: count("skip", usual.skip)?,
                }
            )?)
        }
        "project-suggest" => json!(p.suggest(m, text(v, "start")?)?),
        "project-people" => json!(p.people(m)?),
        "project-person-add" => {
            json!({"id": p.add_person(m, text(v, "name")?, maybe(v, "id")?, now)?})
        }
        "project-person-block" => {
            let blocked = v["blocked"].as_bool().context("blocked is missing")?;
            p.block(m, text(v, "person")?, blocked)?;
            json!({})
        }
        "project-share" => {
            let role: Role = text(v, "role")?.parse()?;
            p.share(m, project()?, text(v, "person")?, role, now)?;
            json!({})
        }
        "project-unshare" => {
            p.unshare(m, project()?, text(v, "person")?, now)?;
            json!({})
        }
        "project-export" => {
            let out = path("path")?;
            let saved = write_new(&out, |f| p.export(m, project()?, f, now))?;
            let mut answer = json!(saved);
            answer["path"] = json!(out);
            answer
        }
        "project-restore" => {
            let mut from = open_archive(&path("path")?)?;
            json!(p.restore(m, &mut from, maybe(v, "name")?, now)?)
        }
        "project-compare" => json!(match maybe(v, "with")? {
            Some(other) => p.compare(m, project()?, other)?,
            None => p.compare_archive(m, project()?, &mut open_archive(&path("path")?)?)?,
        }),
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_work_and_other_members_cannot_name_paths() {
        let root = std::env::temp_dir().join(format!("langrad-projects-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let home = root.join("home");
        let ask = |member: &str, name: &str, v: Value| -> Result<Value> {
            Ok(command(&home, member, name, &v, 5)?.expect("a known call"))
        };
        assert!(
            command(&home, "", "chats", &json!({}), 5)
                .unwrap()
                .is_none()
        );
        assert!(
            command(&home, "", "project-nothing", &json!({}), 5)
                .unwrap()
                .is_none()
        );
        let id = ask("", "project-new", json!({"name": "Test"})).unwrap()["id"].clone();
        let hello = json!({"project": id, "name": "a.txt", "base64": "aGVsbG8="});
        let file = ask("", "project-file-add", hello).unwrap()["id"].clone();
        let one = json!({"project": id, "item": file});
        assert_eq!(
            ask("", "project-item", one).unwrap()["content"]["text"],
            "hello"
        );
        let found = ask("", "project-search", json!({"words": "hello"})).unwrap();
        assert_eq!(found["total"], 1);
        assert_eq!(found["hits"][0]["title"], "a.txt");
        let bad = json!({"words": "hello", "limit": -1});
        assert!(ask("", "project-search", bad).is_err());

        let out = root.join("a.langrad");
        let export = json!({"project": id, "path": out});
        let saved = ask("", "project-export", export.clone()).unwrap();
        assert_eq!(saved["bytes"], out.metadata().unwrap().len());
        assert!(
            ask("", "project-export", export.clone()).is_err(),
            "overwrote"
        );
        assert!(ask("", "project-export", json!({"project": id, "path": "a"})).is_err());
        let gone = json!({"project": "none", "path": root.join("b")});
        assert!(ask("", "project-export", gone).is_err());
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            2,
            "left a partial file"
        );
        let back = ask("", "project-restore", json!({"path": out})).unwrap();
        assert_eq!(back["name"], "Test (2)");
        for with in [json!({"with": back["id"]}), json!({"path": out})] {
            let mut v = with;
            v["project"] = id.clone();
            assert_eq!(ask("", "project-compare", v).unwrap()["same"], true);
        }

        let bob = ask("", "project-person-add", json!({"name": "Bob"})).unwrap()["id"].clone();
        let bob = bob.as_str().unwrap();
        let share = json!({"project": id, "person": bob, "role": "owner"});
        ask("", "project-share", share).unwrap();
        assert_eq!(
            ask(bob, "project-list", json!({}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        for (name, v) in [
            (
                "project-export",
                json!({"project": id, "path": root.join("c")}),
            ),
            ("project-file-add", json!({"project": id, "path": out})),
            ("project-restore", json!({"path": out})),
            ("project-compare", json!({"project": id, "path": out})),
            (
                "project-save-item",
                json!({"project": id, "item": file, "path": root.join("d")}),
            ),
        ] {
            let e = ask(bob, name, v).unwrap_err().to_string();
            assert!(e.contains("only the person"), "{name}: {e}");
        }
        // A member named in the body changes nothing.
        let as_other = json!({"member": here_id(&home)});
        assert!(ask(bob, "project-notes", as_other).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    fn here_id(home: &Path) -> String {
        Projects::open(home, 5).unwrap().here().unwrap()
    }
}

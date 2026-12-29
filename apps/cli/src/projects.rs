//! Commands for projects.

use crate::app::projects::command as call;
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use code::project::plain;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct ProjectsArgs {
    /// Act as this member, to see what they see: a name or an id
    #[arg(long, global = true, default_value = "")]
    member: String,
    #[command(subcommand)]
    command: Command,
}

/// PROJECT is a name, an id, or the first 6 or more characters of an id.
#[derive(Subcommand)]
pub enum Command {
    List,
    Create {
        name: String,
        #[arg(long, default_value = "")]
        about: String,
    },
    /// Show what is in a project and who can see it
    Show {
        project: String,
    },
    Rename {
        project: String,
        name: String,
        #[arg(long)]
        about: Option<String>,
    },
    /// Keep a project, but allow no changes in it
    Archive {
        project: String,
    },
    Unarchive {
        project: String,
    },
    /// Show what deleting a project would erase; with the code, delete it
    Delete {
        project: String,
        /// The code shown without this option
        #[arg(long)]
        approve: Option<String>,
    },
    /// Add a chat, note, worker, version (dev:3), correction or change that is
    /// saved on this computer, without copying it
    Link {
        project: String,
        kind: String,
        /// Its number or name
        reference: String,
    },
    /// Take an item out of a project
    Remove {
        project: String,
        item: String,
    },
    /// Print one item
    Read {
        project: String,
        item: String,
    },
    /// Write one item to a new file; for a version, its trained add-on
    Save {
        project: String,
        item: String,
        out: PathBuf,
    },
    /// Say what may be done with an item, such as its licence
    Rights {
        project: String,
        item: String,
        rights: String,
    },
    /// Turn a restored chat into one that can go on
    ContinueChat {
        project: String,
        item: String,
    },
    /// Store a copy of a file in a project
    AddFile {
        project: String,
        file: PathBuf,
        /// Another name, such as docs/plan.txt
        #[arg(long)]
        name: Option<String>,
    },
    /// Allow a folder, so that its files can be attached without copying
    AllowFolder {
        project: String,
        folder: PathBuf,
    },
    /// Take that permission back and detach the folder's files
    ForgetFolder {
        project: String,
        /// Its id, from `show`
        folder: String,
    },
    /// Attach a file of an allowed folder without copying it
    LinkFile {
        project: String,
        /// Its id, from `show`
        folder: String,
        /// Path inside the folder
        file: String,
    },
    /// Add a task
    AddTask {
        project: String,
        title: String,
        #[arg(long, default_value = "")]
        detail: String,
        #[arg(long, default_value = "")]
        worker: String,
    },
    /// Change a task
    Task {
        project: String,
        item: String,
        /// todo, doing, blocked, done or dropped
        #[arg(long)]
        state: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        detail: Option<String>,
        #[arg(long)]
        worker: Option<String>,
    },
    /// Remember a note that only chats of this project use
    AddNote {
        project: String,
        text: String,
        #[arg(long, default_value = "")]
        worker: String,
    },
    /// List the notes saved outside projects, and where each is used
    Notes,
    /// Use a note in all chats again
    NoteForAll {
        note: i64,
    },
    /// List exactly the notes a chat in a project would use
    Memory {
        project: Option<String>,
        #[arg(long, default_value = "")]
        worker: String,
    },
    /// Search everything in your projects
    Search {
        words: String,
        #[arg(long)]
        project: Option<String>,
        /// chat, note, worker, version, correction, change, file, task or project
        #[arg(long)]
        kind: Option<String>,
        /// Search archived projects too
        #[arg(long)]
        archived: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        skip: usize,
    },
    /// List the members known here
    People,
    /// Make a member known here; they see nothing until you share something
    AddPerson {
        name: String,
        /// Only for a paired device that already has an id
        #[arg(long)]
        id: Option<String>,
    },
    /// Take away all access of a member at once
    Block {
        person: String,
    },
    Unblock {
        person: String,
    },
    /// Give a member a role in a project, or change it
    Share {
        project: String,
        person: String,
        /// owner, editor or viewer
        role: String,
    },
    /// Take a member out of a project
    Unshare {
        project: String,
        person: String,
    },
    /// Save a whole project as one file. It is not encrypted.
    Export {
        project: String,
        out: PathBuf,
    },
    /// Restore such a file as a new project
    Restore {
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Check whether a project is the same as another one or as a saved file
    Compare {
        project: String,
        #[arg(required_unless_present = "file", conflicts_with = "file")]
        other: Option<String>,
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

/// The one thing in a list that has this id, beginning of an id, or name.
fn pick(all: &Value, what: &str, wanted: &str) -> Result<String> {
    let all: Vec<(&str, &str)> = all
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let name = x["name"].as_str().or(x["title"].as_str())?;
            Some((x["id"].as_str()?, name))
        })
        .collect();
    for way in 0..3 {
        let fits = |id: &str, name: &str| match way {
            0 => id == wanted,
            1 => name == wanted,
            _ => wanted.len() >= 6 && id.starts_with(wanted),
        };
        let found: Vec<_> = all.iter().filter(|(id, name)| fits(id, name)).collect();
        match found[..] {
            [] => {}
            [one] => return Ok(one.0.into()),
            _ => bail!("more than one {what} is called {wanted}; use the id"),
        }
    }
    bail!("there is no {what} {wanted}")
}

fn whole(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).with_context(|| format!("opening {}", path.display()))
}

pub fn run(home: &Path, args: ProjectsArgs, as_json: bool, now: i64) -> Result<()> {
    let ask = |member: &str, name: &str, v: Value| -> Result<Value> {
        call(home, member, name, &v, now)?.context("not found")
    };
    let member = if args.member.is_empty() {
        String::new()
    } else {
        pick(
            &ask("", "project-people", json!({}))?,
            "member",
            &args.member,
        )?
    };
    let ask = |name: &str, v: Value| ask(&member, name, v);
    let project = |p: &str| pick(&ask("project-list", json!({}))?, "project", p);
    let person = |p: &str| pick(&ask("project-people", json!({}))?, "member", p);
    let item = |p: &str, i: &str| -> Result<(String, String)> {
        let p = project(p)?;
        let i = pick(
            &ask("project-show", json!({ "project": p }))?["items"],
            "item",
            i,
        )?;
        Ok((p, i))
    };
    let one = |p: &str, i: &str| -> Result<Value> {
        let (p, i) = item(p, i)?;
        Ok(json!({"project": p, "item": i}))
    };
    let answer = match &args.command {
        Command::List => ask("project-list", json!({})),
        Command::Create { name, about } => {
            ask("project-new", json!({"name": name, "about": about}))
        }
        Command::Show { project: p } => ask("project-show", json!({"project": project(p)?})),
        Command::Rename {
            project: p,
            name,
            about,
        } => ask(
            "project-rename",
            json!({"project": project(p)?, "name": name, "about": about}),
        ),
        Command::Archive { project: p } => ask("project-archive", json!({"project": project(p)?})),
        Command::Unarchive { project: p } => {
            ask("project-unarchive", json!({"project": project(p)?}))
        }
        Command::Delete {
            project: p,
            approve: None,
        } => ask("project-delete-ask", json!({"project": project(p)?})),
        Command::Delete {
            project: p,
            approve: Some(code),
        } => ask(
            "project-delete",
            json!({"project": project(p)?, "approval": code}),
        ),
        Command::Link {
            project: p,
            kind,
            reference,
        } => ask(
            "project-link",
            json!({"project": project(p)?, "kind": kind, "reference": reference}),
        ),
        Command::Remove {
            project: p,
            item: i,
        } => ask("project-remove", one(p, i)?),
        Command::Read {
            project: p,
            item: i,
        } => ask("project-item", one(p, i)?),
        Command::Save {
            project: p,
            item: i,
            out,
        } => {
            let mut v = one(p, i)?;
            v["path"] = json!(whole(out)?);
            ask("project-save-item", v)
        }
        Command::Rights {
            project: p,
            item: i,
            rights,
        } => {
            let mut v = one(p, i)?;
            v["rights"] = json!(rights);
            ask("project-rights", v)
        }
        Command::ContinueChat {
            project: p,
            item: i,
        } => ask("project-chat-continue", one(p, i)?),
        Command::AddFile {
            project: p,
            file,
            name,
        } => ask(
            "project-file-add",
            json!({"project": project(p)?, "path": whole(file)?, "name": name}),
        ),
        Command::AllowFolder { project: p, folder } => ask(
            "project-folder-add",
            json!({"project": project(p)?, "path": whole(folder)?}),
        ),
        Command::ForgetFolder { project: p, folder } => ask(
            "project-folder-remove",
            json!({"project": project(p)?, "folder": folder}),
        ),
        Command::LinkFile {
            project: p,
            folder,
            file,
        } => ask(
            "project-file-link",
            json!({"project": project(p)?, "folder": folder, "path": file}),
        ),
        Command::AddTask {
            project: p,
            title,
            detail,
            worker,
        } => ask(
            "project-task-new",
            json!({"project": project(p)?, "title": title, "detail": detail, "worker": worker}),
        ),
        Command::Task {
            project: p,
            item: i,
            state,
            title,
            detail,
            worker,
        } => {
            ensure!(
                state.is_some() || title.is_some() || detail.is_some() || worker.is_some(),
                "say what to change, such as --state doing"
            );
            let mut v = one(p, i)?;
            let now = ask("project-item", v.clone())?;
            let own = json!({"state": state, "title": title, "detail": detail, "worker": worker,
                             "revision": now["item"]["task"]["revision"]});
            for (k, x) in own.as_object().into_iter().flatten() {
                v[k] = x.clone();
            }
            ask("project-task-change", v)
        }
        Command::AddNote {
            project: p,
            text,
            worker,
        } => ask(
            "project-note",
            json!({"project": project(p)?, "text": text, "worker": worker}),
        ),
        Command::Notes => ask("project-notes", json!({})),
        Command::NoteForAll { note } => ask("project-note-for-all", json!({ "note": note })),
        Command::Memory { project: p, worker } => {
            let p = p.as_deref().map(project).transpose()?;
            ask("project-memory", json!({"project": p, "worker": worker}))
        }
        Command::Search {
            words,
            project: p,
            kind,
            archived,
            limit,
            skip,
        } => {
            let p = p.as_deref().map(project).transpose()?;
            ask(
                "project-search",
                json!({"words": words, "project": p, "kind": kind, "archived": archived,
                       "limit": limit, "skip": skip}),
            )
        }
        Command::People => ask("project-people", json!({})),
        Command::AddPerson { name, id } => {
            ask("project-person-add", json!({"name": name, "id": id}))
        }
        Command::Block { person: who } => ask(
            "project-person-block",
            json!({"person": person(who)?, "blocked": true}),
        ),
        Command::Unblock { person: who } => ask(
            "project-person-block",
            json!({"person": person(who)?, "blocked": false}),
        ),
        Command::Share {
            project: p,
            person: who,
            role,
        } => ask(
            "project-share",
            json!({"project": project(p)?, "person": person(who)?, "role": role}),
        ),
        Command::Unshare {
            project: p,
            person: who,
        } => ask(
            "project-unshare",
            json!({"project": project(p)?, "person": person(who)?}),
        ),
        Command::Export { project: p, out } => ask(
            "project-export",
            json!({"project": project(p)?, "path": whole(out)?}),
        ),
        Command::Restore { file, name } => ask(
            "project-restore",
            json!({"path": whole(file)?, "name": name}),
        ),
        Command::Compare {
            project: p,
            other,
            file,
        } => {
            let other = other.as_deref().map(project).transpose()?;
            let file = file.as_deref().map(whole).transpose()?;
            ask(
                "project-compare",
                json!({"project": project(p)?, "with": other, "path": file}),
            )
        }
    }?;
    if as_json {
        println!("{answer}");
    } else {
        print!("{}", plain(&readable(&args.command, &answer)));
    }
    Ok(())
}

/// A field as text without quotes.
fn t(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}

fn lines(all: &Value, none: &str, line: impl Fn(&Value) -> String) -> String {
    match all.as_array() {
        Some(all) if !all.is_empty() => all.iter().map(|x| line(x) + "\n").collect(),
        _ => format!("{none}\n"),
    }
}

fn readable(command: &Command, a: &Value) -> String {
    let left_out = || match a["left_out"].as_array() {
        Some(all) if !all.is_empty() => {
            format!(
                "not in the file:\n{}",
                lines(&a["left_out"], "", |x| format!("  {}", t(x)))
            )
        }
        _ => String::new(),
    };
    match command {
        Command::List => lines(a, "no projects yet", |p| {
            let (name, state) = (t(&p["name"]), t(&p["state"]));
            format!(
                "{}\t{name}\t{state}\t{}\t{} items",
                t(&p["id"]),
                t(&p["role"]),
                p["items"]
            )
        }),
        Command::Show { .. } => {
            let p = &a["project"];
            let mut out = format!(
                "{} ({}, you are {})\n",
                t(&p["name"]),
                t(&p["state"]),
                t(&p["role"])
            );
            if p["about"] != json!("") {
                out += &format!("{}\n", t(&p["about"]));
            }
            out += "\nITEMS\n";
            out += &lines(&a["items"], "nothing yet", |i| {
                let kind = match &i["task"]["state"] {
                    Value::Null => t(&i["kind"]),
                    state => format!("task, {}", t(state)),
                };
                let gone = if i["missing"] == json!(true) {
                    "\t(original is gone)"
                } else {
                    ""
                };
                format!("{}\t{kind}\t{}{gone}", t(&i["id"]), t(&i["title"]))
            });
            out += "\nMEMBERS\n";
            out += &lines(&a["members"], "", |m| {
                format!("{}\t{}\t{}", t(&m["id"]), t(&m["name"]), t(&m["role"]))
            });
            if a["folders"] != json!([]) {
                out += "\nFOLDERS\n";
                out += &lines(&a["folders"], "", |f| {
                    format!("{}\t{}", t(&f["id"]), t(&f["path"]))
                });
            }
            out
        }
        Command::Delete { approve: None, .. } => format!(
            "{} has {} items. {} of them ({} bytes) are only in this project and would be erased\n\
             for good. Linked chats, notes, workers and files stay.\n\
             to delete it, run this again with --approve {}\n",
            t(&a["name"]),
            a["items"],
            a["copies"],
            a["bytes"],
            t(&a["approval"])
        ),
        Command::Delete { .. } => "deleted\n".into(),
        Command::Remove { .. } if a["erased"] == json!(true) => {
            "erased; the project held the only copy\n".into()
        }
        Command::Remove { .. } => "taken out of the project; the original stays\n".into(),
        Command::Read { .. } => match (&a["content"]["text"], &a["item"]["kind"]) {
            (Value::String(s), _) => format!("{s}\n"),
            (_, k) if k == "file" => "this file is not text; use `save`\n".into(),
            _ => format!("{:#}\n", a["content"]),
        },
        Command::Save { .. } => format!("wrote {} bytes\n", a["bytes"]),
        Command::ContinueChat { .. } => {
            format!("go on with `langrad chat --continue {}`\n", a["chat"])
        }
        Command::Notes => lines(a, "nothing is remembered", |n| {
            format!("{}\t{}\t{}", n["note"], t(&n["scope"]), t(&n["text"]))
        }),
        Command::Memory { .. } => lines(a, "no notes", |n| t(&n["text"])),
        Command::Search { .. } => {
            let mut out = lines(&a["hits"], "nothing found", |h| {
                format!(
                    "{}\t{}\t{}\t{}\n    {}",
                    t(&h["project_name"]),
                    t(&h["kind"]),
                    t(&h["title"]),
                    t(&h["item"]),
                    t(&h["part"])
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            });
            if a["suggestions"] != json!([]) {
                out += &format!("words that do occur: {}\n", a["suggestions"]);
            }
            if a["partial"] == json!(true) {
                out += "there is too much text to search all of it; choose a project\n";
            }
            out + &format!("{} in all\n", a["total"])
        }
        Command::People => lines(a, "", |p| {
            let note = match (&p["here"], &p["blocked"]) {
                (Value::Bool(true), _) => "\tthis computer",
                (_, Value::Bool(true)) => "\tblocked",
                _ => "",
            };
            format!("{}\t{}{note}", t(&p["id"]), t(&p["name"]))
        }),
        Command::Export { .. } => format!(
            "saved {} entries ({} bytes) in {}\nit is not encrypted\n{}",
            a["entries"],
            a["bytes"],
            t(&a["path"]),
            left_out()
        ),
        Command::Restore { .. } => format!(
            "restored {} entries exactly as they were saved, as the project {}\n{}",
            a["entries"],
            t(&a["name"]),
            left_out()
        ),
        Command::Compare { .. } if a["same"] == json!(true) => {
            format!("the same; {} entries compared\n", a["checked"])
        }
        Command::Compare { .. } => lines(&a["differences"], "", t),
        _ => match &a["id"] {
            Value::String(id) => format!("{id}\n"),
            _ => "done\n".into(),
        },
    }
}

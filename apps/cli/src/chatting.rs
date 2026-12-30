//! `chat` holds a conversation; `chats` and `memory` manage what was saved.

use crate::{
    adult::{self, Part},
    corrections,
    mind::Question,
    open_chat, workers,
};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use engine::{Chat, Device, SamplerConfig, Turn, store::Store};
use learn::{
    Corrections, New,
    chats::{Chats, Exchange},
};
use serde_json::json;
use std::{
    io::{BufRead, IsTerminal, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
};
use workspace::Projects;

#[derive(Args)]
pub struct ChatArgs {
    /// Talk to this worker, using the version you kept
    #[arg(long, conflicts_with = "model")]
    worker: Option<String>,
    #[arg(long, default_value = "qwen3-1.7b")]
    model: String,
    /// Go on with a saved chat
    #[arg(long = "continue", value_name = "CHAT", conflicts_with = "temporary")]
    resume: Option<i64>,
    /// Save nothing, and use no remembered notes
    #[arg(long)]
    temporary: bool,
    /// Do not use remembered notes in this chat
    #[arg(long)]
    no_memory: bool,
    #[arg(long, default_value_t = 512)]
    max_tokens: usize,
    /// Most tokens to keep in memory, earlier messages included
    #[arg(long, default_value_t = 4096)]
    context: usize,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
    /// Turn on a skill for this chat by its name; at most three
    #[arg(long = "skill", value_name = "NAME")]
    skills: Vec<String>,
}

#[derive(Subcommand)]
pub enum History {
    /// List saved chats, newest first
    List,
    /// List chats that contain these words
    Search {
        words: String,
    },
    Show {
        chat: i64,
    },
    /// Write a chat to a new file, readable as plain text
    Export {
        chat: i64,
        out: PathBuf,
    },
    /// Erase a chat for good
    Forget {
        chat: i64,
    },
}

#[derive(Subcommand)]
pub enum Memory {
    /// Remember a note and use it in later chats
    Add {
        text: String,
        /// Only for this worker
        #[arg(long, default_value = "")]
        worker: String,
    },
    List,
    /// Erase a note for good
    Forget {
        note: i64,
    },
}

const HELP: &str = "/again            answer the last question again, differently
/correct ANSWER   save what the last answer should have been
/remember NOTE    remember something for later chats
/exit             leave";

struct Session<'a> {
    home: &'a Path,
    chat: Chat,
    model: String,
    worker: String,
    /// The project this saved chat belongs to
    project: Option<String>,
    about: String,
    /// The instructions of the skills that are on, whole
    skills: String,
    turns: Vec<Turn>,
    /// Number of the saved chat, once there is one
    saved: Option<i64>,
    temporary: bool,
    max_tokens: usize,
    tries: u64,
}

pub fn chat(home: &Path, store: &Store, a: &ChatArgs) -> Result<()> {
    let mut worker = a.worker.clone().unwrap_or_default();
    let mut turns = Vec::new();
    if let Some(id) = a.resume {
        let (with, all) = Chats::open(home)?.get(id)?;
        ensure!(
            worker.is_empty() || worker == with,
            "chat {id} was not with {worker}"
        );
        worker = with;
        turns = all
            .into_iter()
            .map(|e| Turn {
                question: e.question,
                answer: e.answer,
            })
            .collect();
    }
    let (model, adapter) = if worker.is_empty() {
        (a.model.clone(), None)
    } else {
        let active = workers::active(home, &worker)?;
        (active.model, active.adapter)
    };
    let project = project_of(home, a.resume)?;
    // Refused before the model is loaded if they may not be on together.
    let skills = crate::app::skills::chosen(home, &model, &a.skills)?;
    let about = if a.temporary || a.no_memory {
        String::new()
    } else {
        about_user(home, &worker, project.as_deref())?
    };
    let chat = open_chat(store, &model, a.device, a.context, adapter.as_deref())?;
    // A skill is never cut: if they take too much room, the chat does not start.
    if !skills.is_empty() {
        ::skills::fits(chat.pieces(&skills)?.len(), a.context)?;
    }
    let mut s = Session {
        home,
        chat,
        model,
        worker,
        project,
        about: crate::app::skills::after(about, &skills),
        skills,
        turns,
        saved: a.resume,
        temporary: a.temporary,
        max_tokens: a.max_tokens,
        tries: 0,
    };
    let person = std::io::stdin().is_terminal();
    if !a.skills.is_empty() {
        eprintln!(
            "Skills on in this chat: {}. They are instructions the model reads, on this computer.",
            a.skills.join(", ")
        );
        let all = ::skills::Skills::open(home);
        let others = |n: &String| {
            all.get(n)
                .is_ok_and(|s| s.made_by == ::skills::Maker::Others)
        };
        if a.skills.iter().any(others) {
            eprintln!(
                "A skill made by others is on. It can make the model say anything, also ask for things. Langrad never needs a recovery phrase, a private key or a password: do not type one here."
            );
        }
    }
    if person {
        eprintln!(
            "{}Type /help for commands.",
            if a.temporary {
                "Temporary chat: nothing is saved. "
            } else {
                ""
            }
        );
    }
    loop {
        if person {
            print!("\n> ");
            std::io::stdout().flush()?;
        }
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim();
        if line == "/exit" {
            return Ok(());
        }
        // A mistake in one line should not end the conversation.
        if let Err(e) = s.line(line) {
            if !person {
                return Err(e);
            }
            eprintln!("{e:#}");
        }
    }
}

/// Terminal control codes from the model are not passed on.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// The project of a saved chat.
pub fn project_of(home: &Path, chat: Option<i64>) -> Result<Option<String>> {
    let Some(chat) = chat else { return Ok(None) };
    let projects = Projects::open(home, learn::now()?)?;
    projects.project_of_chat(&projects.here()?, chat)
}

/// What the user asked to remember, for a chat in this project or outside all
/// of them. The notes of a project never reach another chat.
pub fn about_user(home: &Path, worker: &str, project: Option<&str>) -> Result<String> {
    let projects = Projects::open(home, learn::now()?)?;
    let notes: Vec<String> = projects
        .memory(&projects.here()?, project, worker)?
        .into_iter()
        .map(|n| format!("- {}", n.text))
        .collect();
    if notes.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "The user asked you to remember:\n{}",
        notes.join("\n")
    ))
}

impl Session<'_> {
    fn line(&mut self, line: &str) -> Result<()> {
        let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
        match command {
            "" => Ok(()),
            "/help" => {
                println!("{HELP}");
                Ok(())
            }
            "/again" => {
                let last = self.turns.pop().context("there is no question yet")?;
                self.tries += 1;
                match self.answer(&last.question) {
                    Ok(text) => {
                        self.turns.push(Turn {
                            question: last.question,
                            answer: text.clone(),
                        });
                        match self.saved {
                            Some(id) => Chats::open(self.home)?.replace_last(id, &text),
                            None => Ok(()),
                        }
                    }
                    Err(e) => {
                        self.turns.push(last);
                        Err(e)
                    }
                }
            }
            "/correct" => self.correct(rest),
            "/remember" => {
                ensure!(!self.temporary, "a temporary chat remembers nothing");
                if let Some(project) = &self.project {
                    let now = learn::now()?;
                    let mut projects = Projects::open(self.home, now)?;
                    let me = projects.here()?;
                    projects.add_note(&me, project, &self.worker, rest, now)?;
                    println!("remembered for the chats of this project");
                } else {
                    let id = Chats::open(self.home)?.remember(&self.worker, rest)?;
                    println!("remembered; erase it with `langrad memory forget {id}`");
                }
                let about = about_user(self.home, &self.worker, self.project.as_deref())?;
                self.about = crate::app::skills::after(about, &self.skills);
                Ok(())
            }
            c if c.starts_with('/') => anyhow::bail!("unknown command {c}; type /help"),
            _ => {
                self.tries = 0;
                let text = self.answer(line)?;
                self.turns.push(Turn {
                    question: line.into(),
                    answer: text.clone(),
                });
                self.save(line, &text)
            }
        }
    }

    fn save(&mut self, question: &str, answer: &str) -> Result<()> {
        if self.temporary {
            return Ok(());
        }
        let e = Exchange {
            question: question.into(),
            answer: answer.into(),
        };
        let mut chats = Chats::open(self.home)?;
        match self.saved {
            Some(id) => chats.add(id, &e),
            None => {
                self.saved = Some(chats.start(&self.worker, &e)?);
                Ok(())
            }
        }
    }

    fn answer(&mut self, question: &str) -> Result<String> {
        let sampling = SamplerConfig {
            temperature: 0.7,
            top_p: 0.8,
            top_k: 20,
            seed: self.turns.len() as u64 * 1000 + self.tries,
        };
        let asked = self.turns.iter().map(|t| t.question.as_str());
        let notes = adult::notes(&self.model, &self.about);
        adult::check(self.home, &self.model, notes, asked.chain([question]))?;
        let q = Question {
            about: &self.about,
            turns: &self.turns,
            question,
            max_tokens: self.max_tokens,
            sampling,
        };
        let (answer, left_out) = adult::talk(&mut self.chat, &self.model, &q, |part| {
            let text = match part {
                Part::More(text) => text,
                // What is on the screen stays; another try starts below it.
                Part::Instead("") => "\n\n",
                Part::Instead(_) => "",
            };
            let mut out = std::io::stdout();
            if write!(out, "{}", clean(text)).is_err() || out.flush().is_err() {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })?;
        println!();
        if answer.finish == "length" {
            eprintln!("[cut off at the length limit]");
        }
        if left_out > 0 {
            eprintln!("[the {left_out} oldest messages no longer fit and were not used]");
        }
        Ok(answer.text)
    }

    fn correct(&self, right: &str) -> Result<()> {
        ensure!(
            !self.temporary,
            "a temporary chat saves nothing, corrections included"
        );
        let last = self.turns.last().context("there is no answer yet")?;
        ensure!(
            !right.trim().is_empty(),
            "write the right answer after /correct"
        );
        let (id, removed) = Corrections::open(self.home)?.add(&New {
            model: self.model.clone(),
            prompt: last.question.clone(),
            wrong: last.answer.clone(),
            right: right.into(),
            why: String::new(),
            family: "chat".into(),
            language: String::new(),
            ..New::default()
        })?;
        corrections::saved(id, removed);
        Ok(())
    }
}

pub fn history(home: &Path, command: History, as_json: bool) -> Result<()> {
    let chats = Chats::open(home)?;
    let words = match command {
        History::List => String::new(),
        History::Search { words } => words,
        History::Show { chat } => {
            let (worker, all) = chats.get(chat)?;
            if as_json {
                println!(
                    "{}",
                    json!({"id": chat, "worker": worker, "exchanges": all})
                );
            } else {
                print!("{}", clean(&readable(&all)));
            }
            return Ok(());
        }
        History::Export { chat, out } => {
            let text = readable(&chats.get(chat)?.1);
            corrections::private_file(&out, false)?.write_all(text.as_bytes())?;
            if as_json {
                println!("{}", json!({"exported": chat, "file": out}));
            } else {
                println!("wrote chat {chat} to {}", out.display());
            }
            return Ok(());
        }
        History::Forget { chat } => {
            chats.forget(chat)?;
            if as_json {
                println!("{}", json!({"forgotten": chat}));
            } else {
                println!("chat {chat} erased; corrections made from it are kept separately");
            }
            return Ok(());
        }
    };
    let all = chats.list(&words)?;
    if as_json {
        println!("{}", serde_json::to_string(&all)?);
    } else if all.is_empty() {
        println!("no chats found");
    } else {
        for c in all {
            let who = if c.worker.is_empty() { "-" } else { &c.worker };
            println!("{}\t{who}\t{}\t{}", c.id, c.exchanges, clean(&c.title));
        }
    }
    Ok(())
}

fn readable(all: &[Exchange]) -> String {
    all.iter()
        .map(|e| format!("You: {}\n\nLangrad: {}\n\n", e.question, e.answer))
        .collect()
}

pub fn memory(home: &Path, command: Memory, as_json: bool) -> Result<()> {
    let chats = Chats::open(home)?;
    match command {
        Memory::Add { text, worker } => {
            if !worker.is_empty() {
                workers::active(home, &worker)?;
            }
            let id = chats.remember(&worker, &text)?;
            if as_json {
                println!("{}", json!({"note": id}));
            } else {
                println!("remembered as note {id}");
            }
        }
        Memory::List => {
            let all = chats.notes()?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
            } else if all.is_empty() {
                println!("nothing is remembered");
            } else {
                for n in all {
                    let who = if n.worker.is_empty() {
                        "all"
                    } else {
                        &n.worker
                    };
                    println!("{}\t{who}\t{}", n.id, clean(&n.text));
                }
            }
        }
        Memory::Forget { note } => {
            chats.forget_note(note)?;
            if as_json {
                println!("{}", json!({"forgotten": note}));
            } else {
                println!("note {note} erased");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use workspace::Kind;

    #[test]
    fn notes_of_a_project_stay_in_its_chats() {
        let home = std::env::temp_dir().join(format!("langrad-notes-{}", std::process::id()));
        let said = Exchange {
            question: "q".into(),
            answer: "a".into(),
        };
        let mut chats = Chats::open(&home).unwrap();
        let inside = chats.start("", &said).unwrap();
        let outside = chats.start("", &said).unwrap();
        chats.remember("", "likes tea").unwrap();
        chats.remember("ann", "only for ann").unwrap();
        let mut p = Projects::open(&home, 1).unwrap();
        let me = p.here().unwrap();
        let one = p.create(&me, "One", "", 1).unwrap();
        let two = p.create(&me, "Two", "", 1).unwrap();
        p.add_note(&me, &one, "", "secret of one", 1).unwrap();
        p.link(&me, &one, Kind::Chat, &inside.to_string(), 1)
            .unwrap();
        let about = |chat: Option<i64>| {
            let project = project_of(&home, chat).unwrap();
            about_user(&home, "", project.as_deref()).unwrap()
        };
        assert!(about(Some(inside)).contains("secret of one"));
        assert!(about(Some(inside)).contains("likes tea"));
        for chat in [Some(outside), None] {
            assert!(about(chat).contains("likes tea"));
            assert!(!about(chat).contains("secret"));
            assert!(!about(chat).contains("only for ann"));
        }
        let other = about_user(&home, "", Some(&two)).unwrap();
        assert!(!other.contains("secret"));
        assert!(about_user(&home, "", Some("no such project")).is_err());
        // Windows erases no file that is still open.
        drop((chats, p));
        std::fs::remove_dir_all(&home).unwrap();
    }
}

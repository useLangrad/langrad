//! Saved conversations and the notes a user asked to be remembered. Everything
//! stays in one private file on this computer.

use crate::{now, open_private, remove_secrets};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use serde::Serialize;
use std::path::Path;

#[derive(Serialize, Debug, PartialEq)]
pub struct Summary {
    pub id: i64,
    /// Seconds since 1970
    pub created: i64,
    pub worker: String,
    /// Start of the first question
    pub title: String,
    pub exchanges: i64,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Exchange {
    pub question: String,
    pub answer: String,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Note {
    pub id: i64,
    /// The worker it is for; empty means all
    pub worker: String,
    pub text: String,
}

pub struct Chats(Connection);

impl Chats {
    pub fn open(home: &Path) -> Result<Self> {
        Ok(Self(open_private(
            &home.join("chats.db"),
            &["CREATE TABLE chats (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     created INTEGER NOT NULL,
                     worker TEXT NOT NULL
                 );
                 CREATE TABLE exchanges (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     chat INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
                     question TEXT NOT NULL,
                     answer TEXT NOT NULL
                 );
                 CREATE INDEX exchanges_of_chat ON exchanges (chat, id);
                 CREATE TABLE notes (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     worker TEXT NOT NULL,
                     text TEXT NOT NULL
                 );"],
        )?))
    }

    /// Start a conversation with its first exchange, so that empty ones are
    /// never kept. Passwords and keys are removed before saving.
    pub fn start(&mut self, worker: &str, first: &Exchange) -> Result<i64> {
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT INTO chats (created, worker) VALUES (?1, ?2)",
            params![now()?, worker],
        )?;
        let id = tx.last_insert_rowid();
        insert(&tx, id, first)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn add(&self, chat: i64, e: &Exchange) -> Result<()> {
        self.exists(chat)?;
        insert(&self.0, chat, e)
    }

    /// Swap the newest answer for a regenerated one.
    pub fn replace_last(&self, chat: i64, answer: &str) -> Result<()> {
        let n = self.0.execute(
            "UPDATE exchanges SET answer = ?2
             WHERE id = (SELECT max(id) FROM exchanges WHERE chat = ?1)",
            params![chat, remove_secrets(answer).0],
        )?;
        ensure!(n == 1, "there is no chat {chat}");
        Ok(())
    }

    fn exists(&self, chat: i64) -> Result<String> {
        self.0
            .query_row("SELECT worker FROM chats WHERE id = ?1", [chat], |r| {
                r.get(0)
            })
            .map_err(|_| anyhow::anyhow!("there is no chat {chat}"))
    }

    /// Who the conversation was with, and everything said.
    pub fn get(&self, chat: i64) -> Result<(String, Vec<Exchange>)> {
        let worker = self.exists(chat)?;
        let mut q = self
            .0
            .prepare("SELECT question, answer FROM exchanges WHERE chat = ?1 ORDER BY id")?;
        let all = q
            .query_map([chat], |r| {
                Ok(Exchange {
                    question: r.get(0)?,
                    answer: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok((worker, all))
    }

    /// Newest first. `words` keeps only chats containing that text; upper and
    /// lower case count as the same in every language.
    pub fn list(&self, words: &str) -> Result<Vec<Summary>> {
        let words = words.to_lowercase();
        let mut q = self
            .0
            .prepare("SELECT id, created, worker FROM chats ORDER BY id DESC")?;
        let rows: Vec<(i64, i64, String)> = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = Vec::new();
        for (id, created, worker) in rows {
            let all = self.get(id)?.1;
            let found = |s: &str| s.to_lowercase().contains(&words);
            if all.iter().any(|e| found(&e.question) || found(&e.answer)) {
                let first = all[0].question.lines().next().unwrap_or_default();
                out.push(Summary {
                    id,
                    created,
                    worker,
                    title: first.chars().take(60).collect(),
                    exchanges: all.len() as i64,
                });
            }
        }
        Ok(out)
    }

    pub fn forget(&self, chat: i64) -> Result<()> {
        let n = self.0.execute("DELETE FROM chats WHERE id = ?1", [chat])?;
        ensure!(n == 1, "there is no chat {chat}");
        Ok(())
    }

    /// Remember a note for one worker, or for all if `worker` is empty.
    pub fn remember(&self, worker: &str, text: &str) -> Result<i64> {
        let text = remove_secrets(text.trim()).0;
        ensure!(!text.is_empty(), "there is nothing to remember");
        ensure!(
            text.chars().count() <= 500,
            "a note can have 500 characters"
        );
        self.0.execute(
            "INSERT INTO notes (worker, text) VALUES (?1, ?2)",
            params![worker, text],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn notes(&self) -> Result<Vec<Note>> {
        let mut q = self
            .0
            .prepare("SELECT id, worker, text FROM notes ORDER BY id")?;
        let all = q.query_map([], |r| {
            Ok(Note {
                id: r.get(0)?,
                worker: r.get(1)?,
                text: r.get(2)?,
            })
        })?;
        Ok(all.collect::<rusqlite::Result<_>>()?)
    }

    pub fn forget_note(&self, id: i64) -> Result<()> {
        let n = self.0.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        ensure!(n == 1, "there is no note {id}");
        Ok(())
    }
}

fn insert(db: &Connection, chat: i64, e: &Exchange) -> Result<()> {
    db.execute(
        "INSERT INTO exchanges (chat, question, answer) VALUES (?1, ?2, ?3)",
        params![
            chat,
            remove_secrets(&e.question).0,
            remove_secrets(&e.answer).0
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Home;

    fn say(question: &str, answer: &str) -> Exchange {
        Exchange {
            question: question.into(),
            answer: answer.into(),
        }
    }

    #[test]
    fn chats_are_saved_searched_and_erased() {
        let home = Home::new("chats");
        let mut c = Chats::open(&home.0).unwrap();
        let a = c
            .start("dev", &say("Über Rust?\nmore", "A language"))
            .unwrap();
        let b = c.start("", &say("tea", "zebrafish-word")).unwrap();
        c.add(a, &say("and C?", "Older")).unwrap();
        c.replace_last(a, "Much older").unwrap();
        drop(c);

        let c = Chats::open(&home.0).unwrap();
        let (worker, all) = c.get(a).unwrap();
        assert_eq!(worker, "dev");
        assert_eq!(all[0].answer, "A language");
        assert_eq!(all[1], say("and C?", "Much older"));
        let ids = |w: &str| -> Vec<i64> { c.list(w).unwrap().iter().map(|s| s.id).collect() };
        assert_eq!(ids(""), [b, a]);
        assert_eq!(ids("über"), [a]);
        assert_eq!(ids("100%"), Vec::<i64>::new());
        assert_eq!(c.list("tea").unwrap()[0].title, "tea");

        c.forget(b).unwrap();
        assert!(c.get(b).is_err() && c.add(b, &say("x", "y")).is_err());
        assert!(c.forget(b).is_err());
        drop(c);
        let raw = std::fs::read(home.0.join("chats.db")).unwrap();
        assert!(!raw.windows(14).any(|w| w == b"zebrafish-word"));
    }

    #[test]
    fn notes_have_a_scope_and_can_be_erased() {
        let home = Home::new("notes");
        let c = Chats::open(&home.0).unwrap();
        let n = c.remember("dev", " likes short answers ").unwrap();
        c.remember("", "speaks French").unwrap();
        assert_eq!(c.notes().unwrap()[0].text, "likes short answers");
        c.forget_note(n).unwrap();
        assert_eq!(c.notes().unwrap().len(), 1);
        assert!(c.remember("", " ").is_err() && c.forget_note(n).is_err());
    }
}

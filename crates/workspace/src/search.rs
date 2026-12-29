//! Search over everything in the projects a member may see.
//!
//! The index is made for one search, in memory, from only those projects. So
//! an erased chat leaves nothing behind in it, access taken away counts at
//! once, and not even the order of the results tells of a hidden project.

use crate::{
    Projects, Role,
    content::{self, ENTRY, Kind, Sources, read_entry},
    is_here, need,
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;

/// Most text of one item, and of one search, in bytes
const ONE: usize = 1 << 20;
const ALL: usize = 64 << 20;

pub struct Query {
    pub words: String,
    /// Only in this project, also if it is archived
    pub project: Option<String>,
    /// Name of a [`Kind`], or `project` for names and descriptions of projects
    pub kind: Option<String>,
    /// Also in archived projects
    pub archived: bool,
    /// Added at this time or later
    pub since: Option<i64>,
    /// Added at this time or earlier
    pub until: Option<i64>,
    pub limit: usize,
    pub skip: usize,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            words: String::new(),
            project: None,
            kind: None,
            archived: false,
            since: None,
            until: None,
            limit: 20,
            skip: 0,
        }
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Hit {
    pub project: String,
    pub project_name: String,
    pub archived: bool,
    /// Empty for a project itself
    pub item: String,
    pub kind: String,
    pub title: String,
    /// The words with some text around them
    pub part: String,
    pub added: i64,
}

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub total: i64,
    /// There was too much text to search all of it
    pub partial: bool,
    /// Words that do occur, if nothing was found
    pub suggestions: Vec<String>,
}

fn cut(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Words typed by a member, as a query that cannot contain operators. Each
/// must occur, at least as the beginning of a word.
fn all_words(words: &str) -> String {
    words
        .split_whitespace()
        .map(|w| w.replace(['"', '\0'], " "))
        .filter(|w| w.contains(char::is_alphanumeric))
        .map(|w| format!("\"{}\" *", w.trim()))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Fill the index. Returns whether something was left out for its size.
fn index(db: &Connection, sources: &Sources, member: &str, q: &Query) -> Result<bool> {
    // Marks belong to words in Bengali, Hindi and other languages.
    db.execute_batch(
        "CREATE VIRTUAL TABLE temp.found USING fts5(
             title, body, project UNINDEXED, item UNINDEXED, kind UNINDEXED, added UNINDEXED,
             tokenize = \"unicode61 remove_diacritics 2 categories 'L* N* Co Mn Mc'\");
         CREATE VIRTUAL TABLE temp.terms USING fts5vocab('temp', 'found', 'row');",
    )?;
    let mut add = db.prepare("INSERT INTO temp.found VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    let seen = "(?2 IS NULL OR p.id = ?2) AND (p.state = 'active' OR ?3 OR ?2 IS NOT NULL)";
    if q.kind.as_deref().is_none_or(|k| k == "project") {
        let mut all = db.prepare(&format!(
            "SELECT p.name, p.about, p.id, p.created FROM projects p
             JOIN access a ON a.project = p.id AND a.person = ?1
             WHERE {seen} AND p.created BETWEEN ?4 AND ?5"
        ))?;
        let mut rows = all.query(params![
            member,
            q.project,
            q.archived,
            q.since.unwrap_or(i64::MIN),
            q.until.unwrap_or(i64::MAX)
        ])?;
        while let Some(r) = rows.next()? {
            add.execute(params![
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                "",
                "project",
                r.get::<_, i64>(3)?
            ])?;
        }
    }
    // The newest first, so that the oldest are left out if there is too much.
    let mut all = db.prepare(&format!(
        "{ENTRY} JOIN projects p ON p.id = i.project
         JOIN access a ON a.project = p.id AND a.person = ?1
         WHERE {seen} AND i.added BETWEEN ?4 AND ?5 AND (?6 IS NULL OR i.kind = ?6)
         ORDER BY i.seq DESC"
    ))?;
    let rows = all.query_map(
        params![
            member,
            q.project,
            q.archived,
            q.since.unwrap_or(i64::MIN),
            q.until.unwrap_or(i64::MAX),
            q.kind
        ],
        read_entry,
    )?;
    let (mut size, mut partial) = (0, false);
    for e in rows {
        let e = e?;
        // Something erased or damaged elsewhere has no text to find.
        let Ok(Some(bytes)) = sources.main(&e) else {
            continue;
        };
        let (title, body) = if e.kind == Kind::File {
            (e.name.clone(), String::from_utf8(bytes).unwrap_or_default())
        } else {
            let v: Value = serde_json::from_slice(&bytes)?;
            let mut body = String::new();
            content::text(&v, &mut body);
            (content::title(e.kind, &e.name, &v), body)
        };
        let part = cut(&body, ONE.min(ALL - size));
        partial |= part.len() < body.len();
        size += part.len();
        add.execute(params![
            title,
            part,
            e.project,
            e.id,
            e.kind.name(),
            e.added
        ])?;
    }
    Ok(partial)
}

/// Words in the index that begin like this, the most common first.
fn beginning(db: &Connection, start: &str) -> Result<Vec<String>> {
    let start = start.to_lowercase();
    let mut q = db.prepare(
        "SELECT term FROM temp.terms WHERE term >= ?1 AND term < ?1 || char(1114111)
         ORDER BY doc DESC, term LIMIT 8",
    )?;
    let all = q.query_map([start], |r| r.get(0))?;
    Ok(all.collect::<rusqlite::Result<_>>()?)
}

/// The last word, without signs around it.
fn last_word(words: &str) -> String {
    words
        .split(|c: char| !c.is_alphanumeric())
        .rfind(|w| !w.is_empty())
        .unwrap_or_default()
        .to_string()
}

impl Projects {
    pub fn search(&self, member: &str, q: &Query) -> Result<Found> {
        ensure!(!q.words.trim().is_empty(), "type something to search for");
        ensure!(
            q.words.chars().count() <= 200,
            "a search can have 200 characters"
        );
        ensure!((1..=100).contains(&q.limit), "show 1 to 100 results");
        if let Some(k) = q.kind.as_deref().filter(|k| *k != "project") {
            k.parse::<Kind>()?;
        }
        // The index is only in this transaction, which is never committed.
        let tx = self.look()?;
        is_here(&tx, member)?;
        if let Some(p) = &q.project {
            need(&tx, member, p, Role::Viewer)?;
        }
        let words = all_words(&q.words);
        if words.is_empty() {
            return Ok(Found::default());
        }
        let partial = index(&tx, &Sources::new(&tx, &self.home), member, q)?;
        let from = "FROM temp.found f
             JOIN access a ON a.project = f.project AND a.person = ?1
             JOIN projects p ON p.id = f.project
             WHERE f.found MATCH ?2";
        let total = tx.query_row(&format!("SELECT count(*) {from}"), [member, &words], |r| {
            r.get(0)
        })?;
        let mut all = tx.prepare(&format!(
            "SELECT f.project, p.name, p.state = 'archived', f.item, f.kind, f.title,
                 snippet(f.found, -1, '', '', '…', 16), f.added
             {from} ORDER BY bm25(f.found, 4.0, 1.0), f.rowid LIMIT ?3 OFFSET ?4"
        ))?;
        let hits = all
            .query_map(
                params![member, words, q.limit as i64, q.skip.min(1 << 32) as i64],
                |r| {
                    Ok(Hit {
                        project: r.get(0)?,
                        project_name: r.get(1)?,
                        archived: r.get(2)?,
                        item: r.get(3)?,
                        kind: r.get(4)?,
                        title: r.get(5)?,
                        part: r.get(6)?,
                        added: r.get(7)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut suggestions = Vec::new();
        if total == 0 {
            // Shorten a mistyped word until something begins like it.
            let mut start = last_word(&q.words);
            while suggestions.is_empty() && start.chars().count() > 2 {
                start.pop();
                suggestions = beginning(&tx, &start)?;
            }
        }
        Ok(Found {
            hits,
            total,
            partial,
            suggestions,
        })
    }

    /// Words that begin like the last word typed, from what the member may see.
    pub fn suggest(&self, member: &str, start: &str) -> Result<Vec<String>> {
        ensure!(
            start.chars().count() <= 200,
            "a search can have 200 characters"
        );
        let tx = self.look()?;
        is_here(&tx, member)?;
        let start = last_word(start);
        if start.is_empty() {
            return Ok(Vec::new());
        }
        index(
            &tx,
            &Sources::new(&tx, &self.home),
            member,
            &Query::default(),
        )?;
        beginning(&tx, &start)
    }
}

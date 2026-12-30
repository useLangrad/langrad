//! A connector made by others: an MCP server the person added. What it says
//! about itself and its tools was written by somebody Langrad does not know.
//! It is kept as it was when the person added it, shown as their words, and
//! never read to decide anything.

use crate::{
    Connector, Output, Tool,
    mcp::{self, Era, Limits, Place, clean},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Most bytes of input one use may send
pub const INPUT_LIMIT: usize = 4000;

/// A tool as the server described it on the day it was added
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Kept {
    pub name: String,
    pub description: String,
    pub input: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Other {
    /// Made by Langrad, so that it cannot look like one of Langrad's own
    pub id: String,
    /// Its name on the page: the host, or the name of the program
    pub label: String,
    pub place: Place,
    pub era: Era,
    /// What the server calls itself
    pub server_name: String,
    pub added: i64,
    pub tools: Vec<Kept>,
    /// Tools of the server that Langrad left out
    pub left_out: usize,
}

/// The folder of everything Langrad keeps for one added server. A program
/// runs in it and has it as its home.
pub fn folder(home: &Path, id: &str) -> PathBuf {
    home.join("connectors").join(id)
}

/// Split what the person typed into a program and its arguments. Only spaces
/// and quotes mean something: nothing is run by a shell.
fn words(line: &str) -> Result<Vec<String>> {
    let (mut all, mut now, mut quote, mut any) = (Vec::new(), String::new(), None, false);
    for c in line.chars() {
        ensure!(
            !c.is_control(),
            "the command has a character that cannot be shown"
        );
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => now.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                any = true;
            }
            None if c == ' ' => {
                if any || !now.is_empty() {
                    all.push(std::mem::take(&mut now));
                }
                any = false;
            }
            None => now.push(c),
        }
    }
    ensure!(quote.is_none(), "a quote in the command is not closed");
    if any || !now.is_empty() {
        all.push(now);
    }
    Ok(all)
}

/// The file a program name stands for, as the started program would find it
fn whole_path(name: &str) -> Result<PathBuf> {
    let found = if name.contains('/') {
        let path = PathBuf::from(name);
        ensure!(
            path.is_absolute(),
            "give the whole path of the program, from / on"
        );
        Some(path)
    } else {
        mcp::PATH
            .split(':')
            .map(|dir| Path::new(dir).join(name))
            .find(|p| p.is_file())
    };
    let path = found
        .filter(|p| p.is_file())
        .with_context(|| format!("there is no program {} on this computer", clean(name, 100)))?;
    Ok(path.canonicalize()?)
}

/// What the person typed, as the place it means: an https address, or a
/// program with its arguments. Nothing is started or contacted.
pub fn place(typed: &str) -> Result<Place> {
    let typed = typed.trim();
    ensure!(
        !typed.is_empty(),
        "type the address of a server or the command that starts one"
    );
    ensure!(typed.len() <= 1000, "this is too long");
    if typed.contains("://") && !typed.contains(' ') {
        mcp::check_url(typed)?;
        return Ok(Place::Https {
            url: typed.to_string(),
        });
    }
    let mut all = words(typed)?;
    ensure!(!all.is_empty(), "type the command that starts the server");
    let program = whole_path(&all.remove(0))?;
    Ok(Place::Program { program, args: all })
}

/// Exactly what a yes is for. Any difference gives another approval.
pub fn subject(place: &Place) -> String {
    match place {
        Place::Https { url } => format!("contact {url}"),
        Place::Program { program, args } => {
            format!("run {}", json!([program, args]))
        }
    }
}

/// The place in the words the person sees before the yes
pub fn shown(place: &Place) -> Value {
    match place {
        Place::Https { url } => json!({"kind": "https", "host": mcp::host(url), "url": url}),
        Place::Program { program, args } => {
            json!({"kind": "program", "program": program, "args": args})
        }
    }
}

/// The name of an added server on the page
pub fn label(place: &Place) -> String {
    match place {
        Place::Https { url } => mcp::host(url),
        Place::Program { program, .. } => {
            let name = program.file_name().unwrap_or_default().to_string_lossy();
            format!("{} (a program)", clean(&name, 60))
        }
    }
}

/// Where a use goes, for the record and the card in the chat. An address is
/// named by its host only: the rest can hold a key.
pub fn to(place: &Place) -> String {
    match place {
        Place::Https { url } => mcp::host(url),
        Place::Program { program, .. } => format!("the program {}", program.display()),
    }
}

/// Whether text holds something that looks like a key or a recovery phrase.
/// The text is not repeated anywhere.
fn holds_secret(text: &str) -> bool {
    let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    learn::remove_secrets(text).1 > 0
        || text
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| hex(w.strip_prefix("0x").unwrap_or(w)))
        || text.split(['"', ':', ',']).any(|part| {
            let all: Vec<&str> = part.split_whitespace().collect();
            [12, 15, 18, 21, 24].contains(&all.len())
                && all.iter().all(|w| {
                    (3..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase())
                })
        })
}

pub struct Outer<'a> {
    pub other: &'a Other,
    pub folder: PathBuf,
    pub limits: &'a Limits,
}

impl Connector for Outer<'_> {
    fn id(&self) -> &str {
        &self.other.id
    }

    fn name(&self) -> &str {
        &self.other.label
    }

    fn about(&self) -> &str {
        "Added by you. Made by others, and not checked by Langrad."
    }

    fn tools(&self) -> Vec<Tool> {
        let to = to(&self.other.place);
        self.other
            .tools
            .iter()
            .map(|t| Tool {
                name: t.name.clone(),
                description: t.description.clone(),
                input: t.input.clone(),
                sends: format!("To {to}: the name of the tool and what you type for it."),
            })
            .collect()
    }

    fn check(&self, tool: &str, input: &Value) -> Result<String> {
        let input = match input {
            Value::Null => json!({}),
            v => v.clone(),
        };
        ensure!(
            input.is_object(),
            "the input of this tool must be a JSON object, like {{\"query\": \"…\"}}"
        );
        let text = input.to_string();
        ensure!(
            text.len() <= INPUT_LIMIT,
            "the input is too long: at most {INPUT_LIMIT} bytes go to a server"
        );
        if holds_secret(&text) {
            bail!(
                "this looks like a key, a password or a recovery phrase. Nothing was sent. Never give one to a server made by others"
            );
        }
        Ok(format!(
            "{tool} at {} with {}",
            to(&self.other.place),
            clean(&text, 300)
        ))
    }

    fn call(&self, tool: &str, input: &Value) -> Result<Output> {
        let input = match input {
            Value::Null => json!({}),
            v => v.clone(),
        };
        let to = to(&self.other.place);
        let answer = mcp::call(
            &self.other.place,
            self.other.era,
            &self.folder,
            self.limits,
            tool,
            &input,
        )
        .with_context(|| format!("the tool {tool} of {to} gave no usable answer"))?;
        let (text, removed) = learn::remove_secrets(&answer.text);
        let mut sent = vec![format!(
            "To {to}: the tool name {tool} and this input: {}",
            clean(&input.to_string(), 300)
        )];
        if answer.refused > 0 {
            sent.push(format!(
                "The server asked Langrad for something {} times. Langrad refused each time.",
                answer.refused
            ));
        }
        Ok(Output {
            text,
            sent,
            removed,
        })
    }
}

//! Reads names and text files of the one folder the person chose. The checks
//! that keep it inside that folder are those of `workspace`.

use crate::{Connector, Output, Tool, text::one_line};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use workspace::{check_path, folder_in_folder, looks_secret, read_in_folder_limited};

/// Largest file that is opened at all
pub const READ_LIMIT: u64 = 1 << 20;
/// Most names in one list
pub const MOST_NAMES: usize = 200;

/// The chosen folder, and which folder on the disk that was. A folder that
/// was moved away and replaced by another one with the same name is not it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Chosen {
    pub path: PathBuf,
    device: u64,
    number: u64,
}

#[cfg(unix)]
fn identity(path: &Path) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let about = fs::symlink_metadata(path)?;
    Ok((about.dev(), about.ino()))
}

#[cfg(not(unix))]
fn identity(path: &Path) -> Result<(u64, u64)> {
    fs::symlink_metadata(path)?;
    Ok((0, 0))
}

impl Chosen {
    /// `path` must be a real folder that may be allowed.
    pub fn new(home: &Path, path: &Path) -> Result<Self> {
        let path = workspace::allowed_folder(home, path)?;
        let (device, number) = identity(&path)?;
        Ok(Self {
            path,
            device,
            number,
        })
    }

    fn still_there(&self) -> Result<()> {
        let now = identity(&self.path)
            .ok()
            .filter(|_| self.path.canonicalize().is_ok_and(|p| p == self.path));
        ensure!(
            now == Some((self.device, self.number)),
            "{} is not the folder you chose any more: it was moved, removed or replaced. Choose the folder again",
            self.path.display()
        );
        Ok(())
    }
}

pub struct Folder<'a> {
    pub chosen: Option<&'a Chosen>,
}

fn secret(name: &str) -> Result<()> {
    ensure!(
        !looks_secret(name),
        "{} looks like a place for passwords or keys; Langrad does not read such files",
        one_line(name)
    );
    Ok(())
}

/// The name of a file or folder inside the chosen folder, as the person gave
/// it. Empty means the folder itself, where that is allowed.
fn inner(input: &Value, field: &str, may_be_empty: bool) -> Result<String> {
    let name = match &input[field] {
        // `notes/` is the folder `notes`. A lone `/` is not the chosen folder.
        Value::String(s) => {
            let s = s.trim();
            let cut = s.strip_suffix('/').filter(|rest| !rest.is_empty());
            cut.unwrap_or(s).to_string()
        }
        Value::Null => String::new(),
        _ => bail!("{field} must be text"),
    };
    if name.is_empty() {
        ensure!(may_be_empty, "give the name of a file in the folder");
        return Ok(name);
    }
    check_path(&name)?;
    secret(&name)?;
    Ok(name)
}

impl Folder<'_> {
    fn chosen(&self) -> Result<&Chosen> {
        self.chosen.context("choose the folder first")
    }

    fn list(&self, name: &str) -> Result<String> {
        let chosen = self.chosen()?;
        chosen.still_there()?;
        let shown = if name.is_empty() { "." } else { name };
        let folder = folder_in_folder(&chosen.path, name)?
            .with_context(|| format!("there is no folder {shown} in the chosen folder"))?;
        let mut names = Vec::new();
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(String::from) else {
                continue;
            };
            // Not through `entry.metadata`, which would follow a link.
            let about = fs::symlink_metadata(entry.path())?;
            let line = if about.file_type().is_symlink() {
                format!(
                    "{} (a link: Langrad does not follow links)",
                    one_line(&name)
                )
            } else if looks_secret(&name) {
                format!(
                    "{} (not read: the name looks like passwords or keys)",
                    one_line(&name)
                )
            } else if about.is_dir() {
                format!("{}/ (folder)", one_line(&name))
            } else if about.is_file() {
                format!("{} ({} bytes)", one_line(&name), about.len())
            } else {
                format!("{} (not a normal file)", one_line(&name))
            };
            names.push((name, line));
            ensure!(
                names.len() <= 10_000,
                "{shown} holds more than 10000 names, which is too many to list"
            );
        }
        // Something else may have been put there since the way was checked.
        ensure!(
            folder.canonicalize()?.starts_with(&chosen.path),
            "{shown} is outside the folder"
        );
        names.sort();
        let mut out = format!("Names in {shown}:\n");
        if names.is_empty() {
            out.push_str("(nothing is in this folder)\n");
        }
        for (_, line) in names.iter().take(MOST_NAMES) {
            out.push_str(line);
            out.push('\n');
        }
        if names.len() > MOST_NAMES {
            out.push_str(&format!(
                "(the first {MOST_NAMES} of {} names are shown)\n",
                names.len()
            ));
        }
        Ok(out)
    }

    fn read(&self, name: &str) -> Result<(String, usize)> {
        let chosen = self.chosen()?;
        chosen.still_there()?;
        let bytes = read_in_folder_limited(&chosen.path, name, READ_LIMIT)?
            .with_context(|| format!("there is no file {name} in the chosen folder"))?;
        let text = String::from_utf8(bytes)
            .ok()
            .filter(|t| !t.contains('\0'))
            .with_context(|| {
                format!("{name} is not a text file; this connector reads plain text only")
            })?;
        Ok(learn::remove_secrets(&text))
    }
}

pub fn tools() -> Vec<Tool> {
    let nothing = "Nothing leaves this computer.";
    vec![
        Tool {
            name: "list".into(),
            description: "List the names of the files and folders in the chosen folder, or in a folder inside it.".into(),
            input: json!({"type": "object", "properties": {"folder": {"type": "string",
                "description": "A folder inside the chosen folder, for example notes/2026. Empty for the chosen folder itself."}}}),
            sends: nothing.into(),
        },
        Tool {
            name: "read".into(),
            description: format!(
                "Read one text file of the chosen folder, up to {} MB. Files whose names look like passwords or keys are not read.",
                READ_LIMIT >> 20
            ),
            input: json!({"type": "object", "required": ["file"], "properties": {"file": {"type": "string",
                "description": "The name of the file inside the chosen folder, for example notes/plan.txt"}}}),
            sends: nothing.into(),
        },
    ]
}

impl Connector for Folder<'_> {
    fn id(&self) -> &'static str {
        "folder"
    }

    fn name(&self) -> &'static str {
        "Folder"
    }

    fn about(&self) -> &'static str {
        "Reads names and text files of one folder you choose. It never reads outside that folder, never follows links, and never changes a file."
    }

    fn tools(&self) -> Vec<Tool> {
        tools()
    }

    fn check(&self, tool: &str, input: &Value) -> Result<String> {
        self.chosen()?;
        match tool {
            "list" => Ok(match inner(input, "folder", true)?.as_str() {
                "" => ".".to_string(),
                name => name.to_string(),
            }),
            "read" => inner(input, "file", false),
            _ => bail!("the connector Folder has no tool {}", one_line(tool)),
        }
    }

    fn call(&self, tool: &str, input: &Value) -> Result<Output> {
        let (text, removed) = match tool {
            "list" => (self.list(&inner(input, "folder", true)?)?, 0),
            "read" => self.read(&inner(input, "file", false)?)?,
            _ => bail!("the connector Folder has no tool {}", one_line(tool)),
        };
        Ok(Output {
            text,
            sent: Vec::new(),
            removed,
        })
    }
}

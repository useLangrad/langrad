//! Commands for the encrypted backup in a folder that the person chooses.

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde_json::json;
use std::{
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    process::Command,
};
use vault::{History, REMOVAL_NOTE, Secret, Snapshot, Vault};
use zeroize::Zeroizing;

#[derive(Subcommand)]
pub enum Backup {
    /// Set up an encrypted backup in a folder, such as one that a cloud
    /// service syncs or a USB disk. Asks for a new passphrase.
    Setup {
        folder: PathBuf,
        /// Name of this computer in the backup
        #[arg(long)]
        name: String,
    },
    /// Join a backup that another computer made
    Join {
        folder: PathBuf,
        #[arg(long)]
        name: String,
        /// Use the recovery code instead of the passphrase
        #[arg(long)]
        recovery: bool,
    },
    /// Save a snapshot now
    Now,
    /// Save a snapshot by itself while the window of Langrad is open
    Every {
        /// Hours between two snapshots, such as 24, or off
        #[arg(value_parser = hours)]
        hours: Hours,
    },
    /// Show the snapshots
    List,
    /// Read a snapshot in full, to see that it is whole
    Check { id: String },
    /// Restore a snapshot into a new folder. What is here now is not changed.
    Restore {
        id: String,
        /// Must not exist
        #[arg(long)]
        to: PathBuf,
        /// Also if snapshots are missing, so that the folder may be outdated
        #[arg(long)]
        accept_older: bool,
    },
    /// Two computers changed things at the same time: go on with your own
    /// state, after you looked at this other version
    Settle { id: String },
    /// Delete a snapshot from the backup
    Delete { id: String },
    /// Show the computers that use the backup
    Computers,
    /// Remove a lost or old computer. Asks for a new passphrase.
    RemoveComputer {
        id: String,
        #[arg(long)]
        recovery: bool,
    },
    /// Change the passphrase
    Passphrase {
        #[arg(long)]
        recovery: bool,
    },
    /// Stop using the backup here. The folder is not changed.
    Leave,
}

/// None is off.
#[derive(Clone, Copy)]
pub struct Hours(Option<u32>);

fn hours(s: &str) -> Result<Hours, String> {
    match s {
        "off" => Ok(Hours(None)),
        s => s
            .parse()
            .map(|h| Hours(Some(h)))
            .map_err(|_| "give a number of hours, or off".into()),
    }
}

/// Called every minute while the window is open. Returns what to tell.
pub fn tick(home: &Path) -> Result<Option<String>> {
    if !Vault::is_set_up(home)? {
        return Ok(None);
    }
    Vault::open(home)?.tick(learn::now()?)
}

/// Read a line from the keyboard without showing it, or from a pipe. Never
/// from the command, where other programs could see it.
fn hidden(question: &str) -> Result<Zeroizing<String>> {
    let keyboard = std::io::stdin().is_terminal();
    let echo = |on: &str| {
        if keyboard {
            let _ = Command::new("stty").arg(on).status();
        }
    };
    eprint!("{question}: ");
    std::io::stderr().flush()?;
    echo("-echo");
    let mut line = Zeroizing::new(String::new());
    let read = std::io::stdin().lock().read_line(&mut line);
    echo("echo");
    eprintln!();
    read?;
    let line = Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_string());
    ensure!(!line.is_empty(), "nothing was typed");
    Ok(line)
}

fn new_passphrase() -> Result<Zeroizing<String>> {
    let first = hidden("new passphrase")?;
    ensure!(
        *first == *hidden("the same again")?,
        "the two are not the same"
    );
    Ok(first)
}

fn now_secret(recovery: bool) -> Result<Zeroizing<String>> {
    hidden(if recovery {
        "recovery code"
    } else {
        "passphrase of the backup"
    })
}

fn secret(text: &str, recovery: bool) -> Secret<'_> {
    if recovery {
        Secret::Recovery(text)
    } else {
        Secret::Passphrase(text)
    }
}

fn line(s: &Snapshot) -> String {
    format!(
        "{}\t{}\t{}\t{} files, {} KB",
        s.id,
        office::date::shown(s.info.time),
        crate::chatting::clean(&s.device_name),
        s.info.files,
        s.info.bytes.div_ceil(1000)
    )
}

fn show(h: &History) {
    for s in &h.snapshots {
        println!("{}", line(s));
    }
    if h.snapshots.is_empty() {
        println!("no snapshots yet; make one with `langrad backup now`");
    }
    if h.is_conflict() {
        println!(
            "\nTwo computers changed things at the same time. Both versions are kept: {}.\n\
             Restore each into its own folder and look, then `langrad backup settle ID`.",
            h.newest.join(", ")
        );
    }
    if !h.missing.is_empty() {
        println!(
            "\nMissing: {}. The folder may still be syncing, or be an older copy.",
            h.missing.join(", ")
        );
    }
    for (file, why) in &h.refused {
        println!("\nNot accepted: {}: {why}", crate::chatting::clean(file));
    }
}

fn recovery_code(code: &str, as_json: bool) {
    if as_json {
        println!("{}", json!({"recovery_code": code}));
    } else {
        println!("{code}");
        eprintln!(
            "This is your recovery code, shown only now. Write it down and keep it away from\n\
             this computer. Without it and without the passphrase nobody can open the backup."
        );
    }
}

pub fn run(home: &Path, c: Backup, as_json: bool) -> Result<()> {
    let now = learn::now()?;
    let vault = || Vault::open(home).context("first: langrad backup setup FOLDER --name NAME");
    let done = |text: &str| {
        if as_json {
            println!("{}", json!({"done": true}));
        } else {
            println!("{text}");
        }
    };
    match c {
        Backup::Setup { folder, name } => {
            let phrase = new_passphrase()?;
            let code = vault::create(home, &folder, &phrase, &name, now)?;
            recovery_code(&code, as_json);
        }
        Backup::Join {
            folder,
            name,
            recovery,
        } => {
            let typed = now_secret(recovery)?;
            let v = vault::enrol(home, &folder, &secret(&typed, recovery), &name, now)?;
            let h = v.history()?;
            if as_json {
                println!("{}", serde_json::to_string(&h)?);
            } else {
                show(&h);
            }
        }
        Backup::Now => {
            let s = vault()?.snapshot(now)?;
            if as_json {
                println!("{}", serde_json::to_string(&s)?);
            } else {
                println!("{}", line(&s));
                for skipped in &s.info.skipped {
                    println!("left out: {skipped}");
                }
            }
        }
        Backup::Every { hours: Hours(h) } => {
            vault()?.set_timer(h, now)?;
            done(&match h {
                Some(h) => format!(
                    "a snapshot is saved every {h} hours while the window of Langrad is open, if something changed"
                ),
                None => "snapshots are made only when you ask".into(),
            });
        }
        Backup::List => {
            let v = vault()?;
            // First, because the folder may be the reason of the failure.
            if let Some(t) = v.timer()? {
                eprintln!("by itself every {} hours", t.hours);
                if let Some(why) = t.error {
                    eprintln!("the last one failed: {why}");
                }
            }
            let h = v.history()?;
            if as_json {
                println!("{}", serde_json::to_string(&h)?);
            } else {
                show(&h);
            }
        }
        Backup::Check { id } => {
            let s = vault()?.check(&id)?;
            if as_json {
                println!("{}", serde_json::to_string(&s)?);
            } else {
                println!("whole: {}", line(&s));
            }
        }
        Backup::Restore {
            id,
            to,
            accept_older,
        } => {
            let r = vault()?.restore(&id, &to, accept_older)?;
            if as_json {
                println!("{}", serde_json::to_string(&r)?);
            } else {
                println!(
                    "restored {} files into {}. To use them: LANGRAD_HOME={} langrad …",
                    r.files.len(),
                    r.folder.display(),
                    r.folder.display()
                );
            }
        }
        Backup::Settle { id } => {
            vault()?.settle(&id)?;
            done("settled; the next snapshot continues both versions");
        }
        Backup::Delete { id } => {
            vault()?.delete(&id)?;
            done("deleted");
        }
        Backup::Computers => {
            let v = vault()?;
            let all = v.devices()?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
                return Ok(());
            }
            let here = v.device()?;
            for d in all {
                let note = match d.removed {
                    Some(_) => " (removed)",
                    None if d.id == here => " (this one)",
                    None => "",
                };
                println!("{}\t{}{note}", d.id, crate::chatting::clean(&d.name));
            }
        }
        Backup::RemoveComputer { id, recovery } => {
            let mut v = vault()?;
            eprintln!("{REMOVAL_NOTE}\n");
            let old = now_secret(recovery)?;
            let new = new_passphrase()?;
            let code = v.remove_device(&secret(&old, recovery), &id, &new, now)?;
            recovery_code(&code, as_json);
        }
        Backup::Passphrase { recovery } => {
            let mut v = vault()?;
            let old = now_secret(recovery)?;
            let new = new_passphrase()?;
            let code = v.change_passphrase(&secret(&old, recovery), &new)?;
            recovery_code(&code, as_json);
        }
        Backup::Leave => {
            vault()?.leave()?;
            done("this computer no longer uses the backup; the folder was not changed");
        }
    }
    Ok(())
}

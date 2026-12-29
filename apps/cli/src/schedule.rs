//! Starts the overnight run by itself, using the scheduler built into macOS.

use crate::workers;
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Subcommand)]
pub enum Nights {
    /// Let a worker learn every night. It still waits for the charger and an
    /// idle computer, and does nothing without new corrections.
    On {
        worker: String,
        /// Earliest time to start, such as 01:30
        #[arg(long, default_value = "01:00", value_parser = clock)]
        at: (u8, u8),
    },
    /// Stop the nightly learning of a worker
    Off { worker: String },
    /// Show which workers learn at night
    List,
}

fn clock(s: &str) -> Result<(u8, u8), String> {
    let wrong = || "give a time such as 01:30".to_string();
    let (h, m) = s.split_once(':').ok_or_else(wrong)?;
    let (h, m) = (
        h.parse().map_err(|_| wrong())?,
        m.parse().map_err(|_| wrong())?,
    );
    if h < 24 && m < 60 {
        Ok((h, m))
    } else {
        Err(wrong())
    }
}

const PREFIX: &str = "langrad.night.";

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn plist(program: &str, home: &str, path: &str, worker: &str, at: (u8, u8)) -> String {
    let text = |s: &str| format!("<string>{}</string>", escape(s));
    let log = text(&format!("{home}/workers/{worker}/night.log"));
    let arguments: String = [program, "night", worker, "--only-if-new"]
        .map(text)
        .concat();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key>{}\n\
         <key>ProgramArguments</key><array>{arguments}</array>\n\
         <key>EnvironmentVariables</key><dict><key>LANGRAD_HOME</key>{}<key>PATH</key>{}</dict>\n\
         <key>StartCalendarInterval</key><dict><key>Hour</key><integer>{}</integer><key>Minute</key><integer>{}</integer></dict>\n\
         <key>StandardOutPath</key>{log}\n<key>StandardErrorPath</key>{log}\n\
         <key>Nice</key><integer>10</integer>\n\
         </dict></plist>\n",
        text(&format!("{PREFIX}{worker}")),
        text(home),
        text(path),
        at.0,
        at.1
    )
}

fn folder() -> Result<PathBuf> {
    Ok(std::env::home_dir()
        .context("no home folder found")?
        .join("Library/LaunchAgents"))
}

fn launchctl(args: &[&str]) -> Result<bool> {
    let out = Command::new("/bin/launchctl")
        .args(args)
        .output()
        .context("this needs the scheduler of macOS")?;
    Ok(out.status.success())
}

fn user() -> Result<String> {
    let out = Command::new("/usr/bin/id").arg("-u").output()?;
    Ok(format!("gui/{}", String::from_utf8(out.stdout)?.trim()))
}

pub fn run(home: &Path, command: Nights, as_json: bool) -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        "this needs the scheduler of macOS; elsewhere, start `langrad night` yourself"
    );
    let folder = folder()?;
    let file = |worker: &str| folder.join(format!("{PREFIX}{worker}.plist"));
    let domain = user()?;
    match command {
        Nights::On { worker, at } => {
            workers::active(home, &worker)?;
            let home = std::path::absolute(home)?;
            fs::create_dir_all(home.join("workers").join(&worker))?;
            fs::create_dir_all(&folder)?;
            // Still there after updates
            let program = update::launch::lasting_command();
            let path = std::env::var("PATH").unwrap_or_default();
            let text = plist(
                program.to_str().context("path is not UTF-8")?,
                home.to_str().context("path is not UTF-8")?,
                &path,
                &worker,
                at,
            );
            let label = format!("{domain}/{PREFIX}{worker}");
            launchctl(&["bootout", &label])?;
            fs::write(file(&worker), text)?;
            let target = file(&worker);
            let target = target.to_str().context("path is not UTF-8")?;
            if !launchctl(&["bootstrap", &domain, target])? {
                fs::remove_file(target)?;
                anyhow::bail!("macOS refused to schedule the nightly run");
            }
            if as_json {
                println!(
                    "{}",
                    json!({"worker": worker, "at": format!("{:02}:{:02}", at.0, at.1)})
                );
            } else {
                println!("{worker} will learn at night, from {:02}:{:02}", at.0, at.1);
                println!("It waits until the charger is connected and nobody uses the computer.");
                println!("  morning report   langrad report {worker}");
                println!("  switch it off    langrad nights off {worker}");
            }
        }
        Nights::Off { worker } => {
            let target = file(&worker);
            ensure!(target.exists(), "{worker} does not learn at night");
            launchctl(&["bootout", &format!("{domain}/{PREFIX}{worker}")])?;
            fs::remove_file(target)?;
            if as_json {
                println!("{}", json!({"worker": worker, "at": null}));
            } else {
                println!("{worker} no longer learns at night");
            }
        }
        Nights::List => {
            let mut names = Vec::new();
            for e in fs::read_dir(&folder).into_iter().flatten() {
                let name = e?.file_name().to_string_lossy().into_owned();
                let worker = name
                    .strip_prefix(PREFIX)
                    .and_then(|n| n.strip_suffix(".plist"));
                names.extend(worker.map(str::to_string));
            }
            names.sort();
            if as_json {
                println!("{}", json!(names));
            } else if names.is_empty() {
                println!("no worker learns at night");
            } else {
                println!("{}", names.join("\n"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_checked() {
        assert_eq!(clock("01:30"), Ok((1, 30)));
        for bad in ["24:00", "1", "aa:10", "10:60", "-1:00"] {
            assert!(clock(bad).is_err(), "{bad}");
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_accepts_the_schedule() {
        let file = std::env::temp_dir().join(format!("langrad-{}.plist", std::process::id()));
        let odd = "/Us<ers/a & b/langrad";
        fs::write(&file, plist(odd, "/h", "/bin", "dev", (1, 30))).unwrap();
        let read = |key: &str| {
            let out = Command::new("/usr/bin/plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&file)
                .output()
                .unwrap();
            assert!(out.status.success(), "{key}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        assert_eq!(read("ProgramArguments.0"), odd);
        assert_eq!(read("ProgramArguments.3"), "--only-if-new");
        assert_eq!(read("StartCalendarInterval.Minute"), "30");
        assert_eq!(read("Label"), "langrad.night.dev");
        fs::remove_file(&file).unwrap();
    }
}

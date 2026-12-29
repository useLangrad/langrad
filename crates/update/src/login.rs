//! Starting Langrad when the user logs in. Off unless the user switches it on.

use anyhow::{Context, Result, bail, ensure};
#[cfg(not(windows))]
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(any(not(windows), test))]
const MAC: &str = "sh.accuard.langrad.login.plist";
#[cfg(any(not(windows), test))]
const LINUX: &str = "langrad.desktop";
#[cfg(windows)]
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// The folder in which this system looks for programs to start at login.
/// Windows has a list in the registry instead, so there it is not used.
pub fn folder() -> Result<PathBuf> {
    let home = std::env::home_dir().context("no home folder found")?;
    Ok(if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
            .join("autostart")
    })
}

#[cfg(any(not(windows), test))]
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(any(not(windows), test))]
fn plist(program: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>sh.accuard.langrad.login</string>\n\
         <key>ProgramArguments</key><array><string>{}</string><string>{}</string></array>\n\
         <key>RunAtLoad</key><true/>\n\
         <key>LimitLoadToSessionType</key><string>Aqua</string>\n\
         </dict></plist>\n",
        xml(program),
        crate::launch::HIDDEN
    )
}

/// Inside the quotes of `Exec`, some characters need a backslash, and in a
/// desktop entry every backslash is written twice.
#[cfg(any(not(windows), test))]
fn desktop_entry(program: &str) -> String {
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=Langrad\nExec=\"{quoted}\" {}\n",
        crate::launch::HIDDEN
    )
}

#[cfg(any(not(windows), test))]
fn entry(folder: &Path, program: &str) -> (PathBuf, String) {
    if cfg!(target_os = "macos") {
        (folder.join(MAC), plist(program))
    } else {
        (folder.join(LINUX), desktop_entry(program))
    }
}

/// Why this copy of Langrad cannot be started at login.
pub fn problem(program: Option<&Path>) -> Option<&'static str> {
    let Some(program) = program else {
        return Some("this works only in the Langrad window, not in a browser");
    };
    let text = program.to_string_lossy();
    // macOS runs an app that was not moved yet from a folder that disappears.
    if text.contains("/AppTranslocation/") || text.starts_with("/Volumes/Langrad") {
        return Some("move Langrad to the Applications folder first");
    }
    if program.to_str().is_none_or(|p| p.contains(['\n', '\r'])) {
        return Some("the name of the folder of Langrad has unusual characters");
    }
    None
}

#[cfg(not(windows))]
pub fn is_on(folder: &Path, program: &Path) -> Result<bool> {
    let (file, text) = entry(folder, program.to_str().context("unusual characters")?);
    match fs::read_to_string(&file) {
        Ok(found) => Ok(found == text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("reading {}", file.display())),
    }
}

#[cfg(not(windows))]
pub fn set(folder: &Path, program: &Path, on: bool) -> Result<()> {
    if on && let Some(problem) = problem(Some(program)) {
        bail!("{problem}");
    }
    let (file, text) = entry(folder, program.to_str().context("unusual characters")?);
    if on {
        ensure!(program.is_file(), "{} is missing", program.display());
        fs::create_dir_all(folder)?;
        crate::write_private(&file, text.as_bytes())
    } else {
        crate::remove(&file)
    }
}

/// `"PROGRAM" --hidden`, as the registry keeps it.
#[cfg(any(windows, test))]
fn run_line(program: &str) -> String {
    format!("\"{program}\" {}", crate::launch::HIDDEN)
}

#[cfg(windows)]
fn reg(args: &[&str]) -> Result<std::process::Output> {
    crate::no_console(std::process::Command::new("reg").args(args))
        .output()
        .context("starting reg")
}

#[cfg(windows)]
pub fn is_on(_: &Path, program: &Path) -> Result<bool> {
    let out = reg(&["query", RUN, "/v", "Langrad"])?;
    let line = run_line(program.to_str().context("unusual characters")?);
    Ok(out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&line))
}

#[cfg(windows)]
pub fn set(_: &Path, program: &Path, on: bool) -> Result<()> {
    if on && let Some(problem) = problem(Some(program)) {
        bail!("{problem}");
    }
    let line = run_line(program.to_str().context("unusual characters")?);
    if on {
        ensure!(program.is_file(), "{} is missing", program.display());
        let done = reg(&[
            "add", RUN, "/v", "Langrad", "/t", "REG_SZ", "/d", &line, "/f",
        ])?;
        ensure!(done.status.success(), "Windows did not accept the entry");
    } else if is_on(Path::new(""), program)? {
        let done = reg(&["delete", RUN, "/v", "Langrad", "/f"])?;
        ensure!(done.status.success(), "Windows did not remove the entry");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(windows))]
    fn is_off_until_switched_on() {
        let dir = std::env::temp_dir().join(format!("langrad-login-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let folder = dir.join("not made yet");
        fs::create_dir_all(dir.join("a & <b>")).unwrap();
        let program = dir.join("a & <b>/langrad-window");
        fs::write(&program, "").unwrap();
        assert!(!is_on(&folder, &program).unwrap());
        // Switching off what is not on is fine and makes nothing.
        set(&folder, &program, false).unwrap();
        assert!(!folder.exists());
        for _ in 0..2 {
            set(&folder, &program, true).unwrap();
            assert!(is_on(&folder, &program).unwrap());
        }
        // An entry for another copy of Langrad is not this one.
        assert!(!is_on(&folder, &dir.join("other")).unwrap());
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("/usr/bin/plutil")
                .args(["-extract", "ProgramArguments.0", "raw", "-o", "-"])
                .arg(folder.join(MAC))
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8(out.stdout).unwrap().trim(),
                program.to_str().unwrap()
            );
        }
        for _ in 0..2 {
            set(&folder, &program, false).unwrap();
            assert!(!is_on(&folder, &program).unwrap());
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        assert!(set(&folder, &dir.join("missing"), true).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn entries_of_other_systems() {
        let text = desktop_entry("/opt/50% $x/langrad");
        assert!(
            text.contains("Exec=\"/opt/50%% \\\\$x/langrad\" --hidden\n"),
            "{text}"
        );
        let (file, text) = entry(Path::new("folder"), "/opt/langrad");
        assert!(file.starts_with("folder") && text.contains("/opt/langrad"));
        assert_eq!(run_line(r"C:\a b\l.exe"), "\"C:\\a b\\l.exe\" --hidden");
        assert!(problem(None).is_some());
        assert!(problem(Some(Path::new("/private/var/x/AppTranslocation/y"))).is_some());
        assert!(problem(Some(Path::new("/Applications/Langrad.app/x"))).is_none());
    }
}

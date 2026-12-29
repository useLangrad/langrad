//! The `langrad` program next to this one. It does the work and serves the
//! page. It ends when its input closes, so it cannot stay behind, even if this
//! program crashes.

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use update::{launch, no_console};

/// Where the page is, and the key that opens it.
#[derive(Clone)]
pub struct Page {
    /// With the key
    pub url: String,
}

impl Page {
    fn parts(&self) -> (&str, &str) {
        self.url.split_once('#').unwrap_or((&self.url, ""))
    }

    /// Whether an address belongs to this page.
    pub fn owns(&self, url: &str) -> bool {
        url.starts_with(self.parts().0)
    }

    /// Ask for one of the functions the page uses.
    pub fn call(&self, name: &str) -> Result<Value> {
        let (base, key) = self.parts();
        let mut answer = ureq::post(format!("{base}api/{name}"))
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .header("X-Langrad-Key", key)
            .send("{}")
            .map_err(|e| anyhow!("Langrad did not answer: {e}"))?;
        Ok(serde_json::from_str(&answer.body_mut().read_to_string()?)?)
    }
}

pub struct Engine {
    child: Child,
    input: Option<ChildStdin>,
}

/// What it writes: first the address, then one message in each line.
pub struct Output {
    lines: BufReader<ChildStdout>,
    errors: Arc<Mutex<VecDeque<String>>>,
}

const LONGEST: u64 = 1 << 20;

impl Output {
    fn line(&mut self) -> Option<String> {
        let mut line = Vec::new();
        let n = (&mut self.lines)
            .take(LONGEST)
            .read_until(b'\n', &mut line)
            .ok()?;
        (n > 0).then(|| String::from_utf8_lossy(&line).into_owned())
    }

    /// The next message, or None when the program has ended.
    pub fn message(&mut self) -> Option<Value> {
        loop {
            // Other lines are for people who use a terminal.
            if let Ok(v @ Value::Object(_)) = serde_json::from_str(&self.line()?) {
                return Some(v);
            }
        }
    }

    /// What it complained about last.
    pub fn complaint(&self) -> String {
        // The last lines can still be on their way.
        std::thread::sleep(Duration::from_millis(200));
        let errors = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        let all: Vec<&str> = errors.iter().map(String::as_str).collect();
        all.join("\n")
    }
}

/// Start it. The address follows with `Output::page`.
pub fn start(home: &Path) -> Result<(Engine, Output)> {
    let program = launch::engine_program(launch::program());
    let mut command = Command::new(&program);
    command
        .args(["app", "--no-open", "--until-closed", "--port", "0"])
        .env("LANGRAD_HOME", home)
        .env("LANGRAD_START", launch::lasting_program())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = no_console(&mut command)
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    let input = child.stdin.take();
    let lines = BufReader::new(child.stdout.take().context("no output")?);
    let from = BufReader::new(child.stderr.take().context("no output")?);
    let errors = Arc::new(Mutex::new(VecDeque::new()));
    let keep = errors.clone();
    std::thread::spawn(move || {
        for line in from.split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line).into_owned();
            eprintln!("{line}");
            let mut keep = keep.lock().unwrap_or_else(|e| e.into_inner());
            keep.push_back(line.chars().take(500).collect());
            if keep.len() > 8 {
                keep.pop_front();
            }
        }
    });
    Ok((Engine { child, input }, Output { lines, errors }))
}

impl Output {
    pub fn page(&mut self) -> Option<Page> {
        let line = self.line()?;
        let url = launch::address(&line)?.to_string();
        Some(Page { url })
    }
}

impl Engine {
    /// Closing its input asks it to end, and to clean up first.
    pub fn end(&mut self) {
        drop(self.input.take());
        let end = Instant::now() + Duration::from_secs(10);
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() > end {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Run a short command such as `stop`, and return what went wrong.
pub fn command(home: &Path, name: &str) -> Result<()> {
    let program = launch::engine_program(launch::program());
    let mut command = Command::new(&program);
    command
        .arg(name)
        .env("LANGRAD_HOME", home)
        .stdin(Stdio::null());
    let out = no_console(&mut command)
        .output()
        .with_context(|| format!("starting {}", program.display()))?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(anyhow!("{}", said.trim().trim_start_matches("error: ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_page_belongs_to_it() {
        let page = Page {
            url: "http://127.0.0.1:5000/#key".into(),
        };
        assert_eq!(page.parts(), ("http://127.0.0.1:5000/", "key"));
        assert!(page.owns("http://127.0.0.1:5000/#key"));
        for other in [
            "http://127.0.0.1:50001/",
            "http://127.0.0.1:5000.evil.example/",
            "https://example.com/http://127.0.0.1:5000/",
        ] {
            assert!(!page.owns(other), "{other}");
        }
    }
}

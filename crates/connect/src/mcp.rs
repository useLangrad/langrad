//! Speaks to an MCP server made by others: a program on this computer, over
//! its input and output, or a server at an https address. Revision 2026-07-28
//! of the protocol, which has no handshake, and the one before it,
//! 2025-11-25, which begins with `initialize`.
//!
//! A server is not trusted. It gets nothing from Langrad but the name of a
//! tool and the input the person typed. What it asks for is refused: no
//! model, no folders, no questions to the person. What it sends is limited in
//! size and in time, and a program is stopped after every use.

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Mutex,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    time::{Duration, Instant},
};

/// The revision without a handshake
pub const MODERN: &str = "2026-07-28";
/// Revisions that begin with `initialize`. For the few messages used here
/// the older one is the same.
pub const LEGACY: [&str; 2] = ["2025-11-25", "2025-06-18"];

/// Where a started program finds its commands. Nothing else of the
/// environment of Langrad reaches it.
pub const PATH: &str = "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// How long a server may take and how much it may send
#[derive(Clone, Debug)]
pub struct Limits {
    /// For the first answer of a program that was just started
    pub start: Duration,
    /// For every answer after that
    pub request: Duration,
    /// For the question which revision a program speaks
    pub probe: Duration,
    /// Bytes of one message
    pub message: usize,
    /// Bytes of everything a server sends during one use
    pub total: usize,
    /// Tools of one server
    pub tools: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(60),
            request: Duration::from_secs(30),
            probe: Duration::from_secs(5),
            message: 1 << 20,
            total: 8 << 20,
            tools: 50,
        }
    }
}

/// What is run or contacted
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// A program on this computer, with its arguments
    Program {
        program: PathBuf,
        args: Vec<String>,
    },
    Https {
        url: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Era {
    Modern,
    Legacy,
}

/// A tool as the server describes it. All of it is the server's own words.
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub name: String,
    pub description: String,
    pub input: Value,
}

/// What a server said about itself when it was added
#[derive(Debug)]
pub struct Found {
    pub era: Era,
    pub name: String,
    pub tools: Vec<Offered>,
    /// Tools that were left out: an unusable name, or more than the limit
    pub left_out: usize,
}

/// The server did not answer in time.
#[derive(Debug)]
struct Quiet;

impl std::fmt::Display for Quiet {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "it did not answer in time")
    }
}

impl std::error::Error for Quiet {}

/// An https server answered with an error status.
#[derive(Debug)]
struct Status(u16, Option<Value>);

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "it answered with the error {}", self.0)
    }
}

impl std::error::Error for Status {}

/// One line without control characters, invisible characters or `<`, at most
/// `most` characters
pub fn clean(s: &str, most: usize) -> String {
    let all: String = crate::text::harmless(s)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let all = all.trim();
    match all.char_indices().nth(most) {
        Some((i, _)) => format!("{}…", &all[..i]),
        None => all.to_string(),
    }
}

// ---- a program on this computer

/// Process groups of the programs that are running now
static RUNNING: Mutex<Vec<(PathBuf, u32)>> = Mutex::new(Vec::new());

fn running() -> std::sync::MutexGuard<'static, Vec<(PathBuf, u32)>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(unix)]
fn kill_group(id: u32) {
    // The program and everything it started.
    if let Ok(id) = i32::try_from(id) {
        unsafe { libc::kill(-id, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn kill_group(_: u32) {}

/// Stop every program of a connector that is still running. Call before
/// Langrad ends.
pub fn stop_all() {
    for (_, id) in running().drain(..) {
        kill_group(id);
    }
}

/// Stop the programs that run in this folder.
pub fn stop(folder: &Path) {
    running().retain(|(f, id)| {
        if f == folder {
            kill_group(*id);
        }
        f != folder
    });
}

/// How many programs are running in this folder now
pub fn running_now_in(folder: &Path) -> usize {
    running().iter().filter(|(f, _)| f == folder).count()
}

/// A small watcher beside a started program: it stops the program when
/// Langrad is gone, however Langrad ended. The program is in a group of its
/// own, so the terminal does not stop it together with Langrad.
#[cfg(unix)]
fn guard(group: u32) -> Option<Child> {
    let watch =
        "while /bin/kill -0 \"$1\" 2>/dev/null; do /bin/sleep 1; done; /bin/kill -9 -- \"-$2\"";
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", watch, "guard"])
        .arg(std::process::id().to_string())
        .arg(group.to_string())
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn().ok()
}

#[cfg(not(unix))]
fn guard(_: u32) -> Option<Child> {
    None
}

struct Program {
    child: Child,
    guard: Option<Child>,
    to: Option<ChildStdin>,
    from: Receiver<Result<Vec<u8>, String>>,
    /// Requests of the program that were refused
    refused: usize,
}

impl Program {
    /// Start it with an empty environment, in a folder of its own.
    fn start(program: &Path, args: &[String], folder: &Path, limits: &Limits) -> Result<Self> {
        let tmp = folder.join("tmp");
        std::fs::create_dir_all(&tmp)?;
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .env("PATH", PATH)
            .env("HOME", folder)
            .env("TMPDIR", &tmp)
            .env("LANG", "en_US.UTF-8")
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .spawn()
            .with_context(|| format!("starting {}", program.display()))?;
        running().push((folder.to_path_buf(), child.id()));
        let guard = guard(child.id());
        let to = child.stdin.take();
        let out = child.stdout.take().context("no output")?;
        let (tx, from) = channel();
        let (message, total) = (limits.message, limits.total);
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            let mut read = 0;
            loop {
                let mut line = Vec::new();
                let most = message as u64 + 1;
                match (&mut out).take(most).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => read += n,
                }
                let said = if line.len() > message && !line.ends_with(b"\n") {
                    Err(format!(
                        "it sent one message of more than {} KB",
                        message >> 10
                    ))
                } else if !line.ends_with(b"\n") {
                    Err("the program ended in the middle of an answer".to_string())
                } else if read > total {
                    Err(format!("it sent more than {} KB in all", total >> 10))
                } else {
                    Ok(line)
                };
                let end = said.is_err();
                if tx.send(said).is_err() || end {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            guard,
            to,
            from,
            refused: 0,
        })
    }

    fn write(&mut self, message: &Value) -> Result<()> {
        let to = self.to.as_mut().context("the program is stopped")?;
        to.write_all(format!("{message}\n").as_bytes())
            .and_then(|()| to.flush())
            .map_err(|_| anyhow!("the program ended before it answered"))
    }

    fn ask(&mut self, message: &Value, wait: Duration) -> Result<Value> {
        self.write(message)?;
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let line = match self.from.recv_timeout(left) {
                Ok(Ok(line)) => line,
                Ok(Err(why)) => bail!("{why}"),
                Err(RecvTimeoutError::Timeout) => return Err(Quiet.into()),
                Err(RecvTimeoutError::Disconnected) => {
                    bail!("the program ended before it answered")
                }
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let v: Value = serde_json::from_slice(&line)
                .map_err(|_| anyhow!("it sent something that is not a message"))?;
            match (v.get("method").and_then(Value::as_str), v.get("id")) {
                // The program asks Langrad for something. Only a sign of life
                // is answered.
                (Some("ping"), Some(id)) => {
                    self.write(&json!({"jsonrpc": "2.0", "id": id, "result": {}}))?;
                }
                (Some(_), Some(id)) => {
                    self.refused += 1;
                    self.write(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601,
                        "message": "Langrad gives a server nothing: no model, no folders and no questions to the person"}}))?;
                }
                (Some(_), None) => {}
                (None, Some(id)) if *id == message["id"] => return Ok(v),
                _ => {}
            }
        }
    }

    fn stop(&mut self) {
        self.to = None;
        let id = self.child.id();
        kill_group(id);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(mut guard) = self.guard.take() {
            kill_group(guard.id());
            let _ = guard.kill();
            let _ = guard.wait();
        }
        running().retain(|(_, x)| *x != id);
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---- a server at an https address

struct Remote {
    agent: ureq::Agent,
    url: String,
    /// Given by a server of the older revision
    session: Option<String>,
    received: usize,
    limits: Limits,
}

/// The host of an address, and nothing that could be a key
pub fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();
    rest.rsplit('@').next().unwrap_or_default().to_string()
}

/// An address Langrad may contact: https, with a host, without a name and
/// password in it. In the tests of this crate a server on this computer may
/// be plain http.
pub fn check_url(url: &str) -> Result<()> {
    let local = cfg!(test) && url.starts_with("http://127.0.0.1:");
    ensure!(
        url.starts_with("https://") || local,
        "the address of a server must begin with https://"
    );
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    ensure!(
        !authority.is_empty()
            && !authority.contains('@')
            && url.len() <= 300
            && !url.contains(|c: char| c.is_control() || c.is_whitespace()),
        "this is not a usable address: give https://, a host and a path, without a name or password in it"
    );
    Ok(())
}

impl Remote {
    fn new(url: &str, limits: &Limits) -> Result<Self> {
        check_url(url)?;
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(limits.request))
            .max_redirects(0)
            .https_only(!cfg!(test))
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self {
            agent,
            url: url.to_string(),
            session: None,
            received: 0,
            limits: limits.clone(),
        })
    }

    /// `None` for a notification, which gets no answer.
    fn post(&mut self, message: &Value, headers: &[(&str, String)]) -> Result<Option<Value>> {
        let name = host(&self.url);
        let mut request = self
            .agent
            .post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        for (k, v) in headers {
            request = request.header(*k, v);
        }
        if let Some(s) = &self.session {
            request = request.header("Mcp-Session-Id", s);
        }
        // The address is left out of messages: it can hold a key.
        let mut answer = request
            .send(message.to_string())
            .map_err(|_| anyhow!("{name} did not answer"))?;
        let status = answer.status().as_u16();
        ensure!(
            ![401, 403].contains(&status),
            "{name} asks for a sign-in. Langrad cannot sign in to servers yet, so this one cannot be used"
        );
        ensure!(
            !(300..400).contains(&status),
            "{name} sends Langrad on to another address. Langrad does not follow; give the final address"
        );
        let header = |answer: &ureq::http::Response<ureq::Body>, name: &str| {
            let v = answer.headers().get(name)?.to_str().ok()?;
            Some(v.to_string())
        };
        if let Some(s) = header(&answer, "mcp-session-id") {
            ensure!(
                s.len() <= 200 && s.bytes().all(|b| b.is_ascii_graphic()),
                "{name} gave an unusable session"
            );
            self.session = Some(s);
        }
        let stream = header(&answer, "content-type").is_some_and(|t| t.contains("event-stream"));
        let left = self.limits.total.saturating_sub(self.received);
        let most = self.limits.message.min(left) as u64;
        let too_much = || anyhow!("{name} sent more than Langrad takes, or broke off");
        let wanted = message.get("id");
        let reader = answer.body_mut().with_config().limit(most).reader();
        let mut found = None;
        if stream && status < 400 {
            // Events until the answer to this question. Others are not used.
            let mut data = String::new();
            for line in BufReader::new(reader).lines() {
                let line = line.map_err(|_| too_much())?;
                self.received += line.len() + 1;
                if let Some(part) = line.strip_prefix("data:") {
                    data.push_str(part.trim_start());
                    data.push('\n');
                } else if line.is_empty() && !data.is_empty() {
                    let v: Value = serde_json::from_str(&data)
                        .map_err(|_| anyhow!("{name} sent something that is not a message"))?;
                    data.clear();
                    if v.get("method").is_none() && v.get("id") == wanted {
                        found = Some(v);
                        break;
                    }
                }
            }
        } else {
            let mut text = String::new();
            let mut reader = reader;
            reader.read_to_string(&mut text).map_err(|_| too_much())?;
            self.received += text.len();
            found = serde_json::from_str(&text).ok();
        }
        if status >= 400 {
            return Err(Status(status, found).into());
        }
        if wanted.is_none() {
            return Ok(None);
        }
        let v = found.with_context(|| format!("{name} gave no answer to the question"))?;
        ensure!(
            v.get("id") == wanted,
            "{name} answered another question than the one asked"
        );
        Ok(Some(v))
    }
}

// ---- the conversation

enum Wire {
    Program(Program),
    Remote(Remote),
}

struct Talk {
    wire: Wire,
    era: Era,
    /// The revision both sides speak
    version: String,
    next: u64,
    limits: Limits,
    /// A program gets longer for its first answer.
    first: bool,
}

fn about_langrad() -> Value {
    json!({"name": "Langrad", "version": env!("CARGO_PKG_VERSION")})
}

impl Talk {
    fn ask_once(&mut self, method: &str, mut params: Value, wait: Duration) -> Result<Value> {
        self.next += 1;
        if self.era == Era::Modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": self.version,
                "io.modelcontextprotocol/clientInfo": about_langrad(),
                "io.modelcontextprotocol/clientCapabilities": {},
            });
        }
        let message =
            json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        let answer = match &mut self.wire {
            Wire::Program(p) => p.ask(&message, wait)?,
            Wire::Remote(r) => {
                let mut headers = Vec::new();
                if method != "initialize" {
                    headers.push(("MCP-Protocol-Version", self.version.clone()));
                }
                if self.era == Era::Modern {
                    headers.push(("Mcp-Method", method.to_string()));
                    if let Some(name) = params["name"].as_str() {
                        headers.push(("Mcp-Name", name.to_string()));
                    }
                }
                r.post(&message, &headers)?.context("no answer")?
            }
        };
        if let Some(e) = answer.get("error").filter(|e| !e.is_null()) {
            return Err(Refusal(
                e["code"].as_i64().unwrap_or(0),
                clean(e["message"].as_str().unwrap_or("no reason"), 200),
                e["data"].clone(),
            )
            .into());
        }
        let result = answer.get("result").context("it gave no result")?;
        // The newest revision lets a server ask for input in its result.
        ensure!(
            result["resultType"] != "input_required",
            "the server asked Langrad for more: a model, folders or an answer from you. Langrad gives a server none of these"
        );
        Ok(result.clone())
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value> {
        let wait = match (&self.wire, self.first) {
            (Wire::Program(_), true) => self.limits.start,
            _ => self.limits.request,
        };
        let answer = self.ask_once(method, params, wait);
        self.first = false;
        answer
    }

    /// Find out which revision the server speaks, or begin as told.
    fn begin(&mut self, known: Option<Era>) -> Result<String> {
        if known != Some(Era::Legacy) {
            self.era = Era::Modern;
            self.version = MODERN.to_string();
            if known == Some(Era::Modern) {
                return Ok(String::new());
            }
            // A program of the older revision may say nothing to this.
            let wait = match &self.wire {
                Wire::Program(_) => self.limits.probe,
                Wire::Remote(_) => self.limits.request,
            };
            match self.ask_once("server/discover", json!({}), wait) {
                Ok(found) => {
                    // Where the name is differs between servers.
                    let name = found["_meta"]["io.modelcontextprotocol/serverInfo"]["name"]
                        .as_str()
                        .or(found["serverInfo"]["name"].as_str());
                    return Ok(clean(name.unwrap_or_default(), 60));
                }
                Err(e) => match e.downcast_ref::<Refusal>() {
                    // It knows the newest kind, and speaks another revision.
                    Some(Refusal(-32022, _, data)) => bail!(
                        "it speaks revisions of the protocol that Langrad does not: {}",
                        clean(&data["supported"].to_string(), 100)
                    ),
                    Some(_) => {}
                    None if e.is::<Quiet>() => {}
                    None => match e.downcast_ref::<Status>() {
                        Some(Status(_, Some(body)))
                            if [-32022, -32020]
                                .contains(&body["error"]["code"].as_i64().unwrap_or(0)) =>
                        {
                            bail!(
                                "it refused the way Langrad asked: {}",
                                clean(body["error"]["message"].as_str().unwrap_or(""), 200)
                            )
                        }
                        Some(_) => {}
                        None => return Err(e),
                    },
                },
            }
        }
        self.era = Era::Legacy;
        self.version = LEGACY[0].to_string();
        let found = self.ask(
            "initialize",
            json!({"protocolVersion": LEGACY[0], "capabilities": {}, "clientInfo": about_langrad()}),
        )?;
        let version = found["protocolVersion"].as_str().unwrap_or_default();
        ensure!(
            LEGACY.contains(&version),
            "it speaks revision {} of the protocol, which Langrad does not",
            clean(version, 20)
        );
        self.version = version.to_string();
        let told = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        match &mut self.wire {
            Wire::Program(p) => p.write(&told)?,
            Wire::Remote(r) => {
                let headers = [("MCP-Protocol-Version", self.version.clone())];
                r.post(&told, &headers)?;
            }
        }
        Ok(clean(
            found["serverInfo"]["name"].as_str().unwrap_or_default(),
            60,
        ))
    }

    fn end(self) {
        match self.wire {
            Wire::Program(mut p) => p.stop(),
            // A session of the older revision is given back.
            Wire::Remote(r) => {
                if let Some(s) = &r.session {
                    let _ = r
                        .agent
                        .delete(&r.url)
                        .header("Mcp-Session-Id", s)
                        .header("MCP-Protocol-Version", &self.version)
                        .call();
                }
            }
        }
    }
}

/// The server refused a question, with its reason in its own words.
#[derive(Debug)]
struct Refusal(i64, String, Value);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the server refused: {}", self.1)
    }
}

impl std::error::Error for Refusal {}

fn open(place: &Place, folder: &Path, limits: &Limits) -> Result<Talk> {
    let wire = match place {
        Place::Program { program, args } => {
            Wire::Program(Program::start(program, args, folder, limits)?)
        }
        Place::Https { url } => Wire::Remote(Remote::new(url, limits)?),
    };
    Ok(Talk {
        wire,
        era: Era::Modern,
        version: MODERN.to_string(),
        next: 0,
        limits: limits.clone(),
        first: true,
    })
}

/// A tool name that cannot be mistaken for anything else on a page or in a
/// record: the letters the protocol recommends, and never long.
pub fn usable_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn mentions(v: &Value, key: &str) -> bool {
    match v {
        Value::Object(o) => o.iter().any(|(k, v)| k == key || mentions(v, key)),
        Value::Array(a) => a.iter().any(|v| mentions(v, key)),
        _ => false,
    }
}

/// Ask a server which tools it offers. The program is stopped afterwards.
pub fn look(place: &Place, folder: &Path, limits: &Limits) -> Result<Found> {
    let mut talk = open(place, folder, limits)?;
    let done = (|| {
        let name = talk.begin(None)?;
        let (mut tools, mut left_out, mut cursor) = (Vec::new(), 0, Value::Null);
        for _ in 0..5 {
            let params = match &cursor {
                Value::Null => json!({}),
                c => json!({ "cursor": c }),
            };
            let page = talk.ask("tools/list", params)?;
            for t in page["tools"]
                .as_array()
                .context("it gave no list of tools")?
            {
                let name = t["name"].as_str().unwrap_or_default();
                let input = t["inputSchema"].clone();
                // Mirroring inputs into headers is not done here, so a tool
                // that asks for it cannot be called correctly.
                let headers =
                    matches!(place, Place::Https { .. }) && mentions(&input, "x-mcp-header");
                let fits = usable_name(name)
                    && input.is_object()
                    && input.to_string().len() <= 16_000
                    && !headers
                    && !tools.iter().any(|o: &Offered| o.name == name);
                if !fits || tools.len() >= limits.tools {
                    left_out += 1;
                    continue;
                }
                tools.push(Offered {
                    name: name.to_string(),
                    description: clean(t["description"].as_str().unwrap_or_default(), 500),
                    input,
                });
            }
            cursor = page["nextCursor"].clone();
            if !cursor.is_string() {
                break;
            }
        }
        Ok(Found {
            era: talk.era,
            name,
            tools,
            left_out,
        })
    })();
    talk.end();
    done
}

/// What a tool gave back, with how many requests of the server were refused
pub struct Answer {
    pub text: String,
    pub refused: usize,
}

/// Call one tool once. The program is stopped afterwards.
pub fn call(
    place: &Place,
    era: Era,
    folder: &Path,
    limits: &Limits,
    tool: &str,
    input: &Value,
) -> Result<Answer> {
    let mut talk = open(place, folder, limits)?;
    let done = (|| {
        talk.begin(Some(era))?;
        let result = talk.ask("tools/call", json!({"name": tool, "arguments": input}))?;
        let mut text = String::new();
        for part in result["content"].as_array().map_or(&[][..], |a| a) {
            match part["type"].as_str() {
                Some("text") => text.push_str(part["text"].as_str().unwrap_or_default()),
                Some(kind) => text.push_str(&format!("(left out: {})", clean(kind, 20))),
                None => {}
            }
            text.push('\n');
        }
        if text.trim().is_empty() && !result["structuredContent"].is_null() {
            text = result["structuredContent"].to_string();
        }
        ensure!(
            result["isError"] != json!(true),
            "the tool answered with an error: {}",
            clean(&text, 300)
        );
        Ok(text)
    })();
    let refused = match &talk.wire {
        Wire::Program(p) => p.refused,
        Wire::Remote(_) => 0,
    };
    talk.end();
    Ok(Answer {
        text: done?,
        refused,
    })
}

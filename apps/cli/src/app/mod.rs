//! `app` shows the chat in the user's browser. The server answers only this
//! computer, and only pages that know the key made at each start.

mod coins;
mod crew;
pub mod devices;
mod documents;
mod languages;
mod market;
mod pages;
mod pictures;
pub mod projects;
mod records;
mod sharing;
pub mod system;

use crate::{
    adult::{self, Kind, Part},
    backup, chatting, coding, conditions,
    download::{Fetch, download},
    examples, gpu, media,
    mind::Question,
    night, teach, watch, workers,
};
use anyhow::{Context, Result, ensure};
use chain::{Watch, node::Network};
use clap::Args;
use code::{
    Limits, Outcome,
    change::{Change, Changes},
};
use engine::{
    Chat, Device, SamplerConfig, Tokenizer, Turn,
    store::{Manifest, Store},
};
use learn::{
    Corrections, New,
    chats::{Chats, Exchange},
    versions::Workers,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    io::{Read, Write},
    ops::ControlFlow,
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use workspace::Projects;

/// What is wrong with a folder that was not named from its beginning
const WHOLE_PATH: &str = if cfg!(windows) {
    "give the folder's whole path, starting with C:\\"
} else {
    "give the whole path of the folder, starting with /"
};

const CONTEXT: usize = 4096;
const MOST_TOKENS: usize = 1024;

#[derive(Args)]
pub struct AppArgs {
    /// Port on this computer
    #[arg(long, default_value_t = 4711)]
    port: u16,
    /// End when the program that started this one closes its input
    #[arg(long, hide = true)]
    until_closed: bool,
    /// Only print the address
    #[arg(long)]
    no_open: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

type Loaded = Option<(String, Option<PathBuf>, Chat)>;

/// Models a new user can choose from, the most capable one first.
const OFFERED: [&str; 13] = [
    include_str!("../../../../fixtures/qwen3-1.7b.json"),
    include_str!("../../../../fixtures/qwen3-0.6b.json"),
    include_str!("../../../../fixtures/qwen2.5-coder-0.5b.json"),
    include_str!("../../../../fixtures/smollm2-360m.json"),
    include_str!("../../../../fixtures/smollm2-135m.json"),
    include_str!("../../../../fixtures/langrad-tiny.json"),
    include_str!("../../../../fixtures/qwen3-1.7b-uncensored.json"),
    include_str!("../../../../fixtures/qwen3-0.6b-uncensored.json"),
    include_str!("../../../../fixtures/llama-3.2-1b-roleplay.json"),
    include_str!("../../../../fixtures/llama-3.2-1b-dominatrix.json"),
    include_str!("../../../../fixtures/whisper-small.json"),
    include_str!("../../../../fixtures/kokoro-82m.json"),
    include_str!("../../../../fixtures/sdxs-512.json"),
];

struct App {
    fetch: Fetch,
    home: PathBuf,
    device: Device,
    address: String,
    key: String,
    /// The model in memory, with what it was loaded from
    loaded: Mutex<Loaded>,
    /// The voice, kept after its first use
    speaker: Mutex<Option<::media::speak::Speaker>>,
    stop: AtomicBool,
    /// What the person put into the chat to ask about, in memory only
    documents: Mutex<documents::Shelf>,
    /// Teaching on a rented machine
    gpu: Arc<gpu::Background>,
    system: Arc<system::System>,
}

#[derive(Deserialize)]
struct Send {
    chat: Option<i64>,
    /// The project that a new chat starts in
    #[serde(default)]
    project: Option<String>,
    temporary: bool,
    who: String,
    question: String,
    again: bool,
    /// Earlier exchanges of a temporary chat, which only the page knows
    turns: Vec<Said>,
}

#[derive(Deserialize)]
struct Repair {
    who: String,
    workspace: String,
    goal: String,
}

#[derive(Deserialize)]
struct Said {
    question: String,
    answer: String,
}

/// Unpredictable enough to keep other programs and web pages out.
fn new_key() -> Result<String> {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("no source of random numbers: {e}"))?;
    Ok(Sha256::digest(seed)
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub fn run(home: &Path, a: &AppArgs) -> Result<()> {
    let server = Server::http(("127.0.0.1", a.port)).map_err(|e| {
        anyhow::anyhow!(
            "port {} is not free ({e}); choose another with --port",
            a.port
        )
    })?;
    let port = server.server_addr().to_ip().context("no address")?.port();
    // Before anything opens a database
    let system = Arc::new(system::System::open(home, a.until_closed)?);
    let app = Arc::new(App {
        system: system.clone(),
        fetch: download,
        home: home.to_path_buf(),
        device: match a.device {
            Device::Auto => system::device(home),
            chosen => chosen,
        },
        address: format!("127.0.0.1:{port}"),
        key: new_key()?,
        loaded: Mutex::new(None),
        speaker: Mutex::new(None),
        stop: AtomicBool::new(false),
        documents: Default::default(),
        gpu: Default::default(),
    });
    sharing::begin(a.device);
    let url = format!("http://{}/#{}", app.address, app.key);
    println!("Langrad is open at {url}\nPress Ctrl-C here to close it.");
    let hooks = {
        let (stop, busy, room) = (app.clone(), app.clone(), app.clone());
        system::Hooks {
            stop: Box::new(move || stop.stop.store(true, Ordering::Relaxed)),
            busy: Box::new(move || busy.loaded.try_lock().is_err()),
            make_room: Box::new(move || match room.loaded.try_lock() {
                Ok(mut loaded) => {
                    *loaded = None;
                    true
                }
                Err(_) => false,
            }),
        }
    };
    system.clone().watch(hooks);
    if a.until_closed {
        let system = system.clone();
        system::end_with_input(move || system.end());
    }
    let folder = home.to_path_buf();
    std::thread::spawn(move || {
        loop {
            if let Ok(Some(why)) = backup::tick(&folder) {
                watch::tell(&format!("The backup was not made: {why}"));
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
    crate::remote::start(
        home,
        crate::remote::Window {
            address: app.address.clone(),
            key: app.key.clone(),
        },
    );
    // Look at the watched addresses for as long as Langrad is open.
    let folder = home.to_path_buf();
    std::thread::spawn(move || {
        loop {
            // Told again on the page when the user looks there.
            if system.may_work().is_ok()
                && let Ok(done) = watch::check(&folder)
            {
                let told: Vec<_> = done.into_iter().flat_map(|c| c.told).collect();
                watch::notify(&told);
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
    if !a.no_open {
        let _ = open_page(home, &url);
    }
    for request in server.incoming_requests() {
        let app = app.clone();
        std::thread::spawn(move || app.serve(request));
    }
    Ok(())
}

/// Open the user's browser. The address holds the key, and every user of this
/// computer can see the arguments of programs, so it goes through a pipe or a
/// file in Langrad's private folder.
pub fn open_page(home: &Path, url: &str) -> Result<()> {
    if !cfg!(target_os = "macos") {
        let file = home.join("open.html");
        let text = format!("<!doctype html><meta http-equiv=\"refresh\" content=\"0;url={url}\">");
        crate::corrections::private_file(&file, true)?.write_all(text.as_bytes())?;
        let mut opener = if cfg!(windows) {
            Command::new("explorer")
        } else {
            Command::new("xdg-open")
        };
        opener
            .arg(&file)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        opener.status()?;
        return Ok(());
    }
    let mut script = Command::new("/usr/bin/osascript")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let mut to = script.stdin.take().context("no input")?;
    to.write_all(format!("open location \"{url}\"\n").as_bytes())?;
    drop(to);
    script.wait()?;
    Ok(())
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("fixed text")
}

fn page(kind: &str, content: impl Into<Vec<u8>>) -> Response<std::io::Cursor<Vec<u8>>> {
    page_with(
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
         img-src 'self' blob:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        kind,
        content,
    )
}

fn page_with(
    policy: &str,
    kind: &str,
    content: impl Into<Vec<u8>>,
) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(content)
        .with_header(header("Content-Type", kind))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header("Content-Security-Policy", policy))
}

fn failure(code: u16, e: &anyhow::Error) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = json!({ "error": format!("{e:#}") }).to_string();
    page("application/json", body).with_status_code(StatusCode(code))
}

/// Sends the answer piece by piece, one JSON object per line. Written by hand
/// because the server library holds text back until the answer is complete.
struct Lines(Box<dyn Write + std::marker::Send>);

impl Lines {
    fn new(request: Request) -> std::io::Result<Self> {
        let mut to = request.into_writer();
        to.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\n\
              Cache-Control: no-store\r\nTransfer-Encoding: chunked\r\n\r\n",
        )?;
        to.flush()?;
        Ok(Self(to))
    }

    fn send(&mut self, line: &Value) -> std::io::Result<()> {
        let line = format!("{line}\n");
        write!(self.0, "{:x}\r\n{line}\r\n", line.len())?;
        self.0.flush()
    }

    fn end(mut self) -> std::io::Result<()> {
        self.0.write_all(b"0\r\n\r\n")?;
        self.0.flush()
    }
}

fn offered() -> Result<Vec<Manifest>> {
    OFFERED
        .iter()
        .map(|m| Ok(serde_json::from_str(m)?))
        .collect()
}

/// The worker that learns for a plain model: the first one named `my-worker`,
/// `my-worker-2` and so on that starts from it, made if there is none.
fn own_worker(db: &Workers, model: &str) -> Result<String> {
    let names = db.names()?;
    for n in 1.. {
        let name = match n {
            1 => "my-worker".to_string(),
            n => format!("my-worker-{n}"),
        };
        if !names.contains(&name) {
            db.create(&name, model)?;
            return Ok(name);
        }
        if db.model(&name)? == model {
            return Ok(name);
        }
    }
    unreachable!("there is always a free number")
}

/// The largest general model that leaves most of the memory to other programs.
/// A model takes a tenth more memory than its file while it answers.
fn suggested(models: &[Manifest], memory: Option<u64>) -> Option<String> {
    let bytes = |m: &Manifest| m.files.iter().map(|f| f.size).sum::<u64>();
    let general = |m: &&Manifest| {
        media::chats(&m.name) && !m.name.contains("coder") && adult::kind(&m.name) == Kind::Usual
    };
    let memory = memory?;
    models
        .iter()
        .filter(general)
        .filter(|m| bytes(m) / 10 * 11 <= memory / 100 * 35)
        .max_by_key(|m| bytes(m))
        .map(|m| m.name.clone())
}

/// What the page shows of a change, with the code that approves exactly it.
fn view(c: &Change) -> Value {
    json!({"id": c.id, "state": c.state, "file": c.file_names(), "function": c.function_names(),
           "workspace": c.workspace, "worker": c.worker, "fixed": c.fixed,
           "remaining": c.remaining, "diff": c.diff(), "doubts": c.doubts(), "approval": c.approval()})
}

/// Ask with the normal macOS window. `None` if the user closed it.
fn choose_folder() -> Result<Option<String>> {
    let out = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "POSIX path of (choose folder with prompt \"Choose a Rust project\")",
        ])
        .output()
        .context("type the path instead")?;
    let path = String::from_utf8(out.stdout)?.trim().to_string();
    Ok((out.status.success() && !path.is_empty()).then_some(path))
}

/// The pictures of the website, for the first page and the market
fn picture(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "/person.webp" => include_bytes!("../../../../site/img/person.webp"),
        "/wave.webp" => include_bytes!("../../../../site/img/wave.webp"),
        "/hand.webp" => include_bytes!("../../../../site/img/hand.webp"),
        "/walk.webp" => include_bytes!("../../../../site/img/walk.webp"),
        "/work.webp" => include_bytes!("../../../../site/img/work.webp"),
        "/two.webp" => include_bytes!("../../../../site/img/two.webp"),
        _ => return None,
    })
}

impl App {
    fn serve(&self, mut request: Request) {
        let value = |name: &'static str| {
            request
                .headers()
                .iter()
                .find(|h| h.field.equiv(name))
                .map(|h| h.value.as_str().to_string())
        };
        // A web page that points its own name at this computer is refused.
        let host = value("Host").is_some_and(|h| h == self.address);
        let key = value("X-Langrad-Key").is_some_and(|k| k == self.key);
        let named = value("X-Langrad-Name");
        let path = request.url().to_string();
        let result = match (request.method(), path.as_str()) {
            _ if !host => Err((403, anyhow::anyhow!("not allowed"))),
            (Method::Get, "/") => Ok(page("text/html; charset=utf-8", include_str!("index.html"))),
            (Method::Get, "/app.css") => Ok(page("text/css", include_str!("app.css"))),
            (Method::Get, "/loading.css") => Ok(page("text/css", include_str!("loading.css"))),
            (Method::Get, "/app.js") => Ok(page("text/javascript", include_str!("app.js"))),
            // The same file as in the website of the market
            (Method::Get, "/glass.js") => Ok(page("text/javascript", include_str!("glass.js"))),
            (Method::Get, "/recorder.js") => {
                Ok(page("text/javascript", include_str!("recorder.js")))
            }
            (Method::Get, "/icon.svg") => Ok(page("image/svg+xml", include_str!("icon.svg"))),
            // The fonts and pictures of the website, so that both look the same.
            (Method::Get, "/text.woff2") => Ok(page(
                "font/woff2",
                include_bytes!("../../../../site/fonts/geist-latin-wght-normal.woff2"),
            )),
            (Method::Get, "/code.woff2") => Ok(page(
                "font/woff2",
                include_bytes!("../../../../site/fonts/geist-mono-latin-wght-normal.woff2"),
            )),
            (Method::Get, p) if picture(p).is_some() => {
                Ok(page("image/webp", picture(p).expect("just found")))
            }
            (Method::Get, p) if pages::find(p).is_some() => {
                let f = pages::find(p).expect("just found");
                Ok(page_with(f.policy, f.kind, f.data))
            }
            (Method::Post, p) if p.starts_with("/api/") => {
                if key {
                    // Sounds and pictures come as they are, all else as JSON.
                    let raw = ["/api/hear", "/api/picture-add", "/api/document-add"].contains(&p);
                    let large = raw || p == "/api/examples-add";
                    let most = if large { 60_000_000 } else { 2_000_000 };
                    let mut bytes = Vec::new();
                    let read = request.as_reader().take(most).read_to_end(&mut bytes);
                    let body = match read {
                        Ok(_) if raw => Ok(String::new()),
                        Ok(_) => String::from_utf8(std::mem::take(&mut bytes)).map_err(Into::into),
                        Err(e) => Err(anyhow::Error::from(e)),
                    };
                    let (failed, body) = match body {
                        Ok(b) => (None, b),
                        Err(e) => (Some(e), String::new()),
                    };
                    match (failed, &p[5..]) {
                        (Some(e), _) => Err((400, e)),
                        (_, "hear") => self
                            .hear(&bytes)
                            .map(|v| page("application/json", v.to_string()))
                            .map_err(|e| (400, e)),
                        (_, "say") => self
                            .say(&body)
                            .map(|wav| page("audio/wav", wav))
                            .map_err(|e| (400, e)),
                        (_, "picture-add") => pictures::add(&self.home, "", &bytes)
                            .map(|id| page("application/json", json!({ "id": id }).to_string()))
                            .map_err(|e| (400, e)),
                        (_, "picture") => serde_json::from_str::<Value>(&body)
                            .map_err(Into::into)
                            .and_then(|v| {
                                pictures::read(&self.home, v["id"].as_str().unwrap_or(""))
                            })
                            .map(|png| page("image/png", png))
                            .map_err(|e| (400, e)),
                        (_, "document-add") => self
                            .document_add(&documents::name(named), &bytes)
                            .map(|v| page("application/json", v.to_string()))
                            .map_err(|e| (400, e)),
                        (_, "document-ask") => {
                            return self.stream(request, |loaded, lines| {
                                self.document_ask(loaded, &body, lines)
                            });
                        }
                        (_, name @ ("document-page" | "document-forget")) => {
                            serde_json::from_str::<Value>(&body)
                                .map_err(Into::into)
                                .and_then(|v| match name {
                                    "document-page" => self.document_page(&v),
                                    _ => Ok(self.document_forget(&v)),
                                })
                                .map(|v| page("application/json", v.to_string()))
                                .map_err(|e| (400, e))
                        }
                        (_, "draw") => {
                            return self
                                .stream(request, |loaded, lines| self.draw(loaded, &body, lines));
                        }
                        (_, "send") => match serde_json::from_str(&body) {
                            Ok(send) => {
                                return self.stream(request, |loaded, lines| {
                                    self.answer(loaded, &send, lines)
                                });
                            }
                            Err(e) => Err((400, e.into())),
                        },
                        (_, "install") => {
                            return self.stream(request, |_, lines| self.install(&body, lines));
                        }
                        (
                            _,
                            name @ ("model-add" | "market-get" | "market-look" | "market-check"),
                        ) => {
                            return self.stream(request, |loaded, lines| {
                                // Trying and testing need the memory of the chat model.
                                *loaded = None;
                                self.bring(name, &body, lines)
                            });
                        }
                        (_, "teach") => {
                            return self.stream(request, |loaded, lines| {
                                // Training needs the memory the chat model takes.
                                *loaded = None;
                                self.teach(&body, lines)
                            });
                        }
                        (_, name @ ("team-start" | "team-resume")) => {
                            return self.stream(request, |loaded, lines| {
                                self.team(loaded, name, &body, lines)
                            });
                        }
                        (_, "repair") => match serde_json::from_str(&body) {
                            Ok(job) => {
                                return self.stream(request, |loaded, lines| {
                                    self.repair(loaded, &job, lines)
                                });
                            }
                            Err(e) => Err((400, e.into())),
                        },
                        (_, name) => self
                            .command(name, &body)
                            .map(|v| page("application/json", v.to_string()))
                            .map_err(|e| (400, e)),
                    }
                } else {
                    Err((
                        403,
                        anyhow::anyhow!(
                            "This page is from an earlier start. Open the address shown in the terminal."
                        ),
                    ))
                }
            }
            _ => Err((404, anyhow::anyhow!("not found"))),
        };
        let _ = request.respond(result.unwrap_or_else(|(code, e)| failure(code, &e)));
    }

    fn command(&self, name: &str, body: &str) -> Result<Value> {
        let v: Value = serde_json::from_str(body)?;
        if let Some(answer) = self.system.command(name, &v) {
            return answer;
        }
        self.system.may_open_data()?;
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let number = |k: &str| v[k].as_i64().with_context(|| format!("{k} is missing"));
        let chats = || Chats::open(&self.home);
        Ok(match name {
            "who" => {
                let db = Workers::open(&self.home)?;
                let mut all: Vec<Value> = db
                    .names()?
                    .into_iter()
                    .map(|w| {
                        let model = db.model(&w).unwrap_or_default();
                        json!({"id": format!("worker:{w}"), "name": w, "adult": adult::kind(&model) == Kind::Adult})
                    })
                    .collect();
                let mut models = Store::new(&self.home).list()?;
                models.retain(|m| media::chats(&m.name));
                // The most capable one first, and the uncensored ones last.
                models.sort_by_key(|m| {
                    let size: u64 = m.files.iter().map(|f| f.size).sum();
                    (adult::kind(&m.name) != Kind::Usual, std::cmp::Reverse(size))
                });
                all.extend(models.into_iter().map(|m| {
                    json!({"id": format!("model:{}", m.name), "name": format!("{} (untrained)", m.name), "adult": adult::kind(&m.name) == Kind::Adult})
                }));
                json!(all)
            }
            "watch" => {
                let w = Watch::open(&self.home)?;
                json!({"watched": w.list()?, "events": w.events(v["all"] == json!(true), 100)?})
            }
            "watch-add" => {
                let network = if v["test"] == json!(true) {
                    Network::Test
                } else {
                    Network::Main
                };
                let w = Watch::open(&self.home)?;
                json!({"id": w.add(network, &text("address"), &text("name"), &text("eth"))?})
            }
            "watch-remove" => {
                Watch::open(&self.home)?.remove(number("id")?)?;
                json!({})
            }
            "watch-check" => {
                watch::check(&self.home)?;
                json!({})
            }
            "chats" => json!(chats()?.list(&text("words"))?),
            "open" => {
                let (worker, exchanges) = chats()?.get(number("chat")?)?;
                json!({"worker": worker, "exchanges": exchanges})
            }
            "adult" => {
                if v["confirm"] == json!(true) {
                    adult::confirm(&self.home)?;
                }
                json!({"confirmed": adult::confirmed(&self.home)})
            }
            // What the model reads of a question, and what is on the disk.
            "sight" => {
                let (_, model, _) = self.who(&text("who"))?;
                let dir = Store::new(&self.home).path(&model)?;
                let words = Tokenizer::load(&dir.join("tokenizer.json"))?;
                let pieces: Vec<Value> = words
                    .encode(&text("question"))?
                    .into_iter()
                    .map(|id| json!([id, String::from_utf8_lossy(words.token_bytes(id))]))
                    .collect();
                let stored = match v["chat"].as_i64() {
                    Some(chat) => Some(chats()?.stored(chat, number("at")?)?),
                    None => None,
                };
                let hex = |b: Vec<u8>| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
                json!({"pieces": pieces, "stored": stored.map(hex)})
            }
            "forget" => {
                chats()?.forget(number("chat")?)?;
                json!({})
            }
            "notes" => json!(chats()?.notes()?),
            "note" => json!({"id": chats()?.remember("", &text("text"))?}),
            "note-forget" => {
                chats()?.forget_note(number("note")?)?;
                json!({})
            }
            "correct" => {
                let (_, model, _) = self.who(&text("who"))?;
                let db = Corrections::open(&self.home)?;
                let (id, _) = db.add(&New {
                    model,
                    prompt: text("question"),
                    wrong: text("wrong"),
                    right: text("right"),
                    family: "chat".into(),
                    ..New::default()
                })?;
                if v["may_train"] == json!(true) {
                    db.approve(id, true)?;
                }
                json!({"id": id})
            }
            "language" => {
                if !v["choose"].is_null() {
                    languages::choose(&self.home, &text("choose"))?;
                }
                let like: Vec<String> =
                    serde_json::from_value(v["like"].clone()).unwrap_or_default();
                let mut texts = languages::texts(&self.home, &like);
                // Without a sandbox the window does not offer to repair projects.
                texts["repairs"] = json!(sandbox::available().is_ok());
                texts
            }
            "models" => {
                let store = Store::new(&self.home);
                let mut all = offered()?;
                let best = suggested(&all, conditions::memory());
                let names: Vec<String> = all.iter().map(|m| m.name.clone()).collect();
                all.extend(
                    store
                        .list()?
                        .into_iter()
                        .filter(|m| !names.contains(&m.name)),
                );
                let all: Vec<Value> = all
                    .iter()
                    .map(|m| {
                        json!({"name": m.name, "suggested": best.as_ref() == Some(&m.name), "license": m.license, "by": m.source.split('/').nth(3), "adult": adult::kind(&m.name) == Kind::Adult, "installed": store.path(&m.name).is_ok(),
                               "chats": media::chats(&m.name),
                               "bytes": m.files.iter().map(|f| f.size).sum::<u64>()})
                    })
                    .collect();
                json!(all)
            }
            "workers" => {
                let db = Workers::open(&self.home)?;
                let mut all = Vec::new();
                for w in db.names()? {
                    all.push(
                        json!({"name": w, "model": db.model(&w)?, "using": db.active(&w)?.number,
                               "versions": db.versions(&w)?, "report": night::latest(&self.home, &w)?}),
                    );
                }
                json!(all)
            }
            "worker-new" => {
                Store::new(&self.home).path(&text("model"))?;
                Workers::open(&self.home)?.create(&text("name"), &text("model"))?;
                json!({})
            }
            "keep" => {
                Workers::open(&self.home)?.keep(&text("worker"), number("version")?)?;
                json!({})
            }
            "version-reject" => {
                Workers::open(&self.home)?.reject(&text("worker"), number("version")?)?;
                json!({})
            }
            "version-undo" => {
                Workers::open(&self.home)?.undo(&text("worker"))?;
                json!({})
            }
            "corrections" => {
                let mut all = Corrections::open(&self.home)?.list()?;
                all.retain(|c| c.file.is_empty());
                all.reverse();
                json!(all)
            }
            "correction-approve" => {
                let may = v["may_train"] == json!(true);
                Corrections::open(&self.home)?.approve(number("id")?, may)?;
                json!({})
            }
            "correction-reject" => {
                Corrections::open(&self.home)?.reject(number("id")?)?;
                json!({})
            }
            "correction-edit" => {
                let right = text("right");
                let removed = Corrections::open(&self.home)?.edit(number("id")?, &right)?;
                json!({ "removed": removed })
            }
            "reports" => json!(night::all(&self.home, &text("worker"))?),
            "version-export" => {
                let out = PathBuf::from(text("path").trim());
                ensure!(out.is_absolute(), "{WHOLE_PATH}");
                let store = Store::new(&self.home);
                let made = workers::export(&self.home, &store, &text("worker"), &out)?;
                json!({"path": out, "bytes": made})
            }
            // Whether the newer pages are part of this program
            "pages" => json!({ "new": pages::there() }),
            n if n.starts_with("team-") => {
                crew::command(&self.home, n, &v)?.context("not found")?
            }
            "examples" => json!(Corrections::open(&self.home)?.files()?),
            "examples-add" => {
                let store = Store::new(&self.home);
                let name = text("name");
                examples::add(&self.home, &store, &text("worker"), &name, &text("text"))?
            }
            "examples-forget" => {
                let db = Corrections::open(&self.home)?;
                let (n, runs) = db.forget_file(&text("worker"), &text("file"))?;
                json!({"forgotten": n, "runs": runs})
            }
            "ollama" => json!(crate::ollama::list()),
            "gpu" => {
                let mut v = gpu::state(&self.home)?;
                v["news"] = self.gpu.news();
                v
            }
            "gpu-connect" => {
                gpu::connect(&self.home, &text("key"))?;
                json!({})
            }
            "gpu-disconnect" => {
                gpu::disconnect(&self.home)?;
                json!({})
            }
            "gpu-list" => {
                json!(gpu::list(
                    &self.home,
                    &Store::new(&self.home),
                    Some(&text("worker"))
                )?)
            }
            "gpu-rent" => {
                let (store, worker) = (Store::new(&self.home), text("worker"));
                let price = v["price"].as_f64().context("price is missing")?;
                let minutes = v["minutes"].as_u64().context("minutes is missing")?;
                let offer = gpu::agreed(&self.home, &store, &worker, &text("id"), price)?;
                self.gpu.start(&self.home, Some((worker, offer, minutes)))?;
                json!({})
            }
            "gpu-continue" => {
                self.gpu.start(&self.home, None)?;
                json!({})
            }
            "gpu-stop" => {
                self.gpu.end(&self.home)?;
                json!({})
            }
            "correction-forget" => {
                json!({"runs": Corrections::open(&self.home)?.forget(number("id")?)?})
            }
            "changes" => {
                let all = Changes::open(&self.home)?.list()?;
                json!(all.iter().rev().map(view).collect::<Vec<_>>())
            }
            "apply" => {
                let id = number("change")?.try_into()?;
                view(&Changes::open(&self.home)?.apply(id, &text("approval"))?)
            }
            "reject" => view(&Changes::open(&self.home)?.reject(number("change")?.try_into()?)?),
            "undo" => view(&Changes::open(&self.home)?.undo(number("change")?.try_into()?)?),
            "learn" => {
                let c = Changes::open(&self.home)?.get(number("change")?.try_into()?)?;
                let saved = coding::learn_from(&self.home, &c, v["may_train"] == json!(true))?;
                json!({"ids": saved.0})
            }
            "pictures" => json!({"all": pictures::list(&self.home)?,
                "well": Store::new(&self.home).path(media::DRAWS_WELL).is_ok()}),
            "picture-forget" => {
                pictures::forget(&self.home, &text("id"))?;
                json!({})
            }
            "folder" => json!({"path": choose_folder()?}),
            n if n.starts_with("share-") => sharing::command(&self.home, n, &v)?,
            n if n.starts_with("market-") => market::command(&self.home, n, &v)?,
            n if n.starts_with("token-") => coins::command(&self.home, n, &v)?,
            n if n.starts_with("registry-") => records::command(&self.home, n, &v)?,
            "stop" => {
                self.stop.store(true, Ordering::Relaxed);
                json!({})
            }
            "remote" | "remote-on" | "remote-off" => crate::remote::command(&self.home, name, &v)?,
            n if n == "devices" || n.starts_with("devices-") => {
                devices::command(&self.home, n, &v, learn::now()?)?
            }
            _ => {
                projects::command(&self.home, "", name, &v, learn::now()?)?.context("not found")?
            }
        })
    }

    /// Worker name (empty for a plain model), model and trained add-on.
    fn who(&self, id: &str) -> Result<(String, String, Option<PathBuf>)> {
        match id.split_once(':') {
            Some(("worker", w)) => {
                let a = workers::active(&self.home, w)?;
                Ok((w.into(), a.model, a.adapter))
            }
            Some(("model", m)) => Ok((String::new(), m.into(), None)),
            _ => anyhow::bail!("choose a worker or a model"),
        }
    }

    fn stream(
        &self,
        request: Request,
        work: impl FnOnce(&mut Loaded, &mut Lines) -> Result<Value>,
    ) {
        let Ok(mut loaded) = self.loaded.try_lock() else {
            let busy = anyhow::anyhow!("Your worker is still busy with something else.");
            let _ = request.respond(failure(409, &busy));
            return;
        };
        if let Err(e) = self.system.may_work() {
            let _ = request.respond(failure(409, &e));
            return;
        }
        self.stop.store(false, Ordering::Relaxed);
        // Errors here mean that the page was closed.
        let Ok(mut lines) = Lines::new(request) else {
            return;
        };
        // After a crash in the engine the page gets an answer, not silence, and
        // the model is loaded again for the next question.
        let done = panic::catch_unwind(AssertUnwindSafe(|| work(&mut loaded, &mut lines)));
        let last = match done {
            Ok(Ok(done)) => done,
            Ok(Err(e)) => json!({ "error": format!("{e:#}") }),
            Err(_) => {
                *loaded = None;
                json!({ "error": "The model stopped unexpectedly. Please try again." })
            }
        };
        let _ = lines.send(&last).and_then(|()| lines.end());
    }

    /// A model or a worker from elsewhere comes in, or a test goes on.
    fn bring(&self, name: &str, body: &str, lines: &mut Lines) -> Result<Value> {
        let v: Value = serde_json::from_str(body)?;
        let text = |k: &str| v[k].as_str().map(str::trim).filter(|t| !t.is_empty());
        let lines = RefCell::new(lines);
        let say = |line: Value| -> Result<()> {
            // An error also means that the page was closed.
            lines.borrow_mut().send(&line)?;
            ensure!(!self.stop.load(Ordering::Relaxed), "stopped");
            Ok(())
        };
        match name {
            "model-add" => {
                let wanted = crate::own::Wanted {
                    from: text("from").unwrap_or_default().into(),
                    name: text("name").map(String::from),
                    license: text("license").map(String::from),
                };
                let m = crate::own::add(&self.home, self.fetch, &wanted, self.device, &say)?;
                Ok(json!({"done": true, "name": m.name, "public": m.is_public()}))
            }
            "market-get" => {
                let id = text("id").context("id is missing")?;
                crate::market::get(&self.home, self.fetch, id, None, &say)
            }
            "market-look" => market::prepare(&self.home, body, self.device, &say),
            _ => {
                let version = v["version"].as_i64().context("version is missing")?;
                let ask: Vec<String> = text("ask").map(String::from).into_iter().collect();
                crate::market::check(&self.home, self.fetch, version, &ask, self.device, &say)
            }
        }
    }

    /// Learn from the allowed corrections now. A plain model gets a worker, so
    /// that what it learned has a place.
    fn teach(&self, body: &str, lines: &mut Lines) -> Result<Value> {
        let v: Value = serde_json::from_str(body)?;
        let (mut worker, model, _) = self.who(v["who"].as_str().unwrap_or_default())?;
        let store = Store::new(&self.home);
        if worker.is_empty() {
            store.path(&model)?;
            ensure!(
                !Corrections::open(&self.home)?.for_training("")?.is_empty(),
                "there is no correction your worker may learn from yet"
            );
            worker = own_worker(&Workers::open(&self.home)?, &model)?;
        }
        let recipe = teach::normal(self.device);
        let teacher = teach::Teacher {
            home: &self.home,
            store: &store,
            recipe: &recipe,
        };
        let say = |line| {
            // The page was closed: nobody could see or stop the rest.
            if lines.send(&line).is_err() {
                self.stop.store(true, Ordering::Relaxed);
            }
        };
        teacher.teach(&worker, say, || self.stop.load(Ordering::Relaxed))
    }

    fn hear(&self, wav: &[u8]) -> Result<Value> {
        let dir = Store::new(&self.home).path(media::HEARS)?;
        let sound = ::media::sound::Sound::read_wav(wav)?;
        let heard = ::media::hear::Listener::load(&dir)?.hear(&sound, None, false, |_| Ok(()))?;
        Ok(json!(heard))
    }

    fn say(&self, body: &str) -> Result<Vec<u8>> {
        let v: Value = serde_json::from_str(body)?;
        let text = v["text"].as_str().context("text is missing")?;
        let mut speaker = self.speaker.lock().unwrap_or_else(|e| e.into_inner());
        if speaker.is_none() {
            let dir = Store::new(&self.home).path(media::SPEAKS)?;
            *speaker = Some(::media::speak::Speaker::load(&dir)?);
        }
        let speaker = speaker.as_ref().expect("just loaded");
        Ok(speaker.say(text, media::voice_for(text)?, 1.0)?.wav())
    }

    fn draw(&self, loaded: &mut Loaded, body: &str, lines: &mut Lines) -> Result<Value> {
        #[derive(Deserialize)]
        struct Wanted {
            text: String,
            width: usize,
            height: usize,
            from: Vec<String>,
            /// The large model, for those who installed it
            well: bool,
        }
        let w: Wanted = serde_json::from_str(body)?;
        engine::script::check(&w.text)?;
        let dir = Store::new(&self.home).path(if w.well {
            media::DRAWS_WELL
        } else {
            media::DRAWS
        })?;
        let from = w
            .from
            .iter()
            .map(|id| ::media::picture::Picture::read_png(&pictures::read(&self.home, id)?))
            .collect::<Result<Vec<_>>>()?;
        // The chat model comes back when it is needed; both may not fit.
        *loaded = None;
        let wish = ::media::picture::Wish {
            text: &w.text,
            width: w.width,
            height: w.height,
            seed: media::new_seed()?,
            from: &from,
        };
        let mut shown = 0;
        let picture = ::media::picture::Studio::open(&dir)?.draw(&wish, |share| {
            let percent = (share * 100.0) as u32;
            let gone = percent > shown && lines.send(&json!({ "percent": percent })).is_err();
            shown = percent.max(shown);
            ensure!(!gone && !self.stop.load(Ordering::Relaxed), "stopped");
            Ok(())
        })?;
        let id = pictures::add(&self.home, &w.text, &picture.png()?)?;
        Ok(json!({"done": true, "id": id}))
    }

    /// Download a model the user chose and check it against its digests.
    fn install(&self, body: &str, lines: &mut Lines) -> Result<Value> {
        let v: Value = serde_json::from_str(body)?;
        let m = offered()?
            .into_iter()
            .find(|m| v["model"] == json!(m.name))
            .context("this model is not offered")?;
        adult::check(&self.home, &m.name, "", std::iter::empty())?;
        let total: u64 = m.files.iter().map(|f| f.size).sum();
        let (done, shown) = (Cell::new(0), Cell::new(0));
        let lines = &RefCell::new(lines);
        let progress = |n: u64| -> std::io::Result<()> {
            done.set(done.get() + n);
            let percent = done.get() * 100 / total.max(1);
            if percent > shown.replace(percent) {
                lines.borrow_mut().send(&json!({ "percent": percent }))?;
            }
            if self.stop.load(Ordering::Relaxed) {
                return Err(std::io::Error::other("stopped"));
            }
            Ok(())
        };
        Store::new(&self.home).import_watched(&m, |f| (self.fetch)(&m, f), progress)?;
        Ok(json!({"done": true}))
    }

    fn load<'a>(
        &self,
        loaded: &'a mut Loaded,
        model: String,
        adapter: Option<PathBuf>,
        lines: &mut Lines,
    ) -> Result<&'a mut Chat> {
        if !matches!(loaded, Some((m, a, _)) if *m == model && *a == adapter) {
            let _ = lines.send(&json!({ "loading": true }));
            // Free the old model first; two may not fit in memory.
            *loaded = None;
            let dir = Store::new(&self.home).path(&model)?;
            let chat = Chat::load(&dir, self.device, CONTEXT, adapter.as_deref())?;
            *loaded = Some((model, adapter, chat));
        }
        Ok(&mut loaded.as_mut().expect("just loaded").2)
    }

    fn repair(&self, loaded: &mut Loaded, job: &Repair, lines: &mut Lines) -> Result<Value> {
        let (worker, model, adapter) = self.who(&job.who)?;
        let worker = &if worker.is_empty() {
            model.clone()
        } else {
            let version = workers::active(&self.home, &worker)?.number;
            format!("{worker} ({})", workers::number_name(version))
        };
        let workspace = Path::new(job.workspace.trim());
        ensure!(workspace.is_absolute(), "{WHOLE_PATH}");
        let workspace = workspace
            .canonicalize()
            .with_context(|| format!("opening {}", workspace.display()))?;
        let stop = || self.stop.load(Ordering::Relaxed);
        let lines = RefCell::new(lines);
        let outcome = code::repair(
            &policy::Gate::open(&self.home, &format!("{worker}: {}", job.goal))?,
            &workspace,
            &job.goal,
            worker,
            &Limits {
                stop: &stop,
                time: Duration::from_secs(600),
                answers: 8,
                more_context: false,
            },
            |question, attempt| {
                let chat = self.load(
                    loaded,
                    model.clone(),
                    adapter.clone(),
                    &mut lines.borrow_mut(),
                )?;
                coding::ask_for_fix(chat, question, attempt, &stop)
            },
            |line| {
                // The page was closed: nobody could see or stop the rest.
                if lines.borrow_mut().send(&json!({ "step": line })).is_err() {
                    self.stop.store(true, Ordering::Relaxed);
                }
            },
        )?;
        Ok(match outcome {
            Outcome::Proposed(c) => {
                json!({"done": true, "change": view(&Changes::open(&self.home)?.propose(*c)?)})
            }
            Outcome::NothingFails => json!({"done": true, "nothing_fails": true}),
            Outcome::GaveUp(why, _) => json!({"done": true, "gave_up": why}),
        })
    }

    fn answer(&self, loaded: &mut Loaded, send: &Send, lines: &mut Lines) -> Result<Value> {
        ensure!(!send.question.trim().is_empty(), "write a message first");
        let (mut worker, model, adapter) = self.who(&send.who)?;
        let mut turns: Vec<Turn> = Vec::new();
        if let (Some(id), false) = (send.chat, send.temporary) {
            let (with, all) = Chats::open(&self.home)?.get(id)?;
            worker = with;
            turns.extend(all.into_iter().map(|e| Turn {
                question: e.question,
                answer: e.answer,
            }));
            if send.again {
                turns.pop();
            }
        } else if send.temporary {
            turns.extend(send.turns.iter().map(|t| Turn {
                question: t.question.clone(),
                answer: t.answer.clone(),
            }));
        }
        let project = match send.chat {
            _ if send.temporary => None,
            Some(_) => chatting::project_of(&self.home, send.chat)?,
            None => send.project.clone(),
        };
        if let (None, Some(id)) = (send.chat, &project) {
            // Before the work, because the chat could not be put there after.
            let projects = Projects::open(&self.home, learn::now()?)?;
            let all = projects.list(&projects.here()?)?;
            let found = all.iter().find(|p| p.id == *id);
            let found = found.context("there is no such project")?;
            ensure!(
                found.state == "active",
                "this project is archived; unarchive it first"
            );
        }
        let about = if send.temporary {
            String::new()
        } else {
            chatting::about_user(&self.home, &worker, project.as_deref())?
        };
        let notes = adult::notes(&model, &about);
        let asked = turns.iter().map(|t| t.question.as_str());
        adult::check(
            &self.home,
            &model,
            notes,
            asked.chain([send.question.as_str()]),
        )?;
        let chat = self.load(loaded, model.clone(), adapter, lines)?;
        let sampling = SamplerConfig {
            temperature: 0.7,
            top_p: 0.8,
            top_k: 20,
            seed: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_millis() as u64,
        };
        let q = Question {
            about: &about,
            turns: &turns,
            question: &send.question,
            max_tokens: MOST_TOKENS,
            sampling,
        };
        let (a, left_out) = adult::talk(chat, &model, &q, |part| {
            let gone = match part {
                Part::More("") => false,
                Part::More(text) => lines.send(&json!({ "text": text })).is_err(),
                Part::Instead(text) => lines.send(&json!({ "instead": text })).is_err(),
            };
            if gone || self.stop.load(Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        let mut id = send.chat;
        if !send.temporary {
            let mut chats = Chats::open(&self.home)?;
            let e = Exchange {
                question: send.question.clone(),
                answer: a.text.clone(),
            };
            match id {
                Some(id) if send.again => chats.replace_last(id, &a.text)?,
                Some(id) => chats.add(id, &e)?,
                None => {
                    let new = chats.start(&worker, &e)?;
                    id = Some(new);
                    if let Some(project) = &project {
                        let now = learn::now()?;
                        let mut projects = Projects::open(&self.home, now)?;
                        let me = projects.here()?;
                        projects.link(
                            &me,
                            project,
                            workspace::Kind::Chat,
                            &new.to_string(),
                            now,
                        )?;
                    }
                }
            }
        }
        Ok(
            json!({"done": true, "chat": id, "finish": a.finish, "left_out": left_out,
                  "tokens_per_second": a.tokens_per_second}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpStream, time::Duration};

    fn ask(app: &App, host: &str, key: &str, path: &str, body: &str) -> String {
        let mut s = TcpStream::connect(&app.address).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(s, "POST {path} HTTP/1.1\r\nHost: {host}\r\nX-Langrad-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn suggests_a_model_that_fits() {
        let all = offered().unwrap();
        let best = |gb: u64| suggested(&all, Some(gb << 30));
        assert_eq!(best(2), Some("smollm2-135m".into()));
        assert_eq!(best(4), Some("smollm2-360m".into()));
        assert_eq!(best(8), Some("qwen3-0.6b".into()));
        assert_eq!(best(16), Some("qwen3-1.7b".into()));
        assert_eq!(suggested(&all, None), None);
    }

    #[test]
    fn a_plain_model_gets_one_worker() {
        let home = std::env::temp_dir().join(format!("langrad-own-{}", std::process::id()));
        let db = Workers::open(&home).unwrap();
        db.create("my-worker", "other").unwrap();
        assert_eq!(own_worker(&db, "m").unwrap(), "my-worker-2");
        assert_eq!(own_worker(&db, "m").unwrap(), "my-worker-2");
        assert_eq!(own_worker(&db, "other").unwrap(), "my-worker");
        // Windows erases no file that is still open.
        drop(db);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_crash_gets_an_answer_and_does_not_block_the_next_question() {
        let server = Server::http(("127.0.0.1", 0)).unwrap();
        let address = server.server_addr().to_string();
        let home = std::env::temp_dir().join(format!("langrad-crash-{}", std::process::id()));
        let app = App {
            system: Arc::new(system::System::open(&home, false).unwrap()),
            home: home.clone(),
            device: Device::Cpu,
            address: address.clone(),
            key: String::new(),
            loaded: Mutex::new(None),
            speaker: Mutex::new(None),
            fetch: |_, _| Ok(Box::new(&b"not the model"[..])),
            stop: AtomicBool::new(false),
            documents: Default::default(),
            gpu: Default::default(),
        };
        std::thread::spawn(move || {
            app.stream(server.recv().unwrap(), |_, _| panic!("on purpose"));
            app.stream(server.recv().unwrap(), |_, _| Ok(json!({"done": true})));
        });
        for answer in ["stopped unexpectedly", "\"done\":true"] {
            let mut s = TcpStream::connect(&address).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            s.write_all(b"POST / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .unwrap();
            let (mut out, mut part) = (String::new(), [0; 512]);
            while !out.ends_with("0\r\n\r\n") {
                let n = s.read(&mut part).unwrap();
                assert!(n > 0, "closed early: {out}");
                out += std::str::from_utf8(&part[..n]).unwrap();
            }
            assert!(out.contains(answer), "{out}");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn only_the_opened_page_gets_in() {
        let home = std::env::temp_dir().join(format!("langrad-app-{}", std::process::id()));
        let server = Server::http("127.0.0.1:0").unwrap();
        let app = Arc::new(App {
            system: Arc::new(system::System::open(&home, false).unwrap()),
            fetch: |_, _| Ok(Box::new(&b"not the model"[..])),
            home: home.clone(),
            device: Device::Cpu,
            address: server.server_addr().to_string(),
            key: new_key().unwrap(),
            loaded: Mutex::new(None),
            speaker: Mutex::new(None),
            stop: AtomicBool::new(false),
            documents: Default::default(),
            gpu: Default::default(),
        });
        let inside = app.clone();
        std::thread::spawn(move || {
            for r in server.incoming_requests() {
                inside.serve(r);
            }
        });
        let (host, key) = (app.address.as_str(), app.key.as_str());
        let note = r#"{"text":"tea"}"#;
        assert!(ask(&app, host, key, "/api/note", note).contains(" 200 "));
        assert!(ask(&app, host, key, "/api/notes", "{}").contains("tea"));
        assert!(ask(&app, host, "", "/api/notes", "{}").contains(" 403 "));
        assert!(ask(&app, host, &new_key().unwrap(), "/api/notes", "{}").contains(" 403 "));
        assert!(ask(&app, "evil.example", key, "/api/notes", "{}").contains(" 403 "));
        assert!(ask(&app, host, key, "/api/nothing", "{}").contains("not found"));
        // Nothing is learned from a correction without permission.
        for (may, count) in [(false, 0), (true, 1)] {
            let c = json!({"who": "model:m", "question": "q", "wrong": "w", "right": "r", "may_train": may});
            assert!(ask(&app, host, key, "/api/correct", &c.to_string()).contains(" 200 "));
            let db = Corrections::open(&home).unwrap();
            assert_eq!(db.for_training("").unwrap().len(), count);
        }
        // Without the model there is nothing to teach, and no worker is left behind.
        let teach = r#"{"who":"model:m"}"#;
        assert!(ask(&app, host, key, "/api/teach", teach).contains("not installed"));
        assert!(Workers::open(&home).unwrap().names().unwrap().is_empty());
        // A change is written only with its own approval code.
        assert!(ask(&app, host, key, "/api/changes", "{}").contains("[]"));
        let project = home.join("p");
        std::fs::create_dir_all(project.join("src")).unwrap();
        let file = project.join("src/lib.rs");
        std::fs::write(&file, "fn f() {}\n").unwrap();
        let change = json!({"id": 0, "workspace": project, "goal": "", "worker": "w", "repairs": [],
            "files": [{"file": "src/lib.rs", "before": "fn f() {}\n", "after": "fn f() { g() }\n"}], "fixed": ["a"],
            "remaining": [], "steps": [], "state": "proposed"});
        let change = Changes::open(&home)
            .unwrap()
            .propose(serde_json::from_value(change).unwrap())
            .unwrap();
        let apply = |code: &str| {
            let body = json!({"change": change.id, "approval": code}).to_string();
            ask(&app, host, key, "/api/apply", &body)
        };
        assert!(apply("").contains("not approved"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn f() {}\n");
        assert!(apply(&change.approval()).contains("\"applied\""));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            change.files[0].after
        );
        let id = json!({"change": change.id}).to_string();
        assert!(ask(&app, host, key, "/api/undo", &id).contains("\"undone\""));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            change.files[0].before
        );
        // A download that is not the promised model is refused.
        assert!(ask(&app, host, key, "/api/models", "{}").contains("qwen3-1.7b"));
        let install = |m: &str| {
            ask(
                &app,
                host,
                key,
                "/api/install",
                &format!("{{\"model\":\"{m}\"}}"),
            )
        };
        assert!(install("qwen3-0.6b").contains("does not match"));
        assert!(install("other").contains("not offered"));
        // Speech and pictures are never offered for a chat.
        assert!(!ask(&app, host, key, "/api/who", "{}").contains("whisper"));
        let say = ask(&app, host, key, "/api/say", r#"{"text":"hello"}"#);
        assert!(say.contains("kokoro-82m is not installed"), "{say}");
        assert!(ask(&app, host, "", "/api/say", r#"{"text":"hello"}"#).contains(" 403 "));
        assert!(ask(&app, host, key, "/api/pictures", "{}").contains("\"all\":[]"));
        assert!(ask(&app, host, key, "/api/picture-add", "no picture").contains(" 400 "));
        assert!(ask(&app, host, key, "/api/picture", r#"{"id":"../language"}"#).contains(" 400 "));
        // Nothing is shared or launched without a look at exactly that first,
        // and the key of a wallet is refused without being repeated.
        for (path, body, answer) in [
            ("share-start", r#"{"approval":"x"}"#, "look at it again"),
            ("share-ask", r#"{"worker":"w"}"#, " 400 "),
            ("share-status", "{}", "\"running\":null"),
            ("token-launch", r#"{"approval":"x"}"#, "look at it again"),
            (
                "token-ask",
                r#"{"name":"A","symbol":"A"}"#,
                "choose a picture",
            ),
            ("token-key", r#"{"key":"0xabc123"}"#, "not a key of Pons"),
            ("token-check", r#"{"address":"0x1"}"#, "not an address"),
            ("token-rules", r#"{"rules":{"ten":101}}"#, "100 percent"),
            ("token-status", "{}", "\"key\":false"),
            ("registry-status", "{}", "\"contract\":null"),
            ("registry-use", r#"{"address":"0x1"}"#, "not an address"),
            ("registry-show", "{}", "choose the registry first"),
            ("registry-sign", "{}", "version is missing"),
        ] {
            let said = ask(&app, host, key, &format!("/api/{path}"), body);
            assert!(said.contains(answer), "{path}: {said}");
            assert!(!said.contains("abc123"), "{said}");
        }
        let place = "0x1111111111111111111111111111111111111111";
        let add = json!({"address": place, "name": "savings", "eth": "1"}).to_string();
        assert!(ask(&app, host, key, "/api/watch-add", &add).contains("\"id\":1"));
        assert!(ask(&app, host, key, "/api/watch-add", &add).contains("already watched"));
        assert!(ask(&app, host, key, "/api/watch", "{}").contains("savings"));
        ask(&app, host, key, "/api/watch-remove", r#"{"id":1}"#);
        assert!(!ask(&app, host, key, "/api/watch", "{}").contains("savings"));
        assert!(Store::new(&home).list().unwrap().is_empty());
        let new = r#"{"name":"w","model":"qwen3-0.6b"}"#;
        assert!(ask(&app, host, key, "/api/worker-new", new).contains("not installed"));
        // Permission to train can be taken back, and a correction erased.
        let trained = || {
            Corrections::open(&home)
                .unwrap()
                .for_training("")
                .unwrap()
                .len()
        };
        let id = Corrections::open(&home).unwrap().last().unwrap().id;
        assert_eq!(trained(), 1);
        let no = json!({"id": id, "may_train": false}).to_string();
        assert!(ask(&app, host, key, "/api/correction-approve", &no).contains(" 200 "));
        assert_eq!(trained(), 0);
        assert!(ask(&app, host, key, "/api/correction-forget", &no).contains(" 200 "));
        assert!(Corrections::open(&home).unwrap().get(id).is_err());
        let edit = json!({"id": id, "right": "x"}).to_string();
        assert!(ask(&app, host, key, "/api/correction-edit", &edit).contains("no correction"));
        for (path, body, answer) in [
            ("reports", r#"{"worker":"../x"}"#, "no worker"),
            (
                "version-export",
                r#"{"worker":"w","path":"out"}"#,
                "whole path",
            ),
            ("team-runs", "{}", "[]"),
            ("team-else", "{}", "not found"),
            ("pages", "{}", "\"new\":"),
        ] {
            let said = ask(&app, host, key, &format!("/api/{path}"), body);
            assert!(said.contains(answer), "{path}: {said}");
        }
        // What is made for adults needs their word first.
        let sexy = json!({"chat": null, "temporary": false, "who": "model:llama-3.2-1b-roleplay", "question": "hi", "again": false, "turns": []}).to_string();
        assert!(ask(&app, host, key, "/api/send", &sexy).contains("adults only"));
        let get = r#"{"model":"llama-3.2-1b-roleplay"}"#;
        assert!(ask(&app, host, key, "/api/install", get).contains("adults only"));
        assert!(ask(&app, host, key, "/api/adult", "{}").contains("false"));
        assert!(ask(&app, host, key, "/api/adult", r#"{"confirm":true}"#).contains("true"));
        assert!(ask(&app, host, key, "/api/send", &sexy).contains("not installed"));
        // Errors reach the page, and nothing is saved.
        let send = json!({"chat": null, "temporary": false, "who": "model:none", "question": "hi", "again": false, "turns": []});
        assert!(ask(&app, host, key, "/api/send", &send.to_string()).contains("not installed"));
        assert!(Chats::open(&home).unwrap().list("").unwrap().is_empty());
        // A document is read into memory. Only the opened page reaches it,
        // asking needs a model, and after forgetting nothing of it is left.
        let name = documents::name(Some("lease%20%C3%A9.pdf".into()));
        let told = app.document_add(&name, documents::SAMPLE).unwrap();
        assert_eq!(
            (&told["name"], &told["pages"]),
            (&json!("lease é.pdf"), &json!(1))
        );
        let page = r#"{"document":"d1","page":1,"start":0,"end":3}"#;
        assert!(ask(&app, host, key, "/api/document-page", page).contains("950 euros"));
        assert!(ask(&app, host, "", "/api/document-page", page).contains(" 403 "));
        let q = r#"{"document":"d1","who":"model:none","question":"How much is the rent?"}"#;
        assert!(ask(&app, host, key, "/api/document-ask", q).contains("not installed"));
        assert!(ask(&app, host, key, "/api/document-add", "no document").contains("Only PDF"));
        ask(
            &app,
            host,
            key,
            "/api/document-forget",
            r#"{"document":"d1"}"#,
        );
        assert!(ask(&app, host, key, "/api/document-page", page).contains("no longer open"));
        assert!(Chats::open(&home).unwrap().list("").unwrap().is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }
}

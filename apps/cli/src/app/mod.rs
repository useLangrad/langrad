//! `app` shows the chat in the user's browser. The server answers only this
//! computer, and only pages that know the key made at each start.

use crate::{chatting, workers};
use anyhow::{Context, Result, ensure};
use clap::Args;
use engine::{Chat, Device, SamplerConfig, Turn, store::Store};
use learn::{
    Corrections, New,
    chats::{Chats, Exchange},
    versions::Workers,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

const CONTEXT: usize = 4096;
const MOST_TOKENS: usize = 1024;

#[derive(Args)]
pub struct AppArgs {
    /// Port on this computer
    #[arg(long, default_value_t = 4711)]
    port: u16,
    /// Only print the address
    #[arg(long)]
    no_open: bool,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

struct App {
    home: PathBuf,
    device: Device,
    address: String,
    key: String,
    /// The model in memory, with what it was loaded from
    loaded: Mutex<Option<(String, Option<PathBuf>, Chat)>>,
    stop: AtomicBool,
}

#[derive(Deserialize)]
struct Send {
    chat: Option<i64>,
    temporary: bool,
    who: String,
    question: String,
    again: bool,
    /// Earlier exchanges of a temporary chat, which only the page knows
    turns: Vec<Said>,
}

#[derive(Deserialize)]
struct Said {
    question: String,
    answer: String,
}

/// Unpredictable enough to keep other programs and web pages out.
fn new_key() -> Result<String> {
    let mut seed = [0; 32];
    std::fs::File::open("/dev/urandom")
        .context("no source of random numbers")?
        .read_exact(&mut seed)?;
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
    let app = Arc::new(App {
        home: home.to_path_buf(),
        device: a.device,
        address: format!("127.0.0.1:{port}"),
        key: new_key()?,
        loaded: Mutex::new(None),
        stop: AtomicBool::new(false),
    });
    let url = format!("http://{}/#{}", app.address, app.key);
    println!("Langrad is open at {url}\nPress Ctrl-C here to close it.");
    if !a.no_open {
        let _ = Command::new("open").arg(&url).status();
    }
    for request in server.incoming_requests() {
        let app = app.clone();
        std::thread::spawn(move || app.serve(request));
    }
    Ok(())
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).expect("fixed text")
}

fn page(kind: &str, text: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(text)
        .with_header(header("Content-Type", kind))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        .with_header(header(
            "Content-Security-Policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ))
}

fn failure(code: u16, e: &anyhow::Error) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = json!({ "error": format!("{e:#}") }).to_string();
    page("application/json", &body).with_status_code(StatusCode(code))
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
        let path = request.url().to_string();
        let result = match (request.method(), path.as_str()) {
            _ if !host => Err((403, anyhow::anyhow!("not allowed"))),
            (Method::Get, "/") => Ok(page("text/html; charset=utf-8", include_str!("index.html"))),
            (Method::Get, "/app.css") => Ok(page("text/css", include_str!("app.css"))),
            (Method::Get, "/app.js") => Ok(page("text/javascript", include_str!("app.js"))),
            (Method::Post, p) if p.starts_with("/api/") => {
                if key {
                    let mut body = String::new();
                    let read = request
                        .as_reader()
                        .take(2_000_000)
                        .read_to_string(&mut body);
                    match (read, &p[5..]) {
                        (Err(e), _) => Err((400, e.into())),
                        (_, "send") => match serde_json::from_str(&body) {
                            Ok(send) => return self.send(request, send),
                            Err(e) => Err((400, e.into())),
                        },
                        (_, name) => self
                            .command(name, &body)
                            .map(|v| page("application/json", &v.to_string()))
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
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let number = |k: &str| v[k].as_i64().with_context(|| format!("{k} is missing"));
        let chats = || Chats::open(&self.home);
        Ok(match name {
            "who" => {
                let mut all: Vec<Value> = Workers::open(&self.home)?
                    .names()?
                    .into_iter()
                    .map(|w| json!({"id": format!("worker:{w}"), "name": w}))
                    .collect();
                let mut models = Store::new(&self.home).list()?;
                // The most capable one first.
                models.sort_by_key(|m| {
                    std::cmp::Reverse(m.files.iter().map(|f| f.size).sum::<u64>())
                });
                all.extend(models.into_iter().map(|m| {
                    json!({"id": format!("model:{}", m.name), "name": format!("{} (untrained)", m.name)})
                }));
                json!(all)
            }
            "chats" => json!(chats()?.list(&text("words"))?),
            "open" => {
                let (worker, exchanges) = chats()?.get(number("chat")?)?;
                json!({"worker": worker, "exchanges": exchanges})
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
            "stop" => {
                self.stop.store(true, Ordering::Relaxed);
                json!({})
            }
            _ => anyhow::bail!("not found"),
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

    fn send(&self, request: Request, send: Send) {
        let Ok(mut loaded) = self.loaded.try_lock() else {
            let busy = anyhow::anyhow!("Another answer is still being written.");
            let _ = request.respond(failure(409, &busy));
            return;
        };
        self.stop.store(false, Ordering::Relaxed);
        // Errors here mean that the page was closed.
        let Ok(mut lines) = Lines::new(request) else {
            return;
        };
        let last = match self.answer(&mut loaded, &send, &mut lines) {
            Ok(done) => done,
            Err(e) => json!({ "error": format!("{e:#}") }),
        };
        let _ = lines.send(&last).and_then(|()| lines.end());
    }

    fn answer(
        &self,
        loaded: &mut Option<(String, Option<PathBuf>, Chat)>,
        send: &Send,
        lines: &mut Lines,
    ) -> Result<Value> {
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
        if !matches!(loaded, Some((m, a, _)) if *m == model && *a == adapter) {
            let _ = lines.send(&json!({ "loading": true }));
            // Free the old model first; two may not fit in memory.
            *loaded = None;
            let dir = Store::new(&self.home).path(&model)?;
            let chat = Chat::load(&dir, self.device, CONTEXT, adapter.as_deref())?;
            *loaded = Some((model, adapter, chat));
        }
        let chat = &mut loaded.as_mut().expect("just loaded").2;
        let about = if send.temporary {
            String::new()
        } else {
            chatting::about_user(&self.home, &worker)?
        };
        let sampling = SamplerConfig {
            temperature: 0.7,
            top_p: 0.8,
            top_k: 20,
            seed: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_millis() as u64,
        };
        let (a, left_out) = chat.talk(
            &about,
            &turns,
            &send.question,
            MOST_TOKENS,
            sampling,
            |text| {
                let gone = !text.is_empty() && lines.send(&json!({ "text": text })).is_err();
                if gone || self.stop.load(Ordering::Relaxed) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        )?;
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
                None => id = Some(chats.start(&worker, &e)?),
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
    fn only_the_opened_page_gets_in() {
        let home = std::env::temp_dir().join(format!("langrad-app-{}", std::process::id()));
        let server = Server::http("127.0.0.1:0").unwrap();
        let app = Arc::new(App {
            home: home.clone(),
            device: Device::Cpu,
            address: server.server_addr().to_string(),
            key: new_key().unwrap(),
            loaded: Mutex::new(None),
            stop: AtomicBool::new(false),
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
            assert_eq!(db.for_training().unwrap().len(), count);
        }
        // Errors reach the page, and nothing is saved.
        let send = json!({"chat": null, "temporary": false, "who": "model:none", "question": "hi", "again": false, "turns": []});
        assert!(ask(&app, host, key, "/api/send", &send.to_string()).contains("not installed"));
        assert!(Chats::open(&home).unwrap().list("").unwrap().is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }
}

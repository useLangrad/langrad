//! The API over HTTP, on this computer only unless told otherwise.
//!
//! The HTTP library has no limits for slow or many clients. So a small door
//! stands before it: it counts connections, takes in one complete request
//! within a time and a size, and only then passes it on. Each connection
//! carries one request.

use crate::{
    Code, Error, Event, Funding, Gateway, Result, Run, Scope, Who, chat,
    chat::{clip, parse},
    internal, random,
    route::AUTO,
};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tiny_http::{Header, Request, Response};

const MOST_HEAD: usize = 16 << 10;
const MOST_HEADERS: usize = 64;
/// Set by the door, so that nobody can go around it
const DOOR: &str = "X-Langrad-Door";

#[derive(Debug, Clone)]
pub struct Config {
    pub addr: SocketAddr,
    /// Other names under which clients reach this server, as `name` or
    /// `name:port`. Needed for any address that is not this computer; put a
    /// proxy with encryption in front then, because there is none here.
    pub hosts: Vec<String>,
    pub most_body: usize,
    pub most_connections: usize,
    /// Time for a complete request to arrive
    pub receive: Duration,
    /// Time a client may take to accept the next piece
    pub send: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], 8787)),
            hosts: vec![],
            most_body: 1 << 20,
            most_connections: 64,
            receive: Duration::from_secs(20),
            send: Duration::from_secs(20),
        }
    }
}

pub struct Server {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    inner: Arc<tiny_http::Server>,
}

struct Shared {
    gateway: Arc<Gateway>,
    config: Config,
    hosts: Vec<String>,
    token: String,
    inner: SocketAddr,
    open: AtomicUsize,
}

struct Slot<'a>(&'a AtomicUsize);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

impl Server {
    pub fn start(gateway: Arc<Gateway>, config: Config) -> anyhow::Result<Self> {
        anyhow::ensure!(
            config.addr.ip().is_loopback() || !config.hosts.is_empty(),
            "{} can be reached by other computers; name the hosts under which clients may ask",
            config.addr
        );
        let outer = TcpListener::bind(config.addr)?;
        let addr = outer.local_addr()?;
        let inner = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|e| anyhow::anyhow!("starting the server: {e}"))?;
        let inner_addr = inner
            .server_addr()
            .to_ip()
            .ok_or_else(|| anyhow::anyhow!("the server has no address"))?;
        let mut hosts: Vec<_> = config.hosts.iter().map(|h| h.to_lowercase()).collect();
        for name in ["127.0.0.1", "localhost", "[::1]"] {
            hosts.push(format!("{name}:{}", addr.port()));
        }
        let shared = Arc::new(Shared {
            gateway: gateway.clone(),
            config,
            hosts,
            token: random::<32>("")?,
            inner: inner_addr,
            open: AtomicUsize::new(0),
        });
        let (inner, stop) = (Arc::new(inner), Arc::new(AtomicBool::new(false)));
        gateway.keep_ticking();

        let (s, server) = (shared.clone(), inner.clone());
        std::thread::spawn(move || {
            while let Ok(request) = server.recv() {
                let s = s.clone();
                std::thread::spawn(move || s.answer(request));
            }
        });
        let stopping = stop.clone();
        std::thread::spawn(move || {
            for client in outer.incoming() {
                if stopping.load(SeqCst) {
                    break;
                }
                match client {
                    Ok(client) => shared.clone().let_in(client),
                    // Usually too many open files: give others time to end.
                    Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        });
        Ok(Self { addr, stop, inner })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        // Wakes the thread that waits for the next client.
        let _ = TcpStream::connect(self.addr);
        self.inner.unblock();
    }
}

fn refuse(client: &mut TcpStream, e: &Error) {
    let body = e.json(&random::<8>("req_").unwrap_or_default()).to_string();
    let _ = write!(
        client,
        "HTTP/1.1 {} Refused\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        e.code.status(),
        body.len()
    );
    let _ = client.shutdown(Shutdown::Write);
}

/// A complete request, written anew for the HTTP library
struct Taken {
    head: String,
    body: Vec<u8>,
}

impl Shared {
    fn let_in(self: Arc<Self>, mut client: TcpStream) {
        let _ = client.set_write_timeout(Some(self.config.send));
        if self.open.fetch_add(1, SeqCst) >= self.config.most_connections {
            drop(Slot(&self.open));
            refuse(
                &mut client,
                &Error::new(Code::Unavailable, "too many connections; try again soon"),
            );
            return;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().spawn(move || {
            let _slot = Slot(&me.open);
            match me.take(&mut client) {
                Ok(Some(taken)) => {
                    // The client may leave at any time. Then the connection
                    // inside ends too, and the run goes on.
                    let _ = me.pass_on(&mut client, &taken);
                }
                Ok(None) => {}
                Err(e) => {
                    refuse(&mut client, &e);
                    // Read for a moment what is still coming, or the client
                    // may lose the answer.
                    let since = Instant::now();
                    let _ = client.set_read_timeout(Some(Duration::from_millis(200)));
                    let mut buf = [0; 8192];
                    while since.elapsed() < Duration::from_secs(1)
                        && client.read(&mut buf).is_ok_and(|n| n > 0)
                    {}
                }
            }
        });
        if spawned.is_err() {
            self.open.fetch_sub(1, SeqCst);
        }
    }

    fn take(&self, client: &mut TcpStream) -> Result<Option<Taken>> {
        let until = Instant::now() + self.config.receive;
        let slow = || Error::new(Code::TooSlow, "the request took too long to arrive");
        let read = |all: &mut Vec<u8>, client: &mut TcpStream| -> Result<usize> {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(slow());
            }
            let _ = client.set_read_timeout(Some(left));
            let mut buf = [0; 8192];
            let n = client.read(&mut buf).map_err(|_| slow())?;
            all.extend_from_slice(&buf[..n]);
            Ok(n)
        };
        let mut all = Vec::new();
        let end = loop {
            let end = all.windows(4).position(|w| w == b"\r\n\r\n");
            if end.unwrap_or(all.len()) > MOST_HEAD {
                return Err(Error::new(Code::TooLarge, "the headers are too long"));
            }
            if let Some(end) = end {
                break end;
            }
            if read(&mut all, client)? == 0 {
                return Ok(None);
            }
        };
        let mut body = all.split_off(end + 4);
        all.truncate(end);
        let (head, length, asks_first) = self.check_head(&all)?;
        if length > self.config.most_body {
            return Err(Error::new(
                Code::TooLarge,
                format!("the body may have at most {} bytes", self.config.most_body),
            ));
        }
        if asks_first && body.len() < length {
            let _ = client.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        }
        while body.len() < length {
            if read(&mut body, client)? == 0 {
                return Ok(None);
            }
        }
        body.truncate(length);
        Ok(Some(Taken { head, body }))
    }

    /// Only plain requests with one clear meaning get through.
    fn check_head(&self, raw: &[u8]) -> Result<(String, usize, bool)> {
        let bad = |t: &str| Error::new(Code::Invalid, t);
        let text = std::str::from_utf8(raw)
            .ok()
            .filter(|t| t.is_ascii())
            .ok_or_else(|| bad("the headers must be ASCII"))?;
        let mut lines = text.split("\r\n");
        let first: Vec<_> = lines.next().unwrap_or("").split(' ').collect();
        let [method, path, "HTTP/1.1" | "HTTP/1.0"] = first[..] else {
            return Err(bad("this is not an HTTP/1.1 request"));
        };
        if !path.starts_with('/') || path.chars().any(|c| c.is_control()) {
            return Err(bad("the path is not valid"));
        }
        let mut head = format!("{method} {path} HTTP/1.1\r\n");
        let (mut length, mut asks_first, mut seen) = (None, false, Vec::new());
        for line in lines {
            let (name, value) = line
                .split_once(':')
                .ok_or_else(|| bad("a header has no colon"))?;
            let value = value.trim();
            let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_".contains(&b);
            if name.is_empty() || !name.bytes().all(plain) || value.chars().any(|c| c.is_control())
            {
                return Err(bad("a header is not valid"));
            }
            let name = name.to_ascii_lowercase();
            if seen.contains(&name) {
                return Err(bad("a header was sent twice"));
            }
            match name.as_str() {
                "transfer-encoding" => {
                    return Err(bad("send the body with a Content-Length"));
                }
                "content-length" => {
                    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(bad("the Content-Length is not valid"));
                    }
                    length = Some(value.parse().unwrap_or(usize::MAX));
                }
                "expect" => asks_first = value.eq_ignore_ascii_case("100-continue"),
                "connection" | "upgrade" | "keep-alive" | "te" | "trailer" | "x-langrad-door" => {}
                _ => head += &format!("{name}: {value}\r\n"),
            }
            seen.push(name);
            if seen.len() > MOST_HEADERS {
                return Err(Error::new(Code::TooLarge, "too many headers"));
            }
        }
        let length = length.unwrap_or(0);
        head += &format!(
            "content-length: {length}\r\nconnection: close\r\n{DOOR}: {}\r\n\r\n",
            self.token
        );
        Ok((head, length, asks_first))
    }

    fn pass_on(&self, client: &mut TcpStream, taken: &Taken) -> io::Result<()> {
        let mut inner = TcpStream::connect(self.inner)?;
        inner.write_all(taken.head.as_bytes())?;
        inner.write_all(&taken.body)?;
        let mut buf = [0; 8192];
        loop {
            let n = inner.read(&mut buf)?;
            if n == 0 {
                return client.shutdown(Shutdown::Write);
            }
            client.write_all(&buf[..n])?;
        }
    }

    fn answer(&self, mut request: Request) {
        if header(&request, DOOR) != Some(self.token.as_str()) {
            return;
        }
        let Ok(id) = random::<8>("req_") else { return };
        let mut body = Vec::new();
        let read = request.as_reader().read_to_end(&mut body);
        let reply = match read {
            Ok(_) => self.handle(&request, &body),
            Err(e) => Err(internal(e)),
        };
        match reply {
            Ok(Reply::Json(status, body, extra)) => send(request, &id, status, &body, &extra),
            Ok(Reply::Chat(who, run, usage)) => self.stream_chat(request, &id, &who, &run, usage),
            Ok(Reply::Events(who, run, after)) => {
                self.stream_events(request, &id, &who, &run, after)
            }
            Err(e) => {
                let mut extra = vec![];
                if e.code.retryable() {
                    let now = learn::now().unwrap_or(0);
                    let wait = e.reset.map_or(5, |r| (r - now).max(1));
                    extra.push(("Retry-After", wait.to_string()));
                }
                send(request, &id, e.code.status(), &e.json(&id), &extra);
            }
        }
    }

    /// A page of another website must not use this server through the browser
    /// of the person who runs it.
    fn check_sender(&self, r: &Request) -> Result<()> {
        let no = |t| Err(Error::new(Code::Forbidden, t));
        let host = header(r, "Host").unwrap_or("").to_lowercase();
        if !self.hosts.contains(&host) {
            return no("this server does not answer under that host name");
        }
        if header(r, "Origin").is_some()
            || header(r, "Sec-Fetch-Site").is_some_and(|s| s != "none" && s != "same-origin")
        {
            return no("requests from web pages are not allowed");
        }
        Ok(())
    }

    fn handle(&self, r: &Request, body: &[u8]) -> Result<Reply> {
        self.check_sender(r)?;
        let g = &self.gateway;
        let now = learn::now()?;
        let secret = header(r, "Authorization")
            .and_then(|a| a.split_once(' '))
            .filter(|(kind, _)| kind.eq_ignore_ascii_case("bearer"))
            .map(|(_, s)| s.trim())
            .ok_or_else(|| {
                Error::new(
                    Code::Unauthorized,
                    "send your key as \"Authorization: Bearer ...\"",
                )
            })?;
        let enter = |scope| g.store.enter(secret, Some(scope), now);
        let (path, query) = r.url().split_once('?').unwrap_or((r.url(), ""));
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let method = r.method().as_str();
        let json = |v| Ok(Reply::Json(200, v, vec![]));
        let known = match (method, &parts[..]) {
            ("GET", ["v1", "models"]) => {
                let who = enter(Scope::Models)?;
                params(query, &[])?;
                return json(models(g, &who)?);
            }
            ("GET", ["v1", "me", "pass"]) => {
                let who = enter(Scope::Usage)?;
                params(query, &[])?;
                return json(json!(g.billing.pass(&who.account, now)?));
            }
            ("GET", ["v1", "me", "usage"]) => {
                let who = enter(Scope::Usage)?;
                params(query, &[])?;
                return json(json!(g.billing.usage(&who.account, now)?));
            }
            ("GET", ["v1", "me", "receipts"]) => {
                let who = enter(Scope::Usage)?;
                let [after, limit] = params(query, &["after", "limit"])?[..] else {
                    return Err(internal("parameters"));
                };
                return json(receipts(g, &who, after, limit)?);
            }
            ("POST", ["v1", "chat", "completions"]) => {
                let who = enter(Scope::Run)?;
                let chat = json_body(r, body)?;
                if chat.stream_options.include_usage && !chat.stream {
                    return Err(Error::new(
                        Code::Invalid,
                        "stream_options needs \"stream\": true",
                    ));
                }
                let idem = header(r, "Idempotency-Key");
                let s = g.start(&who, "chat", idem, &chat, funding(r)?, now)?;
                if chat.stream {
                    // An answer that is gone is said before the stream begins.
                    g.readable(&who, &s.run)?;
                    return Ok(Reply::Chat(who, s.run, chat.stream_options.include_usage));
                }
                g.follow(&who, &s.run, 0, &mut |_| true)?;
                let run = g.run(&who, &s.run)?;
                if let Some(e) = run.problem() {
                    return Err(e);
                }
                let mut extra = vec![
                    ("X-Langrad-Run", run.id.clone()),
                    ("X-Langrad-Repeated", s.repeated.to_string()),
                ];
                if let Some(receipt) = run.receipt.as_ref().filter(|r| safe(r)) {
                    extra.push(("X-Langrad-Receipt", receipt.clone()));
                }
                let text = g.text(&who, &s.run)?;
                return Ok(Reply::Json(200, chat::whole(&run, &text), extra));
            }
            ("POST", ["v1", "runs"]) => {
                let who = enter(Scope::Run)?;
                let chat = json_body(r, body)?;
                if chat.stream || chat.stream_options.include_usage {
                    return Err(Error::new(
                        Code::Unsupported,
                        "a run has no field \"stream\"; read its events instead",
                    ));
                }
                let idem = header(r, "Idempotency-Key").ok_or_else(|| {
                    Error::new(
                        Code::Invalid,
                        "send an Idempotency-Key, so that a repeat does not start a second run",
                    )
                })?;
                let s = g.start(&who, "runs", Some(idem), &chat, funding(r)?, now)?;
                let extra = vec![("X-Langrad-Repeated", s.repeated.to_string())];
                return Ok(Reply::Json(202, shown(&g.run(&who, &s.run)?), extra));
            }
            ("GET", ["v1", "runs", id]) => {
                let who = enter(Scope::Run)?;
                params(query, &[])?;
                return json(shown(&g.run(&who, id)?));
            }
            ("POST", ["v1", "runs", id, "cancel"]) => {
                let who = enter(Scope::Run)?;
                return json(shown(&g.cancel(&who, id)?));
            }
            ("GET", ["v1", "runs", id, "events"]) => {
                let who = enter(Scope::Run)?;
                let after = params(query, &["after"])?[0].or(header(r, "Last-Event-ID"));
                let after = after.map_or(Ok(0), number)?;
                g.readable(&who, id)?;
                return Ok(Reply::Events(who, id.to_string(), after));
            }
            (
                _,
                ["v1", "models" | "runs"]
                | ["v1", "me", "pass" | "usage" | "receipts"]
                | ["v1", "chat", "completions"]
                | ["v1", "runs", _]
                | ["v1", "runs", _, "events" | "cancel"],
            ) => true,
            _ => false,
        };
        g.store.enter(secret, None, now)?;
        Err(if known {
            Error::new(Code::WrongMethod, "this path needs another method")
        } else {
            Error::new(Code::Missing, "there is no such path")
        })
    }

    fn stream_chat(&self, request: Request, id: &str, who: &Who, run: &str, usage: bool) {
        let g = &self.gateway;
        let Some((mut out, view)) = self.stream(request, id, who, run) else {
            return;
        };
        let mut say = |text: &str| write!(out, "{text}\n\n").and_then(|()| out.flush()).is_ok();
        let data = |v: Value| format!("data: {v}");
        let result = g.follow(who, run, 0, &mut |e| {
            let Some(e) = e else {
                return say(": still running");
            };
            match e.kind.as_str() {
                "start" => {
                    let first = json!({"role": "assistant", "content": ""});
                    say(&data(chat::piece(&view, first, None)))
                }
                "text" => {
                    let next = json!({"content": e.data["text"]});
                    say(&data(chat::piece(&view, next, None)))
                }
                _ => say(&last_part(g, who, run, id, usage)),
            }
        });
        if let Err(e) = result {
            say(&data(e.json(id)));
        }
    }

    fn stream_events(&self, request: Request, id: &str, who: &Who, run: &str, after: i64) {
        let Some((mut out, _)) = self.stream(request, id, who, run) else {
            return;
        };
        let mut give = |e: Option<&Event>| {
            match e {
                Some(e) => write!(
                    out,
                    "id: {}\nevent: {}\ndata: {}\n\n",
                    e.seq, e.kind, e.data
                ),
                None => write!(out, ": still running\n\n"),
            }
            .and_then(|()| out.flush())
            .is_ok()
        };
        if let Err(e) = self.gateway.follow(who, run, after, &mut give) {
            eprintln!("gateway: events of {run}: {e}");
        }
    }

    fn stream(
        &self,
        request: Request,
        id: &str,
        who: &Who,
        run: &str,
    ) -> Option<(Box<dyn Write + Send>, Run)> {
        let view = match self.gateway.run(who, run) {
            Ok(v) => v,
            Err(e) => {
                send(request, id, e.code.status(), &e.json(id), &[]);
                return None;
            }
        };
        let mut out = request.into_writer();
        write!(
            out,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
             X-Content-Type-Options: nosniff\r\nX-Request-Id: {id}\r\nX-Langrad-Run: {}\r\n\
             Connection: close\r\n\r\n",
            view.id
        )
        .ok()?;
        Some((out, view))
    }
}

/// `[DONE]` only follows a complete answer. After a problem there is an error
/// and no such mark.
fn last_part(g: &Gateway, who: &Who, run: &str, id: &str, usage: bool) -> String {
    let run = g.run(who, run).and_then(|r| r.problem().map_or(Ok(r), Err));
    let run = match run {
        Ok(run) => run,
        Err(e) => return format!("data: {}", e.json(id)),
    };
    let mut text = format!(
        "data: {}\n\n",
        chat::piece(&run, json!({}), run.finish.as_deref())
    );
    if usage {
        text += &format!("data: {}\n\n", chat::last_usage(&run));
    }
    text + "data: [DONE]"
}

enum Reply {
    Json(u16, Value, Vec<(&'static str, String)>),
    /// Stream a run in the chat format, with usage at the end or not
    Chat(Who, String, bool),
    Events(Who, String, i64),
}

fn header<'a>(r: &'a Request, name: &str) -> Option<&'a str> {
    r.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

/// Whether a text can be the value of a header
fn safe(text: &str) -> bool {
    text.len() <= 200 && text.bytes().all(|b| b.is_ascii_graphic())
}

fn send(request: Request, id: &str, status: u16, body: &Value, extra: &[(&str, String)]) {
    let mut response = Response::from_string(body.to_string()).with_status_code(status);
    let fixed = [
        ("Content-Type", "application/json"),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
        ("X-Request-Id", id),
    ];
    let extra = extra.iter().map(|(k, v)| (*k, v.as_str()));
    for (k, v) in fixed.into_iter().chain(extra) {
        if let Ok(h) = Header::from_bytes(k, v) {
            response.add_header(h);
        }
    }
    // A client that has left needs no answer.
    let _ = request.respond(response);
}

fn json_body(r: &Request, body: &[u8]) -> Result<crate::Chat> {
    let kind = header(r, "Content-Type").unwrap_or("");
    let kind = kind.split(';').next().unwrap_or("").trim();
    if !kind.eq_ignore_ascii_case("application/json") {
        return Err(Error::new(
            Code::Invalid,
            "send JSON with \"Content-Type: application/json\"",
        ));
    }
    parse(body)
}

/// `included_only`, or `paid_up_to=` and millionths of a dollar
fn funding(r: &Request) -> Result<Funding> {
    match header(r, "X-Langrad-Funding") {
        None | Some("included_only") => Ok(Funding::IncludedOnly),
        Some(v) => v
            .strip_prefix("paid_up_to=")
            .and_then(|n| n.parse().ok())
            .filter(|n| *n > 0)
            .map(Funding::PaidUpTo)
            .ok_or_else(|| {
                Error::new(
                    Code::Invalid,
                    "X-Langrad-Funding must be included_only, or paid_up_to= and millionths of a dollar",
                )
            }),
    }
}

fn params<'a>(query: &'a str, known: &[&str]) -> Result<Vec<Option<&'a str>>> {
    let mut found = vec![None; known.len()];
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match known.iter().position(|x| *x == k) {
            Some(i) if found[i].is_none() => found[i] = Some(v),
            _ => {
                return Err(Error::new(
                    Code::Invalid,
                    format!(
                        "the parameter \"{}\" is not known or was sent twice",
                        clip(k)
                    ),
                ));
            }
        }
    }
    Ok(found)
}

fn number(text: &str) -> Result<i64> {
    text.parse()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(|| Error::new(Code::Invalid, "this must be a whole number from 0"))
}

fn shown(run: &Run) -> Value {
    let mut v = json!(run);
    v["object"] = json!("run");
    v["events_url"] = json!(format!("/v1/runs/{}/events", run.id));
    v["cancel_url"] = json!(format!("/v1/runs/{}/cancel", run.id));
    v["events_kept_until"] = json!(run.finished.map(|f| f + crate::runs::KEEP));
    v
}

pub(crate) fn models(g: &Gateway, who: &Who) -> Result<Value> {
    let models = g.models(who)?;
    let mut data: Vec<Value> = models
        .iter()
        .map(|m| {
            let mut v = json!(m);
            v["id"] = json!(m.revision());
            v["object"] = json!("model");
            v["owned_by"] = json!(m.name.split('/').next());
            v
        })
        .collect();
    if !data.is_empty() {
        data.insert(
            0,
            json!({"id": AUTO, "object": "model", "created": 0, "owned_by": "langrad"}),
        );
    }
    Ok(json!({"object": "list", "data": data}))
}

fn receipts(g: &Gateway, who: &Who, after: Option<&str>, limit: Option<&str>) -> Result<Value> {
    let limit = limit.map_or(Ok(20), number)?;
    if !(1..=100).contains(&limit) {
        return Err(Error::new(Code::Invalid, "limit must be 1 to 100"));
    }
    if after.is_some_and(|a| !safe(a)) {
        return Err(Error::new(
            Code::Invalid,
            "after must be the id of a receipt",
        ));
    }
    // One more than asked tells whether there is another page.
    let mut list = g.billing.receipts(&who.account, after, limit as u32 + 1)?;
    let more = list.len() > limit as usize;
    list.truncate(limit as usize);
    Ok(json!({
        "object": "list",
        "data": list,
        "has_more": more,
        "next_after": if more { list.last().map(|r| r.id.clone()) } else { None },
    }))
}

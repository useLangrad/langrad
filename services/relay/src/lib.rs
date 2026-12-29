//! Passes sealed messages between a computer and its paired browsers.
//!
//! The relay sees which computer a message is for, how long it is and when it
//! comes, never what it says. Everything is in memory; nothing is written to
//! disk, and the log has no addresses, names or content.

mod limits;
mod rooms;

pub use limits::Limits;
pub use rooms::{Why, address_of};

use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{
        FromRequestParts, Request, State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use futures_util::{SinkExt, StreamExt};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use limits::{Bucket, Guests, Place};
use rooms::{Computer, Hello, Inbox, Item, Member, Outbox, Rooms, Waiting};
use serde_json::json;
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Mutex as Turn, OwnedSemaphorePermit, Semaphore, watch},
    task::JoinHandle,
    time::{interval, sleep, timeout},
};

const SESSION: &str = "x-langrad-session";
const NUMBER: &str = "x-langrad-number";

pub struct Config {
    pub listen: SocketAddr,
    pub origins: Vec<String>,
    pub behind_proxy: bool,
    pub limits: Limits,
}

struct Relay {
    origins: Vec<String>,
    behind_proxy: bool,
    limits: Limits,
    rooms: Arc<Rooms>,
    guests: Arc<Guests>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    stopping: watch::Sender<bool>,
}

/// A browser that uses plain HTTP requests because WebSockets are blocked
struct Session {
    member: Member,
    out: Outbox,
    inbox: Turn<Delivery>,
    /// Number of the last message that was passed on, and the speed limit
    sent: Turn<(u64, Speed)>,
    heard: Mutex<Instant>,
    _place: Place,
}

struct Delivery {
    inbox: Inbox,
    /// Handed out, but the browser has not said that it arrived
    unsure: Vec<(u64, Waiting)>,
    last: u64,
}

struct Speed {
    messages: Bucket,
    bytes: Bucket,
}

impl Speed {
    fn new(l: &Limits, times: u32) -> Self {
        let now = Instant::now();
        let bucket = |speed: u32| Bucket::new(speed * times, speed * times * 2, now);
        Self {
            messages: bucket(l.messages),
            bytes: bucket(l.bytes),
        }
    }

    fn take(&mut self, bytes: usize) -> Result<(), Duration> {
        let now = Instant::now();
        self.messages.take(1, now)?;
        self.bytes.take(bytes, now)
    }

    async fn wait(&mut self, bytes: usize) {
        while let Err(more) = self.take(bytes) {
            sleep(more).await;
        }
    }
}

pub struct Running {
    pub address: SocketAddr,
    relay: Arc<Relay>,
    places: Arc<Semaphore>,
    listening: JoinHandle<()>,
}

impl Running {
    /// Tell everybody, and wait a moment until they are gone.
    pub async fn stop(self) {
        self.relay.stopping.send_replace(true);
        self.relay.rooms.close_all();
        let most = self.relay.limits.connections as u32;
        let gone = async {
            let _ = self.listening.await;
            let _ = self.places.acquire_many(most).await;
        };
        let _ = timeout(Duration::from_secs(5), gone).await;
    }

    /// Bytes that wait to be delivered
    pub fn waiting(&self) -> usize {
        self.relay
            .rooms
            .waiting
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn log(what: &str) {
    eprintln!("{what}");
}

pub async fn start(config: Config) -> Result<Running> {
    for o in &config.origins {
        let host = o
            .strip_prefix("https://")
            .or_else(|| o.strip_prefix("http://"));
        ensure!(
            host.is_some_and(|h| !h.is_empty() && !h.contains(['/', '*', ' ', '?', '#'])),
            "{o} is not the address of a web page; write it like https://example.org"
        );
    }
    ensure!(
        (1..=100_000).contains(&config.limits.connections),
        "connections must be from 1 to 100000"
    );
    let listener = TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("listening on {}", config.listen))?;
    let address = listener.local_addr()?;
    let places = Arc::new(Semaphore::new(config.limits.connections));
    let relay = Arc::new(Relay {
        origins: config.origins,
        behind_proxy: config.behind_proxy,
        guests: Guests::new(config.limits.clone()),
        limits: config.limits,
        rooms: Arc::default(),
        sessions: Mutex::default(),
        stopping: watch::Sender::new(false),
    });
    let listening = tokio::spawn(accept(listener, relay.clone(), places.clone()));
    tokio::spawn(clean(relay.clone()));
    Ok(Running {
        address,
        relay,
        places,
        listening,
    })
}

async fn stopped(stopping: &mut watch::Receiver<bool>) {
    let _ = stopping.wait_for(|s| *s).await;
}

/// End what ran out of time.
async fn clean(relay: Arc<Relay>) {
    let mut stopping = relay.stopping.subscribe();
    let mut second = interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = second.tick() => {}
            () = stopped(&mut stopping) => {
                relay.sessions.lock().unwrap().clear();
                return;
            }
        }
        relay.rooms.clean();
        let most = relay.limits.silence;
        let old = |s: &Session| s.heard.lock().unwrap().elapsed() > most;
        let silent: Vec<_> = {
            let mut all = relay.sessions.lock().unwrap();
            all.extract_if(|_, s| old(s)).collect()
        };
        for (_, s) in silent {
            s.out.close(Why::Silent);
        }
    }
}

async fn accept(listener: TcpListener, relay: Arc<Relay>, places: Arc<Semaphore>) {
    let app = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/connect", get(connect))
        .route("/v1/open", post(open))
        .route("/v1/send", post(send))
        .route("/v1/receive", post(receive))
        .route("/v1/close", post(close))
        .fallback(|| async { (StatusCode::NOT_FOUND, "not found") })
        .layer(middleware::from_fn_with_state(relay.clone(), guard))
        .with_state(relay.clone());
    let mut stopping = relay.stopping.subscribe();
    loop {
        let (stream, from) = tokio::select! {
            a = listener.accept() => match a {
                Ok(a) => a,
                Err(_) => {
                    log("a connection could not be accepted");
                    sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            () = stopped(&mut stopping) => return,
        };
        let guest = match relay.behind_proxy {
            true => Ok(None),
            false => relay.guests.enter(from.ip()).map(Some).ok_or(()),
        };
        let place = places.clone().try_acquire_owned();
        let (Ok(guest), Ok(place)) = (guest, place) else {
            refuse(&stream);
            continue;
        };
        let app = app.clone();
        let mut stopping = relay.stopping.subscribe();
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            let caller = Caller {
                address: from.ip(),
                _place: Arc::new((guest, place)),
            };
            let app = app.layer(axum::Extension(caller));
            let work = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .max_buf_size(16 * 1024)
                .serve_connection(TokioIo::new(stream), TowerToHyperService::new(app))
                .with_upgrades();
            tokio::pin!(work);
            tokio::select! {
                _ = work.as_mut() => return,
                () = stopped(&mut stopping) => work.as_mut().graceful_shutdown(),
            }
            let _ = work.await;
        });
    }
}

/// Who makes a request. Holds the connection's place, also after it became a
/// WebSocket.
#[derive(Clone)]
struct Caller {
    address: IpAddr,
    _place: Arc<(Option<Place>, OwnedSemaphorePermit)>,
}

fn caller(request: &Request) -> Caller {
    request
        .extensions()
        .get::<Caller>()
        .expect("always set")
        .clone()
}

fn refuse(stream: &TcpStream) {
    let _ = stream.try_write(
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nRetry-After: 30\r\nConnection: close\r\n\r\n",
    );
}

impl IntoResponse for Why {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Origin => StatusCode::FORBIDDEN,
            Self::NoRoom => StatusCode::NOT_FOUND,
            Self::TooMany => StatusCode::TOO_MANY_REQUESTS,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Wrong => StatusCode::BAD_REQUEST,
            Self::Away | Self::Stopping => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::GONE,
        };
        (status, axum::Json(self.body())).into_response()
    }
}

impl Why {
    fn body(self) -> serde_json::Value {
        let (name, text) = self.text();
        json!({"error": name, "message": text})
    }
}

/// Runs before every request: who may ask at all, and how often.
async fn guard(State(relay): State<Arc<Relay>>, mut request: Request, next: Next) -> Response {
    let mut caller = caller(&request);
    let headers = request.headers();
    if relay.behind_proxy {
        // Only the last part was written by the proxy itself.
        let list = headers.get_all("x-forwarded-for").iter().next_back();
        let last = list
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next());
        match last.and_then(|a| a.trim().parse().ok()) {
            Some(a) => caller.address = a,
            None if request.uri().path() == "/health" => {}
            None => return Why::Wrong.into_response(),
        }
    }
    if !relay.guests.request(caller.address) {
        return Why::TooMany.into_response();
    }
    // Browsers always name the page that asks; programs do not.
    let origin = headers.get(header::ORIGIN).cloned();
    if let Some(o) = &origin
        && !relay.origins.iter().any(|known| known.as_bytes() == o)
    {
        return Why::Origin.into_response();
    }
    request.extensions_mut().insert(caller);
    let mut response = if request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    let h = response.headers_mut();
    let mut set = |name, value| h.insert(name, HeaderValue::from_static(value));
    set(header::CACHE_CONTROL, "no-store");
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::VARY, "Origin");
    if let Some(origin) = origin {
        set(header::ACCESS_CONTROL_ALLOW_METHODS, "POST");
        set(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            "content-type, x-langrad-session, x-langrad-number",
        );
        set(header::ACCESS_CONTROL_MAX_AGE, "600");
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    response
}

async fn connect(State(relay): State<Arc<Relay>>, request: Request) -> Response {
    let caller = caller(&request);
    let place = match relay.behind_proxy {
        true => match relay.guests.enter(caller.address) {
            None => return Why::TooMany.into_response(),
            place => place,
        },
        // Already counted when the connection was made.
        false => None,
    };
    let (mut parts, _) = request.into_parts();
    let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &relay).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    let most = relay.limits.message + 4;
    upgrade
        .max_message_size(most)
        .max_frame_size(most)
        .max_write_buffer_size(most * 4)
        .on_upgrade(move |mut socket| async move {
            // Named as a whole, so that its place is kept until the end too.
            let _kept = (place, &caller);
            let why = talk(&relay, &mut socket, caller.address).await;
            log(match why {
                Why::Left => "a connection was closed",
                _ => why.text().1,
            });
            let (_, text) = why.text();
            let frame = CloseFrame {
                code: why.code(),
                reason: text.into(),
            };
            let end = async {
                let _ = socket.send(Message::Close(Some(frame))).await;
                // The other side answers a close; then nothing is cut off.
                while let Some(Ok(_)) = socket.recv().await {}
            };
            let _ = timeout(Duration::from_secs(2), end).await;
        })
}

enum Peer {
    Computer(Computer),
    Browser(Member),
}

async fn talk(relay: &Relay, socket: &mut WebSocket, from: IpAddr) -> Why {
    let hello = match timeout(relay.limits.hello, socket.recv()).await {
        Err(_) => return Why::Silent,
        Ok(Some(Ok(Message::Text(t)))) => match serde_json::from_str::<Hello>(&t) {
            Ok(h) => h,
            Err(_) => return Why::Wrong,
        },
        Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) => return Why::Left,
        Ok(Some(Ok(_))) => return Why::Wrong,
    };
    if *relay.stopping.borrow() {
        return Why::Stopping;
    }
    let limits = &relay.limits;
    let (out, mut inbox) = Outbox::new(limits, &relay.rooms.waiting);
    let (peer, times) = match &hello {
        Hello::Secret(secret) => match relay.rooms.open(secret, out) {
            Ok(c) => {
                log("a computer connected");
                (Peer::Computer(c), limits.browsers as u32)
            }
            Err(why) => return why,
        },
        _ => match relay.rooms.join(limits, &hello, from, out) {
            Ok(m) => {
                log("a browser connected");
                (Peer::Browser(m), 1)
            }
            Err(why) => return why,
        },
    };
    let (mut to, mut from) = socket.split();
    let mut end = inbox.end.clone();
    let read = async {
        let mut speed = Speed::new(limits, times);
        loop {
            let message = match timeout(limits.silence, from.next()).await {
                Err(_) => return Why::Silent,
                Ok(None) => return Why::Left,
                Ok(Some(Err(e))) => {
                    let text = e.to_string();
                    let large = text.contains("too long") || text.contains("too large");
                    return if large { Why::TooLarge } else { Why::Left };
                }
                Ok(Some(Ok(m))) => m,
            };
            let done = match (&peer, message) {
                (_, Message::Close(_)) => return Why::Left,
                (_, Message::Ping(p) | Message::Pong(p)) => {
                    speed.wait(p.len()).await;
                    continue;
                }
                // Too fast is not refused, only read more slowly.
                (Peer::Browser(m), Message::Binary(b)) => {
                    speed.wait(b.len()).await;
                    m.send(limits, &b).await
                }
                (Peer::Computer(c), Message::Binary(b)) => {
                    speed.wait(b.len()).await;
                    c.send(limits, b).await
                }
                (Peer::Computer(c), Message::Text(t)) => {
                    speed.wait(t.len()).await;
                    c.order(limits, &t)
                }
                (Peer::Browser(_), Message::Text(_)) => Err(Why::Wrong),
            };
            if let Err(why) = done {
                return why;
            }
        }
    };
    let write = async {
        let mut ping = interval(limits.silence / 3);
        loop {
            let (message, since) = tokio::select! {
                w = inbox.from.recv() => match w {
                    Some(w) => (sealed_or_text(&w.item), w.since),
                    None => return Why::Left,
                },
                _ = ping.tick() => (Message::Ping(Bytes::new()), Instant::now()),
            };
            let left = limits.delivery.saturating_sub(since.elapsed());
            match timeout(left, to.send(message)).await {
                Err(_) => return Why::TooSlow,
                Ok(Err(_)) => return Why::Left,
                Ok(Ok(())) => {}
            }
        }
    };
    tokio::select! {
        // Whoever is removed gets nothing more, whatever still waits.
        biased;
        why = ended(&mut end) => why,
        why = write => why,
        why = read => why,
    }
}

async fn ended(end: &mut watch::Receiver<Option<Why>>) -> Why {
    match end.wait_for(Option::is_some).await {
        Ok(why) => why.expect("just checked"),
        Err(_) => Why::Left,
    }
}

fn sealed_or_text(item: &Item) -> Message {
    match item {
        Item::Text(t) => Message::Text(t.as_str().into()),
        Item::Sealed(b) => Message::Binary(b.clone()),
    }
}

async fn body(relay: &Relay, body: Body) -> Result<Bytes, Why> {
    let read = to_bytes(body, relay.limits.message);
    match timeout(relay.limits.hello, read).await {
        Err(_) => Err(Why::Silent),
        Ok(Err(_)) => Err(Why::TooLarge),
        Ok(Ok(b)) => Ok(b),
    }
}

fn session(relay: &Relay, headers: &HeaderMap) -> Result<Arc<Session>, Why> {
    let name = headers.get(SESSION).and_then(|v| v.to_str().ok());
    let name = name.ok_or(Why::Wrong)?;
    let s = relay.sessions.lock().unwrap().get(name).cloned();
    let s = s.ok_or(Why::Left)?;
    *s.heard.lock().unwrap() = Instant::now();
    Ok(s)
}

fn number(headers: &HeaderMap) -> Result<u64, Why> {
    let n = headers.get(NUMBER).and_then(|v| v.to_str().ok());
    n.and_then(|n| n.parse().ok()).ok_or(Why::Wrong)
}

async fn open(State(relay): State<Arc<Relay>>, request: Request) -> Result<Response, Why> {
    let address = caller(&request).address;
    let text = body(&relay, request.into_body()).await?;
    let hello: Hello = serde_json::from_slice(&text).map_err(|_| Why::Wrong)?;
    let place = relay.guests.enter(address).ok_or(Why::TooMany)?;
    if *relay.stopping.borrow() {
        return Err(Why::Stopping);
    }
    let (out, inbox) = Outbox::new(&relay.limits, &relay.rooms.waiting);
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| Why::Stopping)?;
    let name: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let member = relay
        .rooms
        .join(&relay.limits, &hello, address, out.clone())?;
    let session = Session {
        member,
        out,
        inbox: Turn::new(Delivery {
            inbox,
            unsure: Vec::new(),
            last: 0,
        }),
        sent: Turn::new((0, Speed::new(&relay.limits, 1))),
        heard: Mutex::new(Instant::now()),
        _place: place,
    };
    let answer = axum::Json(json!({"session": name}));
    let mut all = relay.sessions.lock().unwrap();
    if all.len() >= relay.limits.connections {
        return Err(Why::TooMany);
    }
    all.insert(name, Arc::new(session));
    log("a browser connected without a WebSocket");
    Ok(answer.into_response())
}

/// Messages are numbered from 1, so sending one again after a lost answer
/// does not deliver it twice.
async fn send(State(relay): State<Arc<Relay>>, request: Request) -> Result<StatusCode, Why> {
    let s = session(&relay, request.headers())?;
    let n = number(request.headers())?;
    let message = body(&relay, request.into_body()).await?;
    let mut sent = s.sent.lock().await;
    if n <= sent.0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    if n != sent.0 + 1 {
        return Err(Why::Wrong);
    }
    if sent.1.take(message.len()).is_err() {
        return Err(Why::TooMany);
    }
    if let Some(why) = s.out.ended() {
        return Err(why);
    }
    s.member.send(&relay.limits, &message).await?;
    sent.0 = n;
    Ok(StatusCode::NO_CONTENT)
}

/// Waits for messages. The number says which one arrived last; those after it
/// are given again.
async fn receive(State(relay): State<Arc<Relay>>, request: Request) -> Result<Response, Why> {
    let s = session(&relay, request.headers())?;
    let got = number(request.headers())?;
    // A second request means that the first one was given up.
    let wait = timeout(relay.limits.poll + Duration::from_secs(5), s.inbox.lock());
    let mut d = wait.await.map_err(|_| Why::TooMany)?;
    let d = &mut *d;
    if got > d.last {
        return Err(Why::Wrong);
    }
    d.unsure.retain(|(n, _)| *n > got);
    let mut end = d.inbox.end.clone();
    if d.unsure.is_empty() {
        let first = tokio::select! {
            biased;
            why = ended(&mut end) => return Err(forget(&relay, &s, why)),
            w = d.inbox.from.recv() => w,
            () = sleep(relay.limits.poll) => None,
        };
        let mut next = first;
        while let Some(w) = next {
            d.last += 1;
            d.unsure.push((d.last, w));
            next = d.inbox.from.try_recv().ok();
        }
    }
    if let Some(why) = *end.borrow() {
        return Err(forget(&relay, &s, why));
    }
    let messages: Vec<_> = d
        .unsure
        .iter()
        .map(|(n, w)| match &w.item {
            Item::Text(t) => json!({"number": n, "text": t}),
            Item::Sealed(b) => json!({"number": n, "sealed": BASE64_STANDARD.encode(b)}),
        })
        .collect();
    Ok(axum::Json(json!({ "messages": messages })).into_response())
}

fn forget(relay: &Relay, s: &Arc<Session>, why: Why) -> Why {
    let mut all = relay.sessions.lock().unwrap();
    all.retain(|_, other| !Arc::ptr_eq(s, other));
    why
}

async fn close(State(relay): State<Arc<Relay>>, headers: HeaderMap) -> Result<StatusCode, Why> {
    let s = session(&relay, &headers)?;
    s.out.close(Why::Left);
    forget(&relay, &s, Why::Left);
    Ok(StatusCode::NO_CONTENT)
}

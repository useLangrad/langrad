//! Lets paired browsers use Langrad on this computer from elsewhere.
//!
//! This computer opens one connection to a relay and never waits for visitors
//! itself. The relay carries sealed messages it cannot read. A paired browser
//! can ask for the few things in [`OFFERED`], and what it asks for is done by
//! the window's own program on this computer.

use crate::{app::devices, corrections::private_file, halt};
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use code::change::Changes;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};
use sync::{Devices, Link, Need, Pairing};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};

#[derive(Subcommand)]
pub enum Command {
    /// Let paired browsers reach this computer while Langrad is open
    On {
        /// Address of the relay, such as wss://relay.example.org. Needed the
        /// first time; Langrad has none of its own.
        #[arg(long)]
        relay: Option<String>,
    },
    /// End all connections from elsewhere, and make no new ones
    Off,
    /// Show whether browsers can reach this computer
    Status,
}

/// What a paired browser can ask for. `devices::may` decides which of these
/// this browser may use; everything else stays on the computer.
const OFFERED: [&str; 10] = [
    "who", "models", "workers", "chats", "open", "language", "changes", "send", "repair", "stop",
];
/// Also offered, and answered here
const STATE: &str = "state";
const PROGRESS: &str = "progress";
const STOP_ALL: &str = "stop-everything";

const PLACE: &str = "your computer";
const NOT_SET_UP: &str = "remote access is not set up: Langrad has no relay of its own. \
     Start one (see docs/remote-access.md), then: langrad remote on --relay wss://ITS-ADDRESS";

/// Requests of one browser at the same time
const AT_ONCE: usize = 4;
/// Largest request, and largest answer that is passed on
const MOST_ASKED: usize = 512 * 1024;
const MOST_ANSWER: u64 = 16 * 1024 * 1024;
const PIECE: usize = 128 * 1024;
/// What is kept of each job for browsers that come back
const MOST_KEPT: usize = 512 * 1024;
const JOBS_KEPT: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Settings {
    on: bool,
    relay: String,
}

impl Settings {
    fn read(home: &Path) -> Result<Self> {
        match fs::read_to_string(home.join("remote.json")) {
            Ok(text) => serde_json::from_str(&text)
                .context("remote.json is damaged; run `langrad remote off`, then turn it on again"),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("reading remote.json"),
        }
    }

    fn save(&self, home: &Path) -> Result<()> {
        write_whole(home, "remote.json", &serde_json::to_string(self)?)
    }
}

/// Readers see the old text or the new one, never a part.
fn write_whole(home: &Path, name: &str, text: &str) -> Result<()> {
    let new = home.join(format!("{name}.{}.new", std::process::id()));
    private_file(&new, true)?.write_all(text.as_bytes())?;
    fs::rename(&new, home.join(name)).with_context(|| format!("saving {name}"))
}

/// Where a relay is
#[derive(Debug, Clone, PartialEq)]
struct Relay {
    sealed: bool,
    host: String,
    port: u16,
    path: String,
}

impl Relay {
    fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        ensure!(!text.is_empty(), NOT_SET_UP);
        let wrong = || {
            format!("{text} is not the address of a relay; write it like wss://relay.example.org")
        };
        let (kind, rest) = text.split_once("://").with_context(wrong)?;
        let sealed = match kind {
            "wss" | "https" => true,
            "ws" | "http" => false,
            _ => bail!(wrong()),
        };
        let odd =
            |c: char| c.is_whitespace() || c.is_control() || matches!(c, '@' | '?' | '#' | '\\');
        ensure!(rest.is_ascii() && !rest.contains(odd), wrong());
        let (place, path) = match rest.find('/') {
            Some(at) => (&rest[..at], rest[at..].trim_end_matches('/')),
            None => (rest, ""),
        };
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => {
                (host, port.parse().ok().with_context(wrong)?)
            }
            _ => (place, if sealed { 443 } else { 80 }),
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        ensure!(!host.is_empty() && port != 0, wrong());
        ensure!(
            sealed || matches!(host, "127.0.0.1" | "::1" | "localhost"),
            "a relay on another computer needs an address that starts with wss://"
        );
        Ok(Self {
            sealed,
            host: host.into(),
            port,
            path: path.into(),
        })
    }

    fn url(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let kind = if self.sealed { "wss" } else { "ws" };
        format!("{kind}://{host}:{}{}/v1/connect", self.port, self.path)
    }
}

pub fn run(home: &Path, command: Command, as_json: bool) -> Result<()> {
    let done = match command {
        Command::On { relay } => turn_on(home, relay.as_deref())?,
        Command::Off => turn_off(home)?,
        Command::Status => status(home)?,
    };
    if as_json {
        println!("{done}");
    } else {
        println!("{}", done["text"].as_str().unwrap_or_default());
    }
    Ok(())
}

/// For the window: `remote`, `remote-on` with a `relay`, and `remote-off`.
/// Must never be reached from a paired browser.
pub fn command(home: &Path, name: &str, body: &Value) -> Result<Value> {
    match name {
        "remote" => status(home),
        "remote-on" => turn_on(home, body["relay"].as_str()),
        "remote-off" => turn_off(home),
        _ => bail!("not found"),
    }
}

fn turn_on(home: &Path, relay: Option<&str>) -> Result<Value> {
    let relay = match relay {
        Some(r) => r.trim().to_string(),
        None => Settings::read(home)?.relay,
    };
    Relay::parse(&relay)?;
    Settings { on: true, relay }.save(home)?;
    status(home)
}

/// Works also when the settings are damaged.
fn turn_off(home: &Path) -> Result<Value> {
    let relay = Settings::read(home).unwrap_or_default().relay;
    Settings { on: false, relay }.save(home)?;
    status(home)
}

fn lock(home: &Path) -> Result<fs::File> {
    private_file(&home.join("remote.lock"), true)
}

fn status(home: &Path) -> Result<Value> {
    let s = Settings::read(home)?;
    // Whoever keeps the connection holds this lock.
    let open = lock(home)?.try_lock().is_err();
    let last: Value = fs::read_to_string(home.join("remote-status.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let known = open && last["relay"] == json!(s.relay);
    let connected = s.on && known && last["connected"] == json!(true);
    let text = if s.relay.is_empty() {
        NOT_SET_UP.to_string()
    } else if !s.on {
        "remote access is off".into()
    } else if halted(home) {
        "remote access is on, but everything is stopped. To allow work again: langrad resume".into()
    } else if !open {
        "remote access is on, but Langrad is not open. Open it with: langrad app".into()
    } else if connected {
        format!(
            "paired browsers can reach this computer through {}. Their work happens here, on this computer",
            s.relay
        )
    } else {
        let why = last["why"].as_str().filter(|_| known);
        format!(
            "connecting to {}: {}",
            s.relay,
            why.unwrap_or("not yet tried")
        )
    };
    Ok(
        json!({"on": s.on, "relay": s.relay, "set_up": !s.relay.is_empty(), "open": open,
              "connected": connected, "browsers": if connected { last["browsers"].clone() } else { json!(0) },
              "text": text}),
    )
}

fn halted(home: &Path) -> bool {
    home.join("stopped").exists()
}

/// The window's program on this computer, which does the work
#[derive(Clone)]
pub struct Window {
    /// Such as 127.0.0.1:4711
    pub address: String,
    pub key: String,
}

/// Keep the connection for as long as this program runs and the user leaves it
/// on. Does nothing until then, and nothing at all without a relay.
pub fn start(home: &Path, window: Window) {
    let (home, end) = (home.to_path_buf(), Arc::new(AtomicBool::new(false)));
    std::thread::spawn(move || {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        Keeper::new(home, window, roots, end).keep();
    });
}

struct Keeper {
    home: PathBuf,
    window: Window,
    roots: RootCertStore,
    end: Arc<AtomicBool>,
    jobs: Jobs,
    told: Value,
}

/// How long to wait before each new try
struct Patience {
    seconds: u64,
}

impl Patience {
    const MOST: u64 = 60;

    /// Longer each time, and never the same for all computers at once.
    fn next(&mut self) -> Duration {
        let base = self.seconds * 1000;
        self.seconds = (self.seconds * 2).min(Self::MOST);
        let mut r = [0; 2];
        let _ = getrandom::fill(&mut r);
        Duration::from_millis(base + u64::from(u16::from_le_bytes(r)) * base / 131_072)
    }
}

impl Keeper {
    fn new(home: PathBuf, window: Window, roots: RootCertStore, end: Arc<AtomicBool>) -> Self {
        Self {
            jobs: Jobs {
                all: Arc::default(),
                window: window.clone(),
            },
            home,
            window,
            roots,
            end,
            told: Value::Null,
        }
    }

    /// The relay to use now, if the user wants one
    fn wanted(&self) -> Option<String> {
        let s = Settings::read(&self.home).ok()?;
        (s.on && !s.relay.is_empty() && !halted(&self.home) && !self.end.load(Relaxed))
            .then_some(s.relay)
    }

    fn tell(&mut self, relay: &str, connected: bool, why: &str, browsers: usize) {
        let now = json!({"relay": relay, "connected": connected, "why": why, "browsers": browsers});
        if now != self.told
            && write_whole(&self.home, "remote-status.json", &now.to_string()).is_ok()
        {
            self.told = now;
        }
    }

    fn keep(&mut self) {
        let pause = Duration::from_millis(250);
        // A second window waits here until the first one is closed.
        let _one = loop {
            if self.end.load(Relaxed) {
                return;
            }
            match lock(&self.home) {
                Ok(f) if f.try_lock().is_ok() => break f,
                _ => std::thread::sleep(pause),
            }
        };
        let mut patience = Patience { seconds: 1 };
        while !self.end.load(Relaxed) {
            let Some(relay) = self.wanted() else {
                self.jobs.end_all();
                self.tell("", false, "off", 0);
                patience.seconds = 1;
                std::thread::sleep(pause);
                continue;
            };
            self.tell(&relay, false, "connecting", 0);
            let began = Instant::now();
            let why = match self.session(&relay) {
                Ok(()) => continue,
                Err(e) => format!("{e:#}"),
            };
            if began.elapsed() > Duration::from_secs(60) {
                patience.seconds = 1;
            }
            self.tell(&relay, false, &format!("{why}; trying again"), 0);
            let next = Instant::now() + patience.next();
            while Instant::now() < next && self.wanted().as_deref() == Some(&relay) {
                self.jobs.end_revoked(&self.home);
                std::thread::sleep(pause);
            }
        }
        self.jobs.end_all();
    }

    /// One connection, from start to end. `Ok` if the user no longer wants it.
    fn session(&mut self, relay: &str) -> Result<()> {
        let devices = Devices::open(&self.home)?;
        let mut line = Line::connect(&Relay::parse(relay)?, &self.roots)?;
        let secret = devices.address()?.secret;
        line.push(Message::text(json!({ "secret": secret }).to_string()))?;
        let (to, from) = sync_channel(32);
        let mut s = Session {
            home: self.home.clone(),
            window: self.window.clone(),
            devices,
            line,
            visitors: HashMap::new(),
            room: None,
            jobs: self.jobs.clone(),
            to,
            from,
            ready: false,
            stop_all: None,
        };
        let end = self.serve(&mut s, relay);
        // Nobody waits for the user's yes any more.
        for channel in s.visitors.keys().copied().collect::<Vec<_>>() {
            s.forget(channel)?;
        }
        end
    }

    fn serve(&mut self, s: &mut Session, relay: &str) -> Result<()> {
        let (mut checked, mut heard) = (Instant::now(), Instant::now());
        loop {
            // Waits a moment for the first message, then takes what is there.
            for _ in 0..64 {
                let Some(message) = s.line.read()? else { break };
                heard = Instant::now();
                s.receive(message)?;
            }
            ensure!(
                heard.elapsed() < Duration::from_secs(90),
                "the relay is silent"
            );
            s.pass_on()?;
            if checked.elapsed() > Duration::from_millis(250) {
                checked = Instant::now();
                if self.wanted().as_deref() != Some(relay) {
                    s.line.close();
                    return Ok(());
                }
                s.check()?;
                self.jobs.end_revoked(&self.home);
                let browsers = s.open_links();
                let (ready, why) = (s.ready, if s.ready { "" } else { "connecting" });
                self.tell(relay, ready, why, browsers);
            }
        }
    }
}

/// A connection with or without TLS, read with a short limit so that one
/// thread can also write and look at the clock.
enum Stream {
    Plain(TcpStream),
    Sealed(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Stream {
    fn tcp(&mut self) -> &TcpStream {
        match self {
            Self::Plain(s) => s,
            Self::Sealed(s) => &s.sock,
        }
    }
}

/// Windows has its own word for "nothing yet".
fn nothing_yet<T>(r: std::io::Result<T>) -> std::io::Result<T> {
    r.map_err(|e| match e.kind() {
        ErrorKind::TimedOut => ErrorKind::WouldBlock.into(),
        _ => e,
    })
}

impl Read for Stream {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        nothing_yet(match self {
            Self::Plain(s) => s.read(to),
            Self::Sealed(s) => s.read(to),
        })
    }
}

impl Write for Stream {
    fn write(&mut self, from: &[u8]) -> std::io::Result<usize> {
        nothing_yet(match self {
            Self::Plain(s) => s.write(from),
            Self::Sealed(s) => s.write(from),
        })
    }

    fn flush(&mut self) -> std::io::Result<()> {
        nothing_yet(match self {
            Self::Plain(s) => s.flush(),
            Self::Sealed(s) => s.flush(),
        })
    }
}

struct Line {
    socket: WebSocket<Stream>,
    /// Everything given to the socket has left this computer
    empty: bool,
}

impl Line {
    fn connect(relay: &Relay, roots: &RootCertStore) -> Result<Self> {
        let limit = Duration::from_secs(10);
        let mut last = None;
        let places = (relay.host.as_str(), relay.port)
            .to_socket_addrs()
            .with_context(|| format!("{} was not found", relay.host))?;
        for place in places.take(4) {
            match TcpStream::connect_timeout(&place, limit) {
                Ok(s) => {
                    last = Some(Ok(s));
                    break;
                }
                Err(e) => last = Some(Err(e)),
            }
        }
        let stream = last
            .with_context(|| format!("{} was not found", relay.host))?
            .context("the relay does not answer")?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(limit))?;
        stream.set_write_timeout(Some(limit))?;
        let stream = if relay.sealed {
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()?
                .with_root_certificates(roots.clone())
                .with_no_client_auth();
            let name = ServerName::try_from(relay.host.clone())?;
            let connection = ClientConnection::new(Arc::new(config), name)?;
            Stream::Sealed(Box::new(StreamOwned::new(connection, stream)))
        } else {
            Stream::Plain(stream)
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(64 * 1024))
            .max_frame_size(Some(64 * 1024));
        // Redirects are not followed: only the address the user gave counts.
        let (mut socket, _) =
            tungstenite::client::client_with_config(relay.url(), stream, Some(config))
                .map_err(|e| anyhow::anyhow!("the relay refused the connection: {e}"))?;
        // On the socket itself: Windows does not pass this on from a copy.
        let tcp = socket.get_mut().tcp();
        tcp.set_read_timeout(Some(Duration::from_millis(30)))?;
        tcp.set_write_timeout(Some(Duration::from_millis(30)))?;
        Ok(Self {
            socket,
            empty: true,
        })
    }

    fn push(&mut self, m: Message) -> Result<()> {
        self.empty = false;
        match self.socket.write(m) {
            // It is kept and goes out with the next flush.
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => Ok(()),
            other => other.map_err(lost),
        }
    }

    fn flush(&mut self) -> Result<()> {
        match self.socket.flush() {
            Ok(()) => self.empty = true,
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => return Err(lost(e)),
        }
        Ok(())
    }

    fn read(&mut self) -> Result<Option<Message>> {
        match self.socket.read() {
            Ok(Message::Close(why)) => {
                let why = why.map(|w| w.reason.to_string()).unwrap_or_default();
                // Shown to the user, but written by the relay.
                let why: String = why.chars().filter(|c| !c.is_control()).take(200).collect();
                bail!("the relay ended the connection: {why}")
            }
            Ok(m) => Ok(Some(m)),
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(lost(e)),
        }
    }

    fn close(&mut self) {
        let _ = self.socket.close(None);
        let _ = self.socket.flush();
    }
}

fn lost(e: tungstenite::Error) -> anyhow::Error {
    anyhow::anyhow!("the connection to the relay was lost: {e}")
}

enum Side {
    Pairing(Box<Pairing>),
    Link(Box<Link>),
}

struct Visitor {
    side: Side,
    came: Instant,
    /// Everything was said; disconnect then, so that the last words arrive.
    leaves: Option<Instant>,
    running: usize,
}

/// What a request gives back, piece by piece
enum Out {
    Say(u32, Value),
    Done(u32),
    StopAll(u32),
}

struct Session {
    home: PathBuf,
    window: Window,
    devices: Devices,
    line: Line,
    visitors: HashMap<u32, Visitor>,
    room: Option<String>,
    jobs: Jobs,
    to: SyncSender<Out>,
    from: Receiver<Out>,
    ready: bool,
    stop_all: Option<Instant>,
}

/// What the relay itself says
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Told {
    Ready(String),
    Room(#[expect(dead_code)] String),
    RoomTaken(String),
    Left(u32),
    #[serde(untagged)]
    Joined {
        joined: u32,
        room: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    id: u32,
    name: String,
    #[serde(default)]
    body: Value,
}

impl Session {
    fn receive(&mut self, message: Message) -> Result<()> {
        match message {
            Message::Text(t) => {
                let told = serde_json::from_str(&t).context("this is not a relay for Langrad")?;
                self.told(told)
            }
            Message::Binary(b) if b.len() > 4 => {
                let channel = u32::from_be_bytes(b[..4].try_into().expect("four bytes"));
                self.frame(channel, &b[4..])
            }
            Message::Binary(_) => bail!("this is not a relay for Langrad"),
            _ => Ok(()),
        }
    }

    fn told(&mut self, told: Told) -> Result<()> {
        let now = learn::now()?;
        match told {
            Told::Ready(address) => {
                ensure!(
                    address == self.devices.address()?.address,
                    "this is not a relay for Langrad"
                );
                self.ready = true;
            }
            Told::Joined { joined, room } => {
                // The relay could send any number of them.
                if self.visitors.len() >= 64 || self.visitors.contains_key(&joined) {
                    return self.drop_visitor(joined);
                }
                let side = match room {
                    Some(r) if self.room.as_ref() == Some(&r) => {
                        Side::Pairing(Box::new(Pairing::new(&self.devices, &r, now)?))
                    }
                    Some(_) => return self.drop_visitor(joined),
                    None => Side::Link(Box::new(Link::new(&self.devices, now)?)),
                };
                let visitor = Visitor {
                    side,
                    came: Instant::now(),
                    leaves: None,
                    running: 0,
                };
                self.visitors.insert(joined, visitor);
            }
            Told::Left(channel) => self.forget(channel)?,
            Told::Room(_) => {}
            Told::RoomTaken(room) => {
                // Somebody else has the same short name: the user gets another code.
                if self.devices.code(now)?.is_some_and(|c| c.room == room) {
                    self.devices.start_code(now)?;
                }
            }
        }
        Ok(())
    }

    fn forget(&mut self, channel: u32) -> Result<()> {
        if let Some(Visitor {
            side: Side::Pairing(mut p),
            ..
        }) = self.visitors.remove(&channel)
        {
            p.leave(&self.devices, learn::now()?)?;
        }
        Ok(())
    }

    fn drop_visitor(&mut self, channel: u32) -> Result<()> {
        self.forget(channel)?;
        self.line
            .push(Message::text(json!({ "drop": channel }).to_string()))
    }

    fn send(&mut self, channel: u32, frames: Vec<Vec<u8>>) -> Result<()> {
        for f in frames {
            let whole = [&channel.to_be_bytes()[..], &f].concat();
            self.line.push(Message::binary(whole))?;
        }
        Ok(())
    }

    /// A sealed message from a browser. Whatever is wrong with it ends only
    /// that browser's connection.
    fn frame(&mut self, channel: u32, frame: &[u8]) -> Result<()> {
        let now = learn::now()?;
        let Some(v) = self.visitors.get_mut(&channel) else {
            return Ok(());
        };
        if v.leaves.is_some() {
            return Ok(());
        }
        let got = match &mut v.side {
            Side::Pairing(p) => p.receive(&self.devices, frame, now).map(|f| (f, None)),
            Side::Link(l) => l
                .receive(&self.devices, frame, now)
                .map(|g| (g.send, g.message)),
        };
        let Ok((frames, message)) = got else {
            return self.drop_visitor(channel);
        };
        self.send(channel, frames)?;
        if let Some(m) = message {
            self.ask(channel, &m)?;
        }
        self.leaving(channel);
        Ok(())
    }

    fn leaving(&mut self, channel: u32) {
        if let Some(v) = self.visitors.get_mut(&channel) {
            let over = match &v.side {
                Side::Pairing(p) => p.over(),
                Side::Link(l) => l.over(),
            };
            if over && v.leaves.is_none() {
                v.leaves = Some(Instant::now() + Duration::from_secs(1));
            }
        }
    }

    /// Four times a second: answers of the user, revoked browsers, the code.
    fn check(&mut self) -> Result<()> {
        let now = learn::now()?;
        for channel in self.visitors.keys().copied().collect::<Vec<_>>() {
            let v = self.visitors.get_mut(&channel).expect("still there");
            let unknown = matches!(&v.side, Side::Link(l) if l.device().is_none());
            let late = unknown && v.came.elapsed() > Duration::from_secs(15);
            if late || v.leaves.is_some_and(|t| Instant::now() > t) {
                self.drop_visitor(channel)?;
                continue;
            }
            let frames = match &mut v.side {
                Side::Pairing(p) => p.poll(&self.devices, now),
                Side::Link(l) => l.poll(&self.devices, now),
            };
            match frames {
                Ok(f) => self.send(channel, f)?,
                Err(_) => self.drop_visitor(channel)?,
            }
            self.leaving(channel);
        }
        let room = self.devices.code(now)?.map(|c| c.room);
        if self.ready && room != self.room {
            self.line
                .push(Message::text(json!({ "room": room }).to_string()))?;
            self.room = room;
        }
        if self.stop_all.is_some_and(|t| Instant::now() > t) {
            self.stop_all = None;
            let home = self.home.clone();
            // Ends this whole program too.
            std::thread::spawn(move || {
                if let Err(e) = halt::stop(&home, false) {
                    eprintln!("stopping, as asked from a paired browser: {e:#}");
                }
            });
        }
        Ok(())
    }

    fn open_links(&self) -> usize {
        let open = |v: &&Visitor| matches!(&v.side, Side::Link(l) if l.device().is_some());
        self.visitors.values().filter(open).count()
    }

    /// Send what the requests gave back, no faster than it leaves.
    fn pass_on(&mut self) -> Result<()> {
        self.line.flush()?;
        while self.line.empty {
            let Ok(out) = self.from.try_recv() else { break };
            match out {
                Out::Say(channel, v) => self.say(channel, &v)?,
                Out::Done(channel) => {
                    if let Some(v) = self.visitors.get_mut(&channel) {
                        v.running -= 1;
                    }
                }
                Out::StopAll(channel) => {
                    if self.visitors.contains_key(&channel) {
                        self.stop_all = Some(Instant::now() + Duration::from_millis(300));
                    }
                }
            }
            self.line.flush()?;
        }
        Ok(())
    }

    /// The access is looked up again for every single message.
    fn say(&mut self, channel: u32, v: &Value) -> Result<()> {
        let now = learn::now()?;
        let Some(Visitor {
            side: Side::Link(l),
            leaves: None,
            ..
        }) = self.visitors.get_mut(&channel)
        else {
            return Ok(());
        };
        match l.send(&self.devices, v.to_string().as_bytes(), now) {
            Ok(frames) => self.send(channel, frames)?,
            Err(_) => return self.drop_visitor(channel),
        }
        self.leaving(channel);
        Ok(())
    }

    fn ask(&mut self, channel: u32, message: &[u8]) -> Result<()> {
        let v = self.visitors.get_mut(&channel).expect("just received");
        let Side::Link(link) = &v.side else {
            return Ok(());
        };
        let Some(device) = link.device().map(str::to_string) else {
            return Ok(());
        };
        let no = |id: u32, status: u16, why: &str| {
            json!({"id": id, "on": PLACE, "status": status, "done": true,
                   "piece": json!({ "error": why }).to_string()})
        };
        let ask = match serde_json::from_slice::<Ask>(message) {
            Ok(a) if message.len() <= MOST_ASKED => a,
            Ok(a) => return self.say(channel, &no(a.id, 413, "this request is too large")),
            Err(_) => return self.say(channel, &no(0, 400, "this request was not understood")),
        };
        if v.running >= AT_ONCE {
            let why = "too many requests at the same time; wait for an answer";
            return self.say(channel, &no(ask.id, 429, why));
        }
        v.running += 1;
        let work = Work {
            home: self.home.clone(),
            window: self.window.clone(),
            jobs: self.jobs.clone(),
            device,
            id: ask.id,
            channel,
            to: self.to.clone(),
        };
        std::thread::spawn(move || {
            if let Err((status, e)) = work.answer(&ask.name, &ask.body) {
                let _ = work
                    .to
                    .send(Out::Say(channel, no(ask.id, status, &format!("{e:#}"))));
            }
            let _ = work.to.send(Out::Done(channel));
        });
        Ok(())
    }
}

type Refused = (u16, anyhow::Error);

/// One request of a paired browser
struct Work {
    home: PathBuf,
    window: Window,
    jobs: Jobs,
    device: String,
    id: u32,
    channel: u32,
    to: SyncSender<Out>,
}

impl Work {
    fn say(&self, status: u16, piece: &str, job: Option<u64>, done: bool) {
        let mut v = json!({"id": self.id, "on": PLACE, "status": status, "piece": piece});
        if let Some(job) = job {
            v["job"] = json!(job);
        }
        if done {
            v["done"] = json!(true);
        }
        // The connection may be gone. A job goes on without it.
        let _ = self.to.send(Out::Say(self.channel, v));
    }

    /// Long texts go in several pieces, each a whole text.
    fn say_all(&self, status: u16, mut text: &str, job: Option<u64>, done: bool) {
        while text.len() > PIECE {
            // Never in the middle of a character
            let end = (0..=PIECE).rev().find(|i| text.is_char_boundary(*i));
            let (one, rest) = text.split_at(end.unwrap_or(PIECE));
            self.say(status, one, job, false);
            text = rest;
        }
        self.say(status, text, job, done);
    }

    fn may(&self, name: &str, body: &Value) -> Result<()> {
        let now = learn::now()?;
        let own = [
            (STATE, Need::Look),
            (PROGRESS, Need::Look),
            (STOP_ALL, Need::Work),
        ];
        if let Some((name, need)) = own.into_iter().find(|(n, _)| *n == name) {
            return Devices::open(&self.home)?.allow(&self.device, need, name, now);
        }
        let folders: Vec<String> = match name {
            "repair" => Changes::open(&self.home)?
                .list()?
                .iter()
                .map(|c| c.workspace.display().to_string())
                .collect(),
            _ => Vec::new(),
        };
        devices::may(&self.home, &self.device, name, body, &folders, now)?;
        ensure!(
            OFFERED.contains(&name),
            "This can only be done on the computer itself."
        );
        Ok(())
    }

    fn answer(&self, name: &str, body: &Value) -> Result<(), Refused> {
        self.may(name, body).map_err(|e| (403, e))?;
        let wrong = |e: anyhow::Error| (400, e);
        match name {
            STATE => {
                let state = json!({"place": PLACE, "version": env!("CARGO_PKG_VERSION"),
                                   "jobs": self.jobs.list(&self.device)});
                self.say(200, &state.to_string(), None, true);
            }
            PROGRESS => {
                let v = self.jobs.progress(&self.device, body).map_err(wrong)?;
                self.say_all(200, &v.to_string(), None, true);
            }
            STOP_ALL => {
                self.jobs.end_all();
                let _ = ask_window(&self.window, "stop", &json!({}));
                let text = "Everything on your computer is being stopped. Work can be allowed again only there.";
                self.say(200, &json!({ "stopped": text }).to_string(), None, true);
                let _ = self.to.send(Out::StopAll(self.channel));
            }
            _ => self.pass(name, body)?,
        }
        Ok(())
    }

    /// Let the window's program do it, and pass its answer on as it comes.
    fn pass(&self, name: &str, body: &Value) -> Result<(), Refused> {
        let gone = |e: anyhow::Error| (502, e);
        let mut reply = ask_window(&self.window, name, body).map_err(gone)?;
        let status = reply.status().as_u16();
        if status != 200 || !matches!(name, "send" | "repair") {
            let mut text = String::new();
            let mut body = reply.body_mut().as_reader().take(MOST_ANSWER + 1);
            body.read_to_string(&mut text).map_err(|e| gone(e.into()))?;
            if text.len() as u64 > MOST_ANSWER {
                return Err((
                    413,
                    anyhow::anyhow!("this is too large to send; open it on the computer"),
                ));
            }
            self.say_all(status, &text, None, true);
            return Ok(());
        }
        let job = self.jobs.start(&self.device, name, body);
        let mut lines = BufReader::new(reply.body_mut().as_reader());
        let finish = || job.done.store(true, Relaxed);
        loop {
            let mut line = Vec::new();
            let read = (&mut lines).take(MOST_ANSWER).read_until(b'\n', &mut line);
            let line = String::from_utf8_lossy(&line);
            match read {
                Ok(_) if job.ended.load(Relaxed) => {
                    finish();
                    return Err((403, anyhow::anyhow!("this work was ended")));
                }
                Ok(0) => break,
                Ok(_) => {
                    job.keep(&line);
                    self.say_all(200, &line, Some(job.number), false);
                }
                Err(e) => {
                    let why = "Langrad on your computer ended before the work was done";
                    job.keep(&format!("{}\n", json!({ "error": why })));
                    finish();
                    return Err(gone(anyhow::Error::from(e).context(why)));
                }
            }
        }
        finish();
        self.say(200, "", Some(job.number), true);
        Ok(())
    }
}

fn ask_window(
    window: &Window,
    name: &str,
    body: &Value,
) -> Result<ureq::http::Response<ureq::Body>> {
    // The key must not leave this computer: no proxy, no other address.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .build()
        .into();
    agent
        .post(format!("http://{}/api/{name}", window.address))
        .header("X-Langrad-Key", &window.key)
        .send(body.to_string())
        .context("Langrad on your computer does not answer")
}

/// Work that was started from elsewhere. It goes on when the browser loses its
/// connection, and ends when the browser loses its access.
struct Job {
    number: u64,
    device: String,
    kind: String,
    /// The folder of a repair. A chat is shown only to the browser that asked.
    folder: Option<String>,
    began: i64,
    lines: Mutex<Kept>,
    done: AtomicBool,
    ended: AtomicBool,
}

#[derive(Default)]
struct Kept {
    /// How many older lines were thrown away
    gone: usize,
    lines: std::collections::VecDeque<String>,
    bytes: usize,
}

impl Job {
    fn keep(&self, line: &str) {
        let mut k = self.lines.lock().unwrap();
        k.bytes += line.len();
        k.lines.push_back(line.trim_end().to_string());
        while k.bytes > MOST_KEPT && k.lines.len() > 1 {
            let old = k.lines.pop_front().map_or(0, |l| l.len() + 1);
            k.bytes = k.bytes.saturating_sub(old);
            k.gone += 1;
        }
    }

    fn visible(&self, device: &str) -> bool {
        self.folder.is_some() || self.device == device
    }

    fn about(&self) -> Value {
        json!({"job": self.number, "kind": self.kind, "folder": self.folder, "began": self.began,
               "done": self.done.load(Relaxed)})
    }
}

#[derive(Clone)]
struct Jobs {
    all: Arc<Mutex<Vec<Arc<Job>>>>,
    window: Window,
}

impl Jobs {
    fn start(&self, device: &str, kind: &str, body: &Value) -> Arc<Job> {
        let mut all = self.all.lock().unwrap();
        let folder = body["workspace"].as_str().filter(|_| kind == "repair");
        let job = Arc::new(Job {
            number: all.last().map_or(1, |j| j.number + 1),
            device: device.into(),
            kind: kind.into(),
            folder: folder.map(str::to_string),
            began: learn::now().unwrap_or_default(),
            lines: Mutex::default(),
            done: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        });
        all.push(job.clone());
        while all.len() > JOBS_KEPT {
            let Some(old) = all.iter().position(|j| j.done.load(Relaxed)) else {
                break;
            };
            all.remove(old);
        }
        job
    }

    fn list(&self, device: &str) -> Vec<Value> {
        let all = self.all.lock().unwrap();
        let seen = all.iter().filter(|j| j.visible(device));
        seen.map(|j| j.about()).collect()
    }

    /// `{"job": 3, "from": 10}` gives the lines from the tenth on.
    fn progress(&self, device: &str, body: &Value) -> Result<Value> {
        let number = body["job"].as_u64().context("job is missing")?;
        let from = body["from"].as_u64().unwrap_or(0) as usize;
        let job = {
            let all = self.all.lock().unwrap();
            let found = all.iter().find(|j| j.number == number && j.visible(device));
            found.context("this work is no longer known")?.clone()
        };
        let done = job.done.load(Relaxed);
        let k = job.lines.lock().unwrap();
        let next = k.gone + k.lines.len();
        let lines: Vec<&String> = k.lines.iter().skip(from.saturating_sub(k.gone)).collect();
        let mut v = job.about();
        v["done"] = json!(done);
        v["missing"] = json!(k.gone > from);
        v["next"] = json!(next);
        v["lines"] = json!(lines);
        Ok(v)
    }

    fn end(&self, which: impl Fn(&Job) -> bool) {
        let all = self.all.lock().unwrap().clone();
        let running = |j: &&Arc<Job>| !j.done.load(Relaxed) && which(j);
        // Only the first call does it.
        let ended = all
            .iter()
            .filter(running)
            .filter(|j| !j.ended.swap(true, Relaxed));
        if ended.count() > 0 {
            let window = self.window.clone();
            std::thread::spawn(move || ask_window(&window, "stop", &json!({})).map(|_| ()));
        }
    }

    fn end_all(&self) {
        self.end(|_| true);
    }

    fn end_revoked(&self, home: &Path) {
        if self
            .all
            .lock()
            .unwrap()
            .iter()
            .all(|j| j.done.load(Relaxed))
        {
            return;
        }
        let known = Devices::open(home).and_then(|d| d.list(learn::now()?));
        let Ok(known) = known else { return };
        self.end(|j| !known.iter().any(|d| d.id == j.device && !d.expired));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use sync::{LinkClient, LinkStep, PairClient, PairStep, Paired, Refusal, Scope};
    use tiny_http::Server;

    const LIMIT: Duration = Duration::from_secs(20);

    fn quiet(e: &std::io::Error) -> bool {
        matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + LIMIT;
        while !done() {
            assert!(Instant::now() < end, "still waiting: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Stands in for the window's program: notes the calls and streams test
    /// lines until it is told to stop.
    struct Desk {
        window: Window,
        calls: Arc<Mutex<Vec<String>>>,
        running: Arc<AtomicUsize>,
        server: Arc<Server>,
    }

    impl Desk {
        fn new(name: &str) -> Self {
            let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
            let desk = Self {
                window: Window {
                    address: server.server_addr().to_string(),
                    key: format!("test key of {name}"),
                },
                calls: Arc::default(),
                running: Arc::default(),
                server,
            };
            let (server, calls) = (desk.server.clone(), desk.calls.clone());
            let (running, key) = (desk.running.clone(), desk.window.key.clone());
            let (stop, name) = (Arc::new(AtomicBool::new(false)), name.to_string());
            std::thread::spawn(move || {
                for mut r in server.incoming_requests() {
                    let sent = r.headers().iter().find(|h| h.field.equiv("X-Langrad-Key"));
                    assert_eq!(sent.unwrap().value.as_str(), key);
                    let mut body = String::new();
                    r.as_reader().read_to_string(&mut body).unwrap();
                    let call = r.url().trim_start_matches("/api/").to_string();
                    calls.lock().unwrap().push(format!("{call} {body}"));
                    let v: Value = serde_json::from_str(&body).unwrap();
                    if !matches!(call.as_str(), "send" | "repair") {
                        stop.fetch_or(call == "stop", Relaxed);
                        let size = v["size"].as_u64().unwrap_or(1) as usize;
                        let text = json!({"desk": name, "text": "ä".repeat(size)});
                        let _ = r.respond(tiny_http::Response::from_string(text.to_string()));
                        continue;
                    }
                    stop.store(false, Relaxed);
                    let (stop, running, name) = (stop.clone(), running.clone(), name.clone());
                    std::thread::spawn(move || {
                        running.fetch_add(1, Relaxed);
                        let mut to = r.into_writer();
                        let _ =
                            to.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
                        let mut write = |line: Value| {
                            let line = format!("{line}\n");
                            write!(to, "{:x}\r\n{line}\r\n", line.len())?;
                            to.flush()
                        };
                        let most = v["lines"].as_u64().unwrap_or(u64::MAX);
                        for n in 1..=most {
                            if stop.load(Relaxed)
                                || write(json!({"desk": name, "text": n})).is_err()
                            {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(20));
                        }
                        let _ = write(json!({ "done": true }));
                        let _ = to.write_all(b"0\r\n\r\n").and_then(|()| to.flush());
                        running.fetch_sub(1, Relaxed);
                    });
                }
            });
            desk
        }

        fn count(&self, call: &str) -> usize {
            let all = self.calls.lock().unwrap();
            all.iter().filter(|c| c.starts_with(call)).count()
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            self.server.unblock();
        }
    }

    struct Post {
        runtime: tokio::runtime::Runtime,
        running: Option<relay::Running>,
        address: std::net::SocketAddr,
    }

    /// The real relay
    fn relay_at(listen: &str) -> Post {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let limits = relay::Limits {
            requests: 1000,
            for_one_address: 200,
            ..Default::default()
        };
        let config = relay::Config {
            listen: listen.parse().unwrap(),
            origins: vec![],
            behind_proxy: false,
            limits,
        };
        let running = runtime.block_on(relay::start(config)).unwrap();
        Post {
            address: running.address,
            running: Some(running),
            runtime,
        }
    }

    impl Post {
        fn url(&self) -> String {
            format!("ws://{}", self.address)
        }
        fn stop(mut self) {
            let running = self.running.take().unwrap();
            self.runtime.block_on(running.stop());
        }
    }

    /// One computer with remote access
    struct Computer {
        home: PathBuf,
        desk: Desk,
        end: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Computer {
        fn new(name: &str) -> Self {
            Self::trusting(name, RootCertStore::empty())
        }

        fn trusting(name: &str, roots: RootCertStore) -> Self {
            let folder = format!("langrad-remote-{name}-{}", std::process::id());
            let home = std::env::temp_dir().join(folder);
            let _ = fs::remove_dir_all(&home);
            fs::create_dir_all(&home).unwrap();
            let desk = Desk::new(name);
            let end = Arc::new(AtomicBool::new(false));
            let mut keeper = Keeper::new(home.clone(), desk.window.clone(), roots, end.clone());
            Self {
                home,
                desk,
                end,
                thread: Some(std::thread::spawn(move || keeper.keep())),
            }
        }

        fn on(name: &str, relay: &Post) -> Self {
            let c = Self::new(name);
            turn_on(&c.home, Some(&relay.url())).unwrap();
            c.connected();
            c
        }

        fn connected(&self) {
            until("connected", || {
                status(&self.home).unwrap()["connected"] == json!(true)
            });
        }

        fn devices(&self) -> Devices {
            Devices::open(&self.home).unwrap()
        }

        /// Pair through the relay as a person would. Gives the device's id.
        fn pair(&self, relay: &Post, scope: Scope) -> (Paired, String) {
            let d = self.devices();
            let now = learn::now().unwrap();
            let code = d.start_code(now).unwrap();
            let (mut client, first) = PairClient::start(&code.code, "Test browser").unwrap();
            let end = Instant::now() + LIMIT;
            let mut b = loop {
                let mut b = Browser::meet(relay, json!({ "room": code.room }));
                if b.ready() {
                    break b;
                }
                assert!(Instant::now() < end, "the room was not opened");
                std::thread::sleep(Duration::from_millis(50));
            };
            b.send(&first);
            loop {
                match client.receive(&b.frame().unwrap()).unwrap() {
                    PairStep::Send(f) => b.send(&f),
                    PairStep::Compare(number) => {
                        let asking = d.requests(now).unwrap().remove(0);
                        assert_eq!(asking.number, number);
                        d.approve(&asking.id, &number, scope, now).unwrap();
                    }
                    PairStep::Paired(p) => {
                        return (p, d.list(now).unwrap()[0].id.clone());
                    }
                    PairStep::Refused(why) => panic!("{why}"),
                }
            }
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            self.end.store(true, Relaxed);
            let ended = self.thread.take().unwrap().join();
            let _ = fs::remove_dir_all(&self.home);
            if !std::thread::panicking() {
                ended.unwrap();
            }
        }
    }

    /// A simulated browser: the same code the page uses, on a real connection.
    struct Browser {
        socket: WebSocket<TcpStream>,
        link: Option<LinkClient>,
        id: u32,
    }

    impl Browser {
        fn meet(relay: &Post, hello: Value) -> Self {
            let stream = TcpStream::connect(relay.address).unwrap();
            stream.set_read_timeout(Some(LIMIT)).unwrap();
            let url = format!("{}/v1/connect", relay.url());
            let (mut socket, _) = tungstenite::client(url, stream).unwrap();
            socket.send(Message::text(hello.to_string())).unwrap();
            Self {
                socket,
                link: None,
                id: 0,
            }
        }

        fn ready(&mut self) -> bool {
            matches!(self.socket.read(), Ok(Message::Text(t)) if t.contains("ready"))
        }

        /// Connect to the computer, or tell why it refused.
        fn open(relay: &Post, paired: &Paired) -> Result<Self, String> {
            let mut b = Self::meet(relay, json!({ "address": paired.address }));
            if !b.ready() {
                return Err("away".into());
            }
            let (mut link, first) = LinkClient::start(paired).unwrap();
            b.send(&first);
            loop {
                let frame = b.frame().ok_or("disconnected")?;
                match link.receive(&frame).map_err(|e| e.to_string())? {
                    LinkStep::Send(f) => b.send(&f),
                    LinkStep::Ready { .. } => break,
                    LinkStep::Closed(why) => return Err(why.to_string()),
                    _ => panic!("too early"),
                }
            }
            b.link = Some(link);
            Ok(b)
        }

        fn send(&mut self, frame: &[u8]) {
            let _ = self.socket.send(Message::binary(frame.to_vec()));
        }

        /// The next sealed frame, or nothing if the connection ended.
        fn frame(&mut self) -> Option<Vec<u8>> {
            loop {
                match self.socket.read() {
                    Ok(Message::Binary(b)) => return Some(b.to_vec()),
                    Ok(Message::Close(_)) => return None,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if quiet(&e) => {
                        panic!("nothing came")
                    }
                    Err(_) => return None,
                }
            }
        }

        fn seal(&mut self, name: &str, body: Value) -> Vec<Vec<u8>> {
            self.id += 1;
            let ask = json!({"id": self.id, "name": name, "body": body}).to_string();
            self.link.as_mut().unwrap().send(ask.as_bytes()).unwrap()
        }

        fn start(&mut self, name: &str, body: Value) {
            for f in self.seal(name, body) {
                self.send(&f);
            }
        }

        /// The next message of the computer, or why there is none
        fn next(&mut self) -> Result<Value, String> {
            loop {
                let frame = self.frame().ok_or("disconnected")?;
                let step = self.link.as_mut().unwrap().receive(&frame);
                match step.map_err(|e| e.to_string())? {
                    LinkStep::Message(m) => {
                        let v: Value = serde_json::from_slice(&m).unwrap();
                        assert_eq!(v["on"], PLACE);
                        return Ok(v);
                    }
                    LinkStep::Nothing => {}
                    LinkStep::Closed(why) => return Err(why.to_string()),
                    _ => panic!("unexpected step"),
                }
            }
        }

        /// Status and whole answer
        fn ask(&mut self, name: &str, body: Value) -> (u64, String) {
            self.start(name, body);
            let mut all = String::new();
            loop {
                let v = self.next().unwrap();
                assert_eq!(v["id"], json!(self.id));
                all += v["piece"].as_str().unwrap();
                if v["done"] == json!(true) {
                    return (v["status"].as_u64().unwrap(), all);
                }
            }
        }

        fn ask_json(&mut self, name: &str, body: Value) -> Value {
            let (status, text) = self.ask(name, body);
            assert_eq!(status, 200, "{text}");
            serde_json::from_str(&text).unwrap()
        }
    }

    #[test]
    fn off_until_the_user_gives_a_relay() {
        let c = Computer::new("off");
        let s = status(&c.home).unwrap();
        assert_eq!((&s["on"], &s["set_up"]), (&json!(false), &json!(false)));
        assert!(s["text"].as_str().unwrap().contains("not set up"));
        let e = turn_on(&c.home, None).unwrap_err().to_string();
        assert!(e.contains("not set up"), "{e}");
        assert!(command(&c.home, "remote-on", &json!({})).is_err());
        assert!(command(&c.home, "other", &json!({})).is_err());
        assert!(turn_on(&c.home, Some("ws://relay.example.org")).is_err());
        assert!(!c.home.join("remote.json").exists());
        // Nobody listens there: it tries again and says so.
        let free = TcpStream::connect("127.0.0.1:1").is_err();
        assert!(free);
        command(&c.home, "remote-on", &json!({"relay": "ws://127.0.0.1:1"})).unwrap();
        until("a reason", || {
            let s = status(&c.home).unwrap();
            s["text"].as_str().unwrap().contains("does not answer")
        });
        assert_eq!(status(&c.home).unwrap()["connected"], json!(false));
        command(&c.home, "remote-off", &json!({})).unwrap();
        let text = status(&c.home).unwrap()["text"].to_string();
        assert!(text.contains("is off"), "{text}");
        // Without --relay the last one is used again.
        assert_eq!(turn_on(&c.home, None).unwrap()["relay"], "ws://127.0.0.1:1");
        fs::write(c.home.join("remote.json"), "{").unwrap();
        assert!(status(&c.home).is_err());
        turn_off(&c.home).unwrap();
        assert!(status(&c.home).is_ok());
    }

    #[test]
    fn addresses_of_relays() {
        let url = |t| Relay::parse(t).map(|r| r.url()).ok();
        let good = Some("wss://r.example:443/v1/connect".to_string());
        assert_eq!(url("wss://r.example"), good);
        assert_eq!(url(" https://r.example/ "), good);
        let path = "wss://r.example:8443/langrad/v1/connect";
        assert_eq!(url("wss://r.example:8443/langrad"), Some(path.into()));
        assert_eq!(
            url("ws://[::1]:9").as_deref(),
            Some("ws://[::1]:9/v1/connect")
        );
        assert!(url("ws://localhost:9").is_some());
        for wrong in [
            "",
            "r.example",
            "ftp://r.example",
            "wss://",
            "wss://a@b",
            "wss://a b",
            "wss://a?x",
            "wss://a:0",
            "wss://a:b",
            "ws://192.168.1.2:9",
            "ws://127.0.0.1.evil.example",
            "wss://a\r\nHost: b",
        ] {
            assert_eq!(url(wrong), None, "{wrong}");
        }
        let mut p = Patience { seconds: 1 };
        let waits: Vec<u64> = (0..9).map(|_| p.next().as_secs()).collect();
        assert!(waits[0] <= 1 && (60..=90).contains(&waits[8]), "{waits:?}");
    }

    #[test]
    fn two_browsers_use_one_computer_and_others_see_nothing() {
        let relay = relay_at("127.0.0.1:0");
        let (ann, bob) = (Computer::on("ann", &relay), Computer::on("bob", &relay));
        let (phone, _) = ann.pair(&relay, Scope::Look);
        let (laptop, _) = ann.pair(&relay, Scope::Work);
        let (bobs, _) = bob.pair(&relay, Scope::Work);
        let mut phone = Browser::open(&relay, &phone).unwrap();
        let mut laptop = Browser::open(&relay, &laptop).unwrap();
        let mut bobs = Browser::open(&relay, &bobs).unwrap();
        assert_eq!(phone.ask_json("state", json!({}))["place"], PLACE);
        assert_eq!(phone.ask_json("who", json!({}))["desk"], "ann");
        // Larger than one message and one frame, and cut inside no letter
        let long = laptop.ask_json("open", json!({"chat": 1, "size": 700_000}));
        assert_eq!(long["text"].as_str().unwrap().chars().count(), 700_000);
        assert_eq!(bobs.ask_json("who", json!({}))["desk"], "bob");

        // What only the computer may do, and what this browser may not
        for name in [
            "apply",
            "note",
            "devices-code",
            "remote-off",
            "folder",
            "../who",
            "notes",
        ] {
            assert_eq!(laptop.ask(name, json!({})).0, 403, "{name}");
        }
        for name in ["send", "repair", "stop", STOP_ALL] {
            assert_eq!(phone.ask(name, json!({})).0, 403, "{name}");
        }
        assert_eq!(laptop.ask("repair", json!({"workspace": "/"})).0, 403);
        assert!(
            ann.desk
                .calls
                .lock()
                .unwrap()
                .iter()
                .all(|c| { c.starts_with("who") || c.starts_with("open") })
        );

        // All three stream at once and each gets only its own.
        laptop.start("send", json!({"question": "ann's words", "lines": 40}));
        bobs.start("send", json!({"question": "bob's words", "lines": 40}));
        for (b, desk) in [(&mut laptop, "ann"), (&mut bobs, "bob")] {
            let mut n = 0;
            loop {
                let v = b.next().unwrap();
                if v["done"] == json!(true) {
                    break;
                }
                let line: Value = serde_json::from_str(v["piece"].as_str().unwrap()).unwrap();
                if line["done"] != json!(true) {
                    n += 1;
                    assert_eq!(line, json!({"desk": desk, "text": n}));
                }
            }
            assert_eq!(n, 40);
        }
        let heard = |c: &Computer, words| c.desk.calls.lock().unwrap().concat().contains(words);
        assert!(heard(&ann, "ann's") && !heard(&ann, "bob's"));
        assert!(heard(&bob, "bob's") && !heard(&bob, "ann's"));
        // A chat is not shown to the other browser of the same person.
        assert_eq!(phone.ask_json("state", json!({}))["jobs"], json!([]));
        assert_eq!(phone.ask("progress", json!({"job": 1})).0, 400);
        assert_eq!(
            laptop.ask_json("progress", json!({"job": 1}))["next"],
            json!(41)
        );
        // Nonsense inside a proper seal
        let link = laptop.link.as_mut().unwrap();
        let frames = link.send(b"{\"id\": 1, \"other\": 2}").unwrap();
        frames.iter().for_each(|f| laptop.send(f));
        assert_eq!(laptop.next().unwrap()["status"], json!(400));
        assert_eq!(laptop.ask("open", json!({"x": "y".repeat(600_000)})).0, 413);
        assert_eq!(status(&ann.home).unwrap()["browsers"], json!(2));
    }

    #[test]
    fn work_goes_on_without_the_browser_and_can_be_watched_again() {
        let mut relay = relay_at("127.0.0.1:0");
        let c = Computer::on("again", &relay);
        let (paired, _) = c.pair(&relay, Scope::Work);
        let (other, _) = c.pair(&relay, Scope::Look);
        // The folder was used on the computer before.
        let folder = c.home.join("project");
        fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        let change = json!({"id": 0, "workspace": folder, "goal": "", "worker": "w", "repairs": [],
            "files": [{"file": "a.rs", "before": "a\n", "after": "b\n"}], "fixed": ["a"],
            "remaining": [], "steps": [], "state": "proposed"});
        let change = serde_json::from_value(change).unwrap();
        Changes::open(&c.home).unwrap().propose(change).unwrap();
        let mut b = Browser::open(&relay, &paired).unwrap();
        b.start(
            "repair",
            json!({"workspace": folder, "goal": "test", "lines": 200}),
        );
        assert_eq!(b.next().unwrap()["job"], json!(1));

        // The relay goes away and comes back at the same place.
        let listen = relay.address.to_string();
        relay.stop();
        until("noticed", || {
            status(&c.home).unwrap()["connected"] == json!(false)
        });
        relay = relay_at(&listen);
        c.connected();
        while b.next().is_ok() {}
        let mut b = Browser::open(&relay, &paired).unwrap();
        let mut o = Browser::open(&relay, &other).unwrap();
        assert_eq!(c.desk.count("repair"), 1);
        let (mut from, mut lines) = (0, Vec::new());
        let end = Instant::now() + LIMIT;
        loop {
            assert!(Instant::now() < end);
            let v = b.ask_json("progress", json!({"job": 1, "from": from}));
            lines.extend(v["lines"].as_array().unwrap().clone());
            from = v["next"].as_u64().unwrap();
            if v["done"] == json!(true) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(lines.len(), 201);
        assert!(lines[199].as_str().unwrap().contains("200"));
        // A repair can be watched by the person's other browsers.
        assert_eq!(o.ask_json("state", json!({}))["jobs"][0]["kind"], "repair");
        assert_eq!(
            o.ask_json("progress", json!({"job": 1}))["next"],
            json!(201)
        );
    }

    #[test]
    fn revoking_ends_an_open_stream_at_once() {
        let relay = relay_at("127.0.0.1:0");
        let c = Computer::on("revoke", &relay);
        let (bad, id) = c.pair(&relay, Scope::Work);
        let (good, _) = c.pair(&relay, Scope::Look);
        let mut b = Browser::open(&relay, &bad).unwrap();
        let mut g = Browser::open(&relay, &good).unwrap();
        b.start("send", json!({"question": "q"}));
        for _ in 0..5 {
            b.next().unwrap();
        }
        c.devices().revoke(&id, learn::now().unwrap()).unwrap();
        let start = Instant::now();
        let mut more = 0;
        let why = loop {
            match b.next() {
                Ok(_) => more += 1,
                Err(why) => break why,
            }
        };
        assert_eq!(why, Refusal::Ended.to_string());
        assert!(start.elapsed() < Duration::from_secs(1), "{more}");
        until("the work ended", || c.desk.running.load(Relaxed) == 0);
        // Asking anyway, and coming back, give nothing.
        assert!(b.frame().is_none());
        assert_eq!(
            Browser::open(&relay, &bad).err(),
            Some(Refusal::Ended.to_string())
        );
        assert_eq!(g.ask_json("who", json!({}))["desk"], "revoke");
        assert_eq!(c.desk.count("send"), 1);
    }

    #[test]
    fn off_and_stop_end_everything() {
        let relay = relay_at("127.0.0.1:0");
        let c = Computer::on("stop", &relay);
        let (paired, _) = c.pair(&relay, Scope::Work);
        let mut b = Browser::open(&relay, &paired).unwrap();
        b.start("send", json!({"question": "q"}));
        b.next().unwrap();
        turn_off(&c.home).unwrap();
        let start = Instant::now();
        while b.next().is_ok() {}
        assert!(start.elapsed() < Duration::from_secs(2));
        until("the work ended", || c.desk.running.load(Relaxed) == 0);
        assert!(Browser::open(&relay, &paired).is_err());
        turn_on(&c.home, None).unwrap();
        c.connected();

        let mut b = Browser::open(&relay, &paired).unwrap();
        b.start("send", json!({"question": "q"}));
        b.next().unwrap();
        b.start(STOP_ALL, json!({}));
        let end = Instant::now() + LIMIT;
        loop {
            assert!(Instant::now() < end);
            let v = b.next().unwrap();
            if v["id"] == json!(b.id) {
                assert!(v["piece"].as_str().unwrap().contains("being stopped"));
                break;
            }
        }
        while b.next().is_ok() {}
        until("stopped", || halted(&c.home));
        until("the work ended", || c.desk.running.load(Relaxed) == 0);
        assert!(Browser::open(&relay, &paired).is_err());
        let text = status(&c.home).unwrap()["text"].to_string();
        assert!(text.contains("langrad resume"), "{text}");
        halt::resume(&c.home, false).unwrap();
        c.connected();
        Browser::open(&relay, &paired).unwrap();
    }

    /// What a relay can do to sealed messages, done between the browser and the
    /// relay, which looks the same from both ends.
    #[test]
    fn a_hostile_relay_gets_nothing_done() {
        let relay = relay_at("127.0.0.1:0");
        let c = Computer::on("hostile", &relay);
        let (paired, _) = c.pair(&relay, Scope::Work);
        let open = || Browser::open(&relay, &paired).unwrap();
        let ended = |mut b: Browser, what: &str| {
            while b.frame().is_some() {}
            assert_eq!(c.desk.count("stop"), 0, "{what}");
        };
        // Changed
        let mut b = open();
        let mut f = b.seal("stop", json!({})).remove(0);
        let last = f.len() - 1;
        f[last] ^= 1;
        b.send(&f);
        ended(b, "changed");
        // Left out: the next one shows it.
        let mut b = open();
        b.seal("who", json!({}));
        let f = b.seal("stop", json!({})).remove(0);
        b.send(&f);
        ended(b, "left out");
        // In another order
        let mut b = open();
        let first = b.seal("who", json!({})).remove(0);
        let second = b.seal("stop", json!({})).remove(0);
        b.send(&second);
        b.send(&first);
        ended(b, "reordered");
        // Repeated, in the same session and in a new one
        let mut b = open();
        let f = b.seal("chats", json!({})).remove(0);
        b.send(&f);
        b.next().unwrap();
        b.send(&f);
        ended(b, "repeated");
        assert_eq!(c.desk.count("chats"), 1);
        let mut b = open();
        b.send(&f);
        ended(b, "repeated later");
        assert_eq!(c.desk.count("chats"), 1);
        // A stranger who only knows the address
        let mut stranger = Browser::meet(&relay, json!({ "address": paired.address }));
        assert!(stranger.ready());
        for n in 0..5_u8 {
            stranger.send(&[n; 100]);
        }
        ended(stranger, "stranger");
        // In the other direction the browser notices.
        let mut b = open();
        b.start("who", json!({}));
        let mut f = b.frame().unwrap();
        f[0] ^= 1;
        assert!(b.link.as_mut().unwrap().receive(&f).is_err());
        assert_eq!(open().ask_json("who", json!({}))["desk"], "hostile");
    }

    #[test]
    fn a_false_relay_cannot_hurt_the_computer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let c = Computer::new("false");
        let url = format!("ws://{}", listener.local_addr().unwrap());
        turn_on(&c.home, Some(&url)).unwrap();
        let accept = || {
            let mut s = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            let hello = s.read().unwrap().into_text().unwrap();
            assert!(hello.contains("secret"));
            s
        };
        let closed = |mut s: WebSocket<TcpStream>| while s.read().is_ok() {};
        let mut s = accept();
        s.send(Message::text(r#"{"ready":"another"}"#)).unwrap();
        closed(s);
        let mut s = accept();
        s.send(Message::text("[[[[")).unwrap();
        closed(s);
        // Many visitors that say nothing useful
        let mut s = accept();
        let address = c.devices().address().unwrap().address;
        s.send(Message::text(json!({ "ready": address }).to_string()))
            .unwrap();
        for n in 0..500_u32 {
            let joined = json!({"joined": n, "room": null}).to_string();
            s.send(Message::text(joined)).unwrap();
            let junk = [&n.to_be_bytes()[..], &[7; 50]].concat();
            s.send(Message::binary(junk)).unwrap();
        }
        let mut dropped = 0;
        while dropped < 500 {
            if let Message::Text(t) = s.read().unwrap() {
                dropped += usize::from(t.contains("drop"));
            }
        }
        c.connected();
        assert!(c.desk.calls.lock().unwrap().is_empty());
        assert_eq!(status(&c.home).unwrap()["browsers"], json!(0));
    }

    #[test]
    fn a_flood_from_one_browser_leaves_the_other_working() {
        let relay = relay_at("127.0.0.1:0");
        let c = Computer::on("flood", &relay);
        let (bad, _) = c.pair(&relay, Scope::Work);
        let (good, _) = c.pair(&relay, Scope::Look);
        let mut b = Browser::open(&relay, &bad).unwrap();
        let mut g = Browser::open(&relay, &good).unwrap();
        // More streams than allowed, and many requests, without reading
        for _ in 0..200 {
            b.start("send", json!({"question": "q"}));
        }
        for _ in 0..10 {
            assert_eq!(g.ask_json("who", json!({}))["desk"], "flood");
        }
        assert!(c.desk.running.load(Relaxed) <= AT_ONCE);
        assert!(c.desk.count("send") <= AT_ONCE);
        let mut refused = 0;
        while refused < 10 {
            refused += usize::from(b.next().unwrap()["status"] == json!(429));
        }
    }

    /// A relay behind TLS is used only if its certificate is good.
    #[test]
    fn a_relay_must_prove_its_name() {
        let relay = relay_at("127.0.0.1:0");
        let made = rcgen::generate_simple_self_signed(["localhost".to_string()]).unwrap();
        let certificate = made.cert.der().clone();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(made.key_pair.serialize_der());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.clone()], key.into())
            .unwrap();
        let config = Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let to = relay.address;
        // Takes the TLS off, as the program in front of a relay does.
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (stream, config) = (stream.unwrap(), config.clone());
                std::thread::spawn(move || {
                    let mut plain = TcpStream::connect(to).unwrap();
                    let tls = rustls::ServerConnection::new(config).unwrap();
                    let mut tls = StreamOwned::new(tls, stream);
                    let mut bytes = [0; 16 * 1024];
                    // Windows would wait half a second longer than asked at each
                    // read with a time limit, so this looks without waiting.
                    let wait = |tls: &StreamOwned<_, TcpStream>, plain: &TcpStream, on: bool| {
                        tls.sock.set_nonblocking(!on).unwrap();
                        plain.set_nonblocking(!on).unwrap();
                    };
                    loop {
                        std::thread::sleep(Duration::from_millis(1));
                        wait(&tls, &plain, false);
                        match tls.read(&mut bytes) {
                            Ok(0) => return,
                            Ok(n) => {
                                wait(&tls, &plain, true);
                                plain.write_all(&bytes[..n]).unwrap();
                                wait(&tls, &plain, false);
                            }
                            Err(e) if quiet(&e) => {}
                            Err(_) => return,
                        }
                        match plain.read(&mut bytes) {
                            Ok(0) => return,
                            Ok(n) => {
                                wait(&tls, &plain, true);
                                tls.write_all(&bytes[..n]).unwrap();
                            }
                            Err(e) if quiet(&e) => {}
                            Err(_) => return,
                        }
                    }
                });
            }
        });
        let mut roots = RootCertStore::empty();
        roots.add(certificate).unwrap();
        let c = Computer::trusting("tls", roots);
        turn_on(&c.home, Some(&format!("wss://localhost:{port}"))).unwrap();
        c.connected();
        let (paired, _) = c.pair(&relay, Scope::Look);
        let mut b = Browser::open(&relay, &paired).unwrap();
        let long = b.ask_json("open", json!({"size": 300_000}));
        assert_eq!(long["text"].as_str().unwrap().chars().count(), 300_000);
        let other = Computer::new("no-trust");
        turn_on(&other.home, Some(&format!("wss://localhost:{port}"))).unwrap();
        until("refused", || {
            let s = status(&other.home).unwrap()["text"].to_string();
            s.contains("certificate")
        });
    }
}

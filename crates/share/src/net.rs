//! Connections to several relays at once. A relay that goes away is tried
//! again; the others carry on.

use crate::{Event, Key};
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    net::{TcpStream, ToSocketAddrs},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig, stream::MaybeTlsStream};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0; N];
    getrandom::fill(&mut out).map_err(|e| anyhow!("no source of random numbers: {e}"))?;
    Ok(out)
}

pub fn new_key() -> Result<Key> {
    Key::from_bytes(&random()?)
}

/// What to ask relays for. Made anew for each connection, because it holds
/// the time.
pub type Wanted = fn(&str, u64) -> Value;

pub struct Net {
    out: Vec<Sender<String>>,
    inbox: Receiver<Event>,
    seen: Seen,
    open: Arc<AtomicUsize>,
    end: Arc<AtomicBool>,
}

/// The same event arrives from every relay and must count once.
#[derive(Default)]
struct Seen {
    ids: HashSet<String>,
    order: VecDeque<String>,
}

impl Seen {
    fn first_time(&mut self, id: &str) -> bool {
        if !self.ids.insert(id.to_string()) {
            return false;
        }
        self.order.push_back(id.to_string());
        if self.order.len() > 20_000
            && let Some(old) = self.order.pop_front()
        {
            self.ids.remove(&old);
        }
        true
    }
}

impl Net {
    /// `about` is handed to `wanted`, for example our own public key.
    pub fn open(relays: &[String], about: &str, wanted: Wanted) -> Self {
        // Named here because another part of a program could bring a second one,
        // and then none would be used. An error means that one was chosen.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (to_us, inbox) = channel();
        let open = Arc::new(AtomicUsize::new(0));
        let end = Arc::new(AtomicBool::new(false));
        let out = relays
            .iter()
            .map(|url| {
                let (to, from) = channel();
                let line = Line {
                    url: url.clone(),
                    about: about.to_string(),
                    wanted,
                    from,
                    to_us: to_us.clone(),
                    open: open.clone(),
                    end: end.clone(),
                };
                thread::spawn(move || line.keep_open());
                to
            })
            .collect();
        Self {
            out,
            inbox,
            seen: Seen::default(),
            open,
            end,
        }
    }

    /// Relays that are connected now
    pub fn connected(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }

    pub fn wait_connected(&self, most: Duration) -> Result<()> {
        let start = Instant::now();
        while self.connected() == 0 {
            ensure!(
                start.elapsed() < most,
                "no relay can be reached; is this computer online?"
            );
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    pub fn send(&self, e: &Event) {
        let text = json!(["EVENT", e]).to_string();
        for o in &self.out {
            let _ = o.send(text.clone());
        }
    }

    /// The next new event. Its signature is not checked yet.
    pub fn next(&mut self, most: Duration) -> Option<Event> {
        let start = Instant::now();
        loop {
            match self
                .inbox
                .recv_timeout(most.saturating_sub(start.elapsed()))
            {
                Ok(e) if self.seen.first_time(&e.id) => return Some(e),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.end.store(true, Ordering::Relaxed);
    }
}

struct Line {
    url: String,
    about: String,
    wanted: Wanted,
    from: Receiver<String>,
    to_us: Sender<Event>,
    open: Arc<AtomicUsize>,
    end: Arc<AtomicBool>,
}

fn connect(url: &str) -> Result<Socket> {
    let uri: tungstenite::http::Uri = url.parse()?;
    let host = uri.host().context("no host")?;
    let port = uri.port_u16().unwrap_or(443);
    let to = (host, port)
        .to_socket_addrs()?
        .next()
        .context("unknown host")?;
    let tcp = TcpStream::connect_timeout(&to, Duration::from_secs(8))?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(8)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(8)))?;
    let limits = WebSocketConfig::default()
        .max_message_size(Some(256 << 10))
        .max_frame_size(Some(256 << 10));
    let (socket, _) = tungstenite::client_tls_with_config(url, tcp, Some(limits), None)
        .map_err(|e| anyhow!("{e}"))?;
    let tcp = match socket.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => &s.sock,
        _ => return Err(anyhow!("unknown connection")),
    };
    // Short, so that waiting messages go out soon.
    tcp.set_read_timeout(Some(Duration::from_millis(40)))?;
    Ok(socket)
}

fn read_event(text: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v[0] != "EVENT" {
        return None;
    }
    serde_json::from_value(v[2].clone()).ok()
}

impl Line {
    fn ended(&self) -> bool {
        self.end.load(Ordering::Relaxed)
    }

    fn keep_open(self) {
        let mut wait = 1;
        while !self.ended() {
            let start = Instant::now();
            if let Ok(socket) = connect(&self.url) {
                self.open.fetch_add(1, Ordering::Relaxed);
                let _ = self.talk(socket);
                self.open.fetch_sub(1, Ordering::Relaxed);
            }
            if start.elapsed() > Duration::from_secs(60) {
                wait = 1;
            }
            for _ in 0..wait * 10 {
                if self.ended() {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            wait = (wait * 2).min(60);
            // Pieces of an old answer help nobody.
            while self.from.try_recv().is_ok() {}
        }
    }

    fn talk(&self, mut socket: Socket) -> Result<()> {
        let filter = (self.wanted)(&self.about, now());
        socket.send(Message::text(json!(["REQ", "langrad", filter]).to_string()))?;
        let mut heard = Instant::now();
        let mut pinged = Instant::now();
        loop {
            loop {
                match self.from.try_recv() {
                    Ok(text) => socket.send(Message::text(text))?,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        let _ = socket.close(None);
                        let _ = socket.flush();
                        return Ok(());
                    }
                }
            }
            match socket.read() {
                Ok(m) => {
                    heard = Instant::now();
                    if let Message::Text(t) = &m
                        && let Some(e) = read_event(t)
                        && self.to_us.send(e).is_err()
                    {
                        return Ok(());
                    }
                }
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => return Err(e.into()),
            }
            ensure!(heard.elapsed() < Duration::from_secs(75), "silent");
            if pinged.elapsed() > Duration::from_secs(25) {
                socket.send(Message::Ping(Vec::new().into()))?;
                pinged = Instant::now();
            }
        }
    }
}

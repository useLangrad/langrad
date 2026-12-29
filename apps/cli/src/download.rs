//! Fetches the files of a model that the user asked for.

use crate::builtin;
use anyhow::{Context, Result, ensure};
use engine::store::{Manifest, ManifestFile};
use std::{
    io::{self, Read},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

/// Two ways to the files Langrad serves. From some networks one connection in
/// three hardly moves, so a slow one is given up for the other. What a file
/// must be is pinned in its manifest, so neither way can change it.
const SITE: &str = "https://langrad.com/";
const OTHER: &str = "https://langrad-models.accuard.workers.dev/";
/// Bytes a second below which the other way is tried
const SLOW: f64 = 150e3;
const LOOK: Duration = Duration::from_secs(3);
const HURRIED: u32 = 8;
const PATIENCE: Duration = Duration::from_secs(60);
const MOST_TRIES: u32 = 12;

/// How the files of a model are opened
pub type Fetch = fn(&Manifest, &ManifestFile) -> Result<Box<dyn Read>>;

/// Uses the network, and only when asked to install a model that is not built
/// in. The only other places that do are the crates `chain` and `tokens`, for
/// what the user asked about, `share`, while the user shares a worker or talks
/// to a shared one, and the module `gpu`, for a machine the user rents.
pub fn download(m: &Manifest, f: &ManifestFile) -> Result<Box<dyn Read>> {
    if let Some(bytes) = builtin::file(m, f) {
        return Ok(Box::new(bytes));
    }
    if !f.parts.is_empty() {
        ensure!(
            m.source.starts_with("https://"),
            "model source must use https"
        );
        let all = f.parts.iter().map(|p| format!("{}/{p}", m.source));
        // A connection that works is used again for the next part.
        let mut agent = ureq::agent();
        let open = move |url: &str, fresh| {
            if fresh {
                agent = ureq::agent();
            }
            open(&agent, url)
        };
        return Ok(Box::new(Parts::new(all.collect(), open)));
    }
    let url = match &f.from {
        Some(full) if full.contains("://") => full.clone(),
        other => {
            let path = other.as_ref().unwrap_or(&f.path);
            format!("{}/{}/{path}", m.source, m.revision)
        }
    };
    ensure!(url.starts_with("https://"), "model source must use https");
    let body = ureq::get(&url)
        .call()
        .with_context(|| url.clone())?
        .into_body();
    Ok(Box::new(body.into_reader()))
}

/// Pieces of a part; an empty one is its end.
type Pieces = Receiver<io::Result<Vec<u8>>>;

/// Reads in a thread of its own, so that a connection on which nothing comes
/// can be left. The thread ends when nobody listens, or at the time limit.
fn open(agent: &ureq::Agent, url: &str) -> Pieces {
    let (send, pieces) = mpsc::sync_channel(8);
    let (agent, url) = (agent.clone(), url.to_string());
    std::thread::spawn(move || {
        let read = || -> io::Result<()> {
            let reply = agent
                .get(&url)
                .config()
                .timeout_connect(Some(Duration::from_secs(20)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .timeout_recv_body(Some(Duration::from_secs(1200)))
                .build()
                .call()
                .map_err(io::Error::other)?;
            let mut body = reply.into_body().into_reader();
            loop {
                let mut piece = vec![0; 1 << 16];
                let n = body.read(&mut piece)?;
                piece.truncate(n);
                if send.send(Ok(piece)).is_err() || n == 0 {
                    return Ok(());
                }
            }
        };
        if let Err(e) = read() {
            let _ = send.send(Err(e));
        }
    });
    pieces
}

/// The parts of a file, one after another.
struct Parts<O> {
    /// Last first
    left: Vec<String>,
    open: O,
    now: Option<Pieces>,
    /// Bytes of this part already given out
    given: usize,
    /// Bytes to pass over: the server always starts at the beginning
    pass: usize,
    ready: io::Cursor<Vec<u8>>,
    tries: u32,
    /// Whether the last connection was given up
    fresh: bool,
    /// When the speed was last looked at, and what came since
    looked: Instant,
    since: usize,
}

impl<O: FnMut(&str, bool) -> Pieces> Parts<O> {
    fn new(mut all: Vec<String>, open: O) -> Self {
        all.reverse();
        Self {
            left: all,
            open,
            now: None,
            given: 0,
            pass: 0,
            ready: io::Cursor::default(),
            tries: 0,
            fresh: false,
            looked: Instant::now(),
            since: 0,
        }
    }

    fn connect(&mut self, url: &str) {
        let way = if self.tries % 2 == 1 {
            url.replacen(SITE, OTHER, 1)
        } else {
            url.to_string()
        };
        self.now = Some((self.open)(&way, std::mem::take(&mut self.fresh)));
        self.pass = self.given;
        (self.looked, self.since) = (Instant::now(), 0);
    }

    fn leave(&mut self) {
        self.now = None;
        self.tries += 1;
        self.fresh = true;
    }

    /// Takes in the next piece, or changes the connection.
    fn next(&mut self, url: &str) -> io::Result<()> {
        let Some(pieces) = &self.now else {
            self.connect(url);
            return Ok(());
        };
        // After some tries the network itself is slow, and we wait.
        let hurry = self.tries < HURRIED;
        let wait = if hurry { LOOK } else { PATIENCE };
        match pieces.recv_timeout(wait) {
            Ok(Ok(piece)) if piece.is_empty() => {
                if self.pass > 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                self.left.pop();
                (self.now, self.given) = (None, 0);
                // A way that works is kept for the next part.
                self.tries %= 2;
            }
            Ok(Ok(mut piece)) => {
                self.since += piece.len();
                let passed = self.pass.min(piece.len());
                self.pass -= passed;
                piece.drain(..passed);
                self.given += piece.len();
                self.ready = io::Cursor::new(piece);
                let time = self.looked.elapsed();
                if time > LOOK {
                    if hurry && (self.since as f64) < SLOW * time.as_secs_f64() {
                        self.leave();
                    }
                    (self.looked, self.since) = (Instant::now(), 0);
                }
            }
            other => {
                self.leave();
                if self.tries >= MOST_TRIES {
                    return Err(match other {
                        Ok(Err(e)) => e,
                        _ => io::ErrorKind::TimedOut.into(),
                    });
                }
            }
        }
        Ok(())
    }
}

impl<O: FnMut(&str, bool) -> Pieces> Read for Parts<O> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.ready.read(buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            let Some(url) = self.left.last().cloned() else {
                return Ok(0);
            };
            self.next(&url)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What comes over a connection, and whether it then ends well.
    fn sent(text: &str, whole: bool) -> Pieces {
        let (send, pieces) = mpsc::sync_channel(8);
        send.send(Ok(text.into())).unwrap();
        if whole {
            send.send(Ok(Vec::new())).unwrap();
        }
        pieces
    }

    #[test]
    fn parts_are_joined_also_when_a_connection_breaks() {
        let mut asked = Vec::new();
        let open = |url: &str, fresh: bool| {
            asked.push((url.to_string(), fresh));
            match (url.ends_with("/a"), fresh) {
                (true, false) => sent("hel", false),
                (true, true) => sent("hello ", true),
                _ => sent("world", true),
            }
        };
        let all = ["a", "b"].map(|p| format!("{SITE}{p}")).to_vec();
        let mut text = String::new();
        Parts::new(all, open).read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello world");
        let ways = [
            (format!("{SITE}a"), false),
            (format!("{OTHER}a"), true),
            (format!("{OTHER}b"), false),
        ];
        assert_eq!(asked, ways);
        let never = |_: &str, _: bool| mpsc::sync_channel(1).1;
        let mut parts = Parts::new(vec!["x".into()], never);
        assert!(parts.read(&mut [0; 9]).is_err());
    }
}

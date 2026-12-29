//! Commands for the public registry of workers.

use crate::app::open_page;
use anyhow::{Context, Result, ensure};
use chain::{
    Watch,
    node::{Network, Service},
    value::{address, pretty},
};
use clap::Subcommand;
use learn::versions::{Version, Workers};
use registry::{Agent, Contract, Entry, Notes, fingerprint, transaction};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, copy},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Subcommand)]
pub enum Registry {
    /// Choose the contract. One with other code than ours is refused.
    Use { address: String },
    /// Register a trained version of a worker. The first one also registers
    /// you as its creator.
    Add {
        worker: String,
        /// The version in use, if you leave it out
        #[arg(long)]
        version: Option<i64>,
        /// Show the entry for a wallet that is not in your browser
        #[arg(long)]
        print: bool,
    },
    /// Say for ever that a registered version should not be used any more
    Revoke {
        worker: String,
        version: i64,
        #[arg(long)]
        print: bool,
    },
    /// Say that this entry is your worker, after sending it another way
    Link { worker: String, id: u64 },
    /// Show which versions of your worker are registered
    Show { worker: String },
    /// See whether a file you were given is a registered version
    Check {
        /// Number of the worker in the registry
        id: u64,
        /// The file with what the worker learned
        file: PathBuf,
        /// The model it was made for, such as qwen3-1.7b
        #[arg(long)]
        model: String,
    },
}

/// Not an error for the person who asked for it
pub const STOPPED: &str = "stopped before anything was signed";

/// How the signing page is used: from the terminal or from the window
#[derive(Clone, Copy)]
pub struct Signing {
    /// Also show the address of the page in the terminal
    pub tell: bool,
    /// Asked every second whether to give up
    pub stop: fn() -> bool,
}

pub struct Desk<'a> {
    home: &'a Path,
    contract: Contract<'a>,
    pub notes: Notes,
}

pub fn node(home: &Path) -> Result<Service> {
    Service::new(&Watch::open(home)?.service(Network::Main)?)
}

/// Remember the contract, if it is a registry. Returns its address.
pub fn choose(home: &Path, node: &Service, at: &str) -> Result<(String, u64)> {
    let mut notes = Notes::load(home)?;
    let c = Contract::open(node, at)?;
    ensure!(
        (notes.workers.is_empty() && notes.sent.is_empty())
            || notes.contract.as_ref() == Some(&c.address),
        "your workers are registered in another contract, {}",
        notes.contract.as_deref().unwrap_or("which is not known")
    );
    notes.contract = Some(c.address.clone());
    notes.save(home)?;
    Ok((c.address.clone(), c.count()?))
}

/// What `add` did or found
pub struct Added {
    pub id: u64,
    pub number: i64,
    pub fingerprint: String,
    pub before: bool,
}

impl<'a> Desk<'a> {
    pub fn open(home: &'a Path, node: &'a Service) -> Result<Self> {
        let notes = Notes::load(home)?;
        let at = notes
            .contract
            .as_deref()
            .context("choose the registry first: langrad registry use 0x…")?;
        let contract = Contract::open(node, at)?;
        Ok(Self {
            home,
            contract,
            notes,
        })
    }

    pub fn agent(&self, worker: &str) -> Result<Option<Agent>> {
        let Some(id) = self.notes.workers.get(worker) else {
            return Ok(None);
        };
        self.contract
            .agent(*id)?
            .with_context(|| format!("number {id} is not in the registry"))
            .map(Some)
    }

    /// Every trained version with its fingerprint and its entry
    pub fn rows(&self, worker: &str) -> Result<Vec<(i64, String, Option<registry::Version>)>> {
        let a = self.agent(worker)?;
        marks(self.home, worker)?
            .into_iter()
            .map(|(v, mark)| {
                let there = match &a {
                    Some(a) => self.contract.find(a.id, &mark)?,
                    None => None,
                };
                Ok((v.number, mark, there))
            })
            .collect()
    }

    /// A first registration that was sent and is on the chain by now
    pub fn settle(&mut self, worker: &str) -> Result<()> {
        let Some((before, by)) = self.notes.sent.get(worker).cloned() else {
            return Ok(());
        };
        // Any version, in case another one is asked for now
        for (_, m) in marks(self.home, worker)? {
            if let Some(id) = self.contract.registered(before, &by, &m)? {
                self.notes.workers.insert(worker.into(), id);
                self.notes.sent.remove(worker);
                return self.notes.save(self.home);
            }
        }
        Ok(())
    }

    fn next(&self, worker: &str, mark: &str) -> Result<(Option<Agent>, Entry)> {
        let known = self.agent(worker)?;
        let fingerprint = mark.to_string();
        let entry = match &known {
            Some(a) => Entry::AddVersion {
                id: a.id,
                fingerprint,
            },
            None => Entry::Register { fingerprint },
        };
        Ok((known, entry))
    }

    pub fn add(&mut self, worker: &str, version: Option<i64>, how: Signing) -> Result<Added> {
        let (number, mark) = mine(self.home, worker, version)?;
        self.settle(worker)?;
        let (known, entry) = self.next(worker, &mark)?;
        let added = |id, before| Added {
            id,
            number,
            fingerprint: mark.clone(),
            before,
        };
        if let Some(a) = &known
            && self.contract.find(a.id, &mark)?.is_some()
        {
            return Ok(added(a.id, true));
        }
        let before = match self.notes.sent.get(worker) {
            Some((before, _)) => *before,
            None => self.contract.count()?,
        };
        let (contract, notes, home) = (&self.contract, &mut self.notes, self.home);
        let id = sign(
            home,
            &format!("Register {worker}, version {number}"),
            &contract.address,
            &entry,
            known.as_ref(),
            how,
            |by| {
                if known.is_none() {
                    notes.sent.insert(worker.into(), (before, by.into()));
                    notes.save(home)?;
                }
                Ok(())
            },
            |by| match &known {
                Some(a) => Ok(contract.find(a.id, &mark)?.map(|_| a.id)),
                None => contract.registered(before, by, &mark),
            },
        )?;
        if known.is_none() {
            self.notes.sent.remove(worker);
            self.notes.workers.insert(worker.into(), id);
            self.notes.save(self.home)?;
        }
        Ok(added(id, false))
    }

    /// The entry that revokes a version; nothing if it is revoked already
    fn revoking(&self, worker: &str, version: i64) -> Result<(Agent, String, Option<Entry>)> {
        let (_, mark) = mine(self.home, worker, Some(version))?;
        let a = self
            .agent(worker)?
            .with_context(|| format!("{worker} is not registered"))?;
        let v = self
            .contract
            .find(a.id, &mark)?
            .with_context(|| format!("version {version} is not registered"))?;
        let entry = (!v.revoked).then_some(Entry::Revoke {
            id: a.id,
            version: v.number,
        });
        Ok((a, mark, entry))
    }

    pub fn revoke(&self, worker: &str, version: i64, how: Signing) -> Result<()> {
        let (a, mark, entry) = self.revoking(worker, version)?;
        let Some(entry) = entry else {
            return Ok(());
        };
        sign(
            self.home,
            &format!("Revoke {worker}, version {version}, for ever"),
            &self.contract.address,
            &entry,
            Some(&a),
            how,
            |_| Ok(()),
            |_| {
                let now = self.contract.find(a.id, &mark)?;
                Ok(now.is_some_and(|v| v.revoked).then_some(a.id))
            },
        )?;
        Ok(())
    }
}

pub fn run(home: &Path, command: Registry, as_json: bool) -> Result<()> {
    let node = node(home)?;
    let how = Signing {
        tell: true,
        stop: || false,
    };
    if let Registry::Use { address } = &command {
        let (at, count) = choose(home, &node, address)?;
        println!("{}: {count} workers so far", pretty(&at));
        return Ok(());
    }
    let mut desk = Desk::open(home, &node)?;
    match command {
        Registry::Use { .. } => unreachable!("done above"),
        Registry::Add {
            worker,
            version,
            print: true,
        } => {
            let (_, mark) = mine(home, &worker, version)?;
            desk.settle(&worker)?;
            let (known, entry) = desk.next(&worker, &mark)?;
            show_entry(&desk.contract.address, &entry, as_json);
            if known.is_none() {
                eprintln!("afterwards: langrad registry link {worker} NUMBER");
            }
        }
        Registry::Add {
            worker, version, ..
        } => {
            let a = desk.add(&worker, version, how)?;
            if as_json {
                println!(
                    "{}",
                    json!({"id": a.id, "version": a.number, "fingerprint": a.fingerprint})
                );
            } else {
                let when = if a.before { " already" } else { "" };
                println!(
                    "{worker}, version {}, is registered{when}. Its number is {}.",
                    a.number, a.id
                );
            }
        }
        Registry::Revoke {
            worker,
            version,
            print,
        } => {
            if print && let (_, _, Some(entry)) = desk.revoking(&worker, version)? {
                show_entry(&desk.contract.address, &entry, as_json);
                return Ok(());
            }
            desk.revoke(&worker, version, how)?;
            println!("version {version} is revoked");
        }
        Registry::Link { worker, id } => {
            ensure!(
                !desk.notes.workers.contains_key(&worker),
                "{worker} has the number {} already",
                desk.notes.workers[&worker]
            );
            desk.contract
                .agent(id)?
                .with_context(|| format!("nothing is registered as number {id}"))?;
            let mut found = false;
            for (_, mark) in marks(home, &worker)? {
                found |= desk.contract.find(id, &mark)?.is_some();
            }
            ensure!(found, "number {id} holds no version of {worker}");
            desk.notes.workers.insert(worker.clone(), id);
            desk.notes.sent.remove(&worker);
            desk.notes.save(home)?;
            println!("{worker} is number {id}");
        }
        Registry::Show { worker } => {
            desk.settle(&worker)?;
            let (a, rows) = (desk.agent(&worker)?, desk.rows(&worker)?);
            if as_json {
                let rows: Vec<_> = rows
                    .iter()
                    .map(|(n, mark, there)| {
                        json!({"version": n, "fingerprint": mark, "registered": there})
                    })
                    .collect();
                println!("{}", json!({"agent": a, "versions": rows}));
                return Ok(());
            }
            match &a {
                Some(a) => println!(
                    "number {}, creator {}, owner {}",
                    a.id,
                    pretty(&a.creator),
                    pretty(&a.owner)
                ),
                None => println!("not registered"),
            }
            for (n, mark, there) in rows {
                let state = there.map_or("not registered", |v| state(v.revoked));
                println!("version {n}\t{state}\t{mark}");
            }
        }
        Registry::Check { id, file, model } => {
            let mut hash = Sha256::new();
            let mut f = File::open(&file).with_context(|| file.display().to_string())?;
            copy(&mut f, &mut hash)?;
            let mark = fingerprint(&model, &format!("{:x}", hash.finalize()))?;
            let a = desk
                .contract
                .agent(id)?
                .with_context(|| format!("nothing is registered as number {id}"))?;
            let v = desk.contract.find(id, &mark)?;
            if as_json {
                println!(
                    "{}",
                    json!({"agent": a, "fingerprint": mark, "registered": v})
                );
                return Ok(());
            }
            let v = v.with_context(|| {
                format!("this file, made for {model}, is no version of number {id}")
            })?;
            println!(
                "This is version {} of number {id}: {}.\ncreator {}\nowner   {}\n\
                 This says who registered it, not that it is good or safe.",
                v.number,
                state(v.revoked),
                pretty(&a.creator),
                pretty(&a.owner)
            );
        }
    }
    Ok(())
}

fn state(revoked: bool) -> &'static str {
    if revoked { "REVOKED" } else { "registered" }
}

fn marks(home: &Path, worker: &str) -> Result<Vec<(Version, String)>> {
    let workers = Workers::open(home)?;
    let model = workers.model(worker)?;
    let all = workers.versions(worker)?;
    all.into_iter()
        .map(|v| Ok((v.clone(), fingerprint(&model, &v.sha256)?)))
        .collect()
}

fn mine(home: &Path, worker: &str, version: Option<i64>) -> Result<(i64, String)> {
    let all = marks(home, worker)?;
    let found = match version {
        Some(n) => all.into_iter().find(|(v, _)| v.number == n),
        None => all.into_iter().find(|(v, _)| v.active),
    };
    let (v, mark) = found.with_context(|| match version {
        Some(n) => format!("{worker} has no trained version {n}"),
        None => format!("{worker} uses no trained version; there is nothing of yours to register"),
    })?;
    Ok((v.number, mark))
}

fn show_entry(at: &str, entry: &Entry, as_json: bool) {
    if as_json {
        println!("{}", transaction(&pretty(at), entry));
    } else {
        println!(
            "network\t{} ({})",
            Network::Main.name(),
            Network::Main.number()
        );
        println!("to\t{}\nvalue\t0\ndata\t{}", pretty(at), entry.data());
    }
}

/// The page where the person signs. It is opened under a secret address, and
/// what it reports is only used to look at the chain.
fn page(title: &str, at: &str, entry: &Entry, owner: Option<&Agent>, nonce: &str) -> String {
    let ask = json!({
        "transaction": transaction(&pretty(at), entry),
        "chain": {
            "chainId": format!("0x{:x}", Network::Main.number()),
            "chainName": "Robinhood Chain",
            "nativeCurrency": {"name": "Ether", "symbol": "ETH", "decimals": 18},
            "rpcUrls": [Network::Main.service()],
            "blockExplorerUrls": [Network::Main.explorer()],
        },
    });
    include_str!("registry.html")
        .replace("__TITLE__", title)
        .replace("__CONTRACT__", &pretty(at))
        .replace("__DATA__", &entry.data())
        .replace("__NONCE__", nonce)
        .replace("__OWNER__", owner.map_or("", |a| a.owner.as_str()))
        .replace("__ASK__", &ask.to_string())
}

fn secret() -> Result<String> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

#[allow(clippy::too_many_arguments)]
/// Lets the person sign in their browser, and returns when `done` finds the
/// entry on the chain.
fn sign(
    home: &Path,
    title: &str,
    at: &str,
    entry: &Entry,
    owner: Option<&Agent>,
    how: Signing,
    sent: impl FnMut(&str) -> Result<()>,
    done: impl Fn(&str) -> Result<Option<u64>>,
) -> Result<u64> {
    let server = Server::http("127.0.0.1:0").map_err(|e| anyhow::anyhow!("no local page: {e}"))?;
    let host = server.server_addr().to_string();
    let (path, nonce) = (format!("/{}", secret()?), secret()?);
    let page = page(title, at, entry, owner, &nonce);
    let url = format!("http://{host}{path}");
    if how.tell {
        eprintln!("Sign in the browser with your wallet. If no page opens, open this one:\n{url}");
    }
    let opened = open_page(home, &url).context("the browser did not open");
    match opened {
        Err(e) if how.tell => eprintln!("{e:#}"),
        other => other?,
    }
    serve(&server, &path, &page, &nonce, how.stop, sent, done)
}

fn serve(
    server: &Server,
    path: &str,
    page: &str,
    nonce: &str,
    stop: fn() -> bool,
    mut sent: impl FnMut(&str) -> Result<()>,
    done: impl Fn(&str) -> Result<Option<u64>>,
) -> Result<u64> {
    let host = server.server_addr().to_string();
    let end = Instant::now() + Duration::from_secs(15 * 60);
    while Instant::now() < end {
        ensure!(!stop(), STOPPED);
        let Some(mut request) = server.recv_timeout(Duration::from_secs(1))? else {
            continue;
        };
        let ours = request.url() == path
            && request
                .headers()
                .iter()
                .any(|h| h.field.equiv("Host") && h.value.as_str() == host);
        if !ours {
            request.respond(Response::empty(404))?;
            continue;
        }
        if *request.method() == Method::Get {
            respond(request, page, nonce)?;
            continue;
        }
        let mut by = String::new();
        request.as_reader().take(100).read_to_string(&mut by)?;
        let found = address(&by).and_then(|by| {
            sent(&by)?;
            wait(&by, &done)
        });
        let (text, found) = match found {
            Ok(id) => (
                format!("Done. The number is {id}. You can close this page."),
                Ok(id),
            ),
            Err(e) => (format!("It was sent, but: {e:#}"), Err(e)),
        };
        // The entry is what counts, also when the page was closed already.
        let _ = request.respond(Response::from_string(text));
        return found;
    }
    anyhow::bail!("nothing was signed within 15 minutes; nothing was registered")
}

fn wait(by: &str, done: impl Fn(&str) -> Result<Option<u64>>) -> Result<u64> {
    let mut last = None;
    for _ in 0..40 {
        match done(by) {
            Ok(Some(id)) => return Ok(id),
            Ok(None) => last = None,
            Err(e) => last = Some(e),
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("it is not on the chain yet")))
        .context("look in your wallet whether it went through. Then run this command again: it looks first and does not register twice")
}

fn respond(request: Request, page: &str, nonce: &str) -> Result<()> {
    let policy = format!(
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; \
         connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
    );
    let mut answer = Response::from_string(page);
    for (name, value) in [
        ("Content-Type", "text/html; charset=utf-8"),
        ("Content-Security-Policy", policy.as_str()),
        ("Referrer-Policy", "no-referrer"),
        ("Cache-Control", "no-store"),
    ] {
        answer.add_header(Header::from_bytes(name, value).expect("a plain header"));
    }
    Ok(request.respond(answer)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, io::Write, net::TcpStream};

    #[test]
    fn only_the_secret_page_reports_a_wallet() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let host = server.server_addr().to_string();
        let to = host.clone();
        let visitor = std::thread::spawn(move || {
            let say = |method: &str, path: &str, host: &str, body: &str| {
                let mut s = TcpStream::connect(&to).unwrap();
                write!(
                    s,
                    "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                let mut answer = String::new();
                s.read_to_string(&mut answer).unwrap();
                answer
            };
            let ann = "0x00000000000000000000000000000000000000a1";
            [
                say("POST", "/other", &to, ann),
                say("POST", "/secret", "evil.example", ann),
                say("GET", "/secret", &to, ""),
                say("POST", "/secret", &to, ann),
            ]
        });
        let seen = RefCell::new(Vec::new());
        let sent = |by: &str| {
            seen.borrow_mut().push(by.to_string());
            Ok(())
        };
        let id = serve(
            &server,
            "/secret",
            "the page",
            "n0",
            || false,
            sent,
            |_| Ok(Some(7)),
        );
        assert_eq!(id.unwrap(), 7);
        let [other, evil, page, done] = visitor.join().unwrap();
        assert!(other.contains("404") && evil.contains("404"));
        assert!(page.contains("the page") && page.contains("script-src 'nonce-n0'"));
        assert!(done.contains("The number is 7"));
        assert_eq!(seen.borrow().len(), 1);
    }

    #[test]
    fn the_page_shows_what_is_signed() {
        let at = "0x00000000000000000000000000000000000000aa";
        let entry = Entry::Revoke { id: 3, version: 2 };
        let owner = Agent {
            id: 3,
            creator: at.into(),
            owner: at.into(),
            versions: 2,
        };
        let p = page("Revoke dev", at, &entry, Some(&owner), "n0");
        assert!(!p.contains("__"), "something was not filled in");
        assert_eq!(p.matches(&entry.data()).count(), 2);
        assert!(p.contains("\"chainId\":\"0x1237\""));
        assert!(p.contains("\"value\":\"0x0\""));
        assert!(p.contains(&format!("owner = \"{at}\"")));
        assert!(p.contains("nonce=\"n0\""));
    }
}

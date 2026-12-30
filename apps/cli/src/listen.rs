//! Takes messages from other programs on this computer that start a workflow.
//! Whether a message counts is decided by its signature, in `automate`.

use anyhow::{Context, Result, ensure};
use automate::{Automations, REFUSED, Received};
use serde_json::{Value, json};
use std::{
    io::Read,
    net::SocketAddr,
    path::Path,
    sync::{Arc, mpsc::Sender},
};
use tiny_http::{Method, Request, Response, Server};

/// So that one slow sender does not hold up the others
const AT_ONCE: usize = 4;
const BIGGEST: usize = 256 << 10;

struct Message {
    workflow: i64,
    id: String,
    sent: i64,
    signature: String,
    body: Vec<u8>,
}

/// Status and answer
type Answer = (u16, Value);

fn wrong(status: u16, why: &str) -> Answer {
    (status, json!({"error": why}))
}

/// Everything is looked at before the body is read.
fn read(r: &mut Request) -> Result<Message, Answer> {
    let workflow = r
        .url()
        .strip_prefix("/workflows/")
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| wrong(404, "send to /workflows/NUMBER"))?;
    if *r.method() != Method::Post {
        return Err(wrong(405, "use POST"));
    }
    let header = |name: &'static str| {
        let mut all = r.headers().iter().filter(|h| h.field.equiv(name));
        match (all.next(), all.next()) {
            (Some(h), None) => Ok(h.value.as_str().to_string()),
            _ => Err(wrong(400, &format!("give the header {name} once"))),
        }
    };
    let id = header("Langrad-Id")?;
    let signature = header("Langrad-Signature")?;
    let sent = header("Langrad-Time")?
        .parse()
        .map_err(|_| wrong(400, "Langrad-Time is the time in seconds since 1970"))?;
    match r.body_length() {
        None => return Err(wrong(411, "give the length of the message")),
        Some(n) if n > BIGGEST => return Err(wrong(413, "the message is too big")),
        _ => {}
    }
    let mut body = Vec::new();
    r.as_reader()
        .take(BIGGEST as u64)
        .read_to_end(&mut body)
        .map_err(|_| wrong(400, "the message broke off"))?;
    Ok(Message {
        workflow,
        id,
        sent,
        signature,
        body,
    })
}

fn take(home: &Path, m: &Message) -> Answer {
    let received = learn::now().and_then(|now| {
        Automations::open(home)?.receive(m.workflow, &m.id, m.sent, &m.signature, &m.body, now)
    });
    match received {
        Ok(Received::New(run)) => (202, json!({"run": run, "repeated": false})),
        Ok(Received::Repeated(run)) => (200, json!({"run": run, "repeated": true})),
        Err(e) if e.to_string() == REFUSED => wrong(401, REFUSED),
        // Trouble here is not the business of the sender, who may try again.
        Err(e) if automate::is_trouble(&e) => wrong(500, "it could not be saved; try again"),
        Err(e) => wrong(400, &e.to_string()),
    }
}

/// Listen beside the caller, on this computer only. `woken` gets a word for
/// each new run, so that it need not wait.
pub fn start(home: &Path, port: u16, woken: Sender<()>) -> Result<SocketAddr> {
    let server = Server::http(("127.0.0.1", port))
        .map_err(|e| anyhow::anyhow!("{e}"))
        .with_context(|| format!("listening on port {port}"))?;
    let at = server.server_addr().to_ip().context("no address")?;
    ensure!(at.ip().is_loopback(), "it would listen to other computers");
    let server = Arc::new(server);
    for _ in 0..AT_ONCE {
        let (server, home, woken) = (server.clone(), home.to_path_buf(), woken.clone());
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let (status, text) = match read(&mut request) {
                    Ok(m) => take(&home, &m),
                    Err(a) => a,
                };
                let json = "Content-Type: application/json"
                    .parse::<tiny_http::Header>()
                    .expect("a valid header");
                let _ = request.respond(
                    Response::from_string(text.to_string())
                        .with_status_code(status)
                        .with_header(json),
                );
                if status == 202 {
                    let _ = woken.send(());
                }
            }
        });
    }
    Ok(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use automate::{Trigger, sign};
    use std::{io::Write, net::TcpStream, sync::mpsc::channel, time::Duration};

    fn ask(at: SocketAddr, text: &str) -> String {
        let mut s = TcpStream::connect(at).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(text.as_bytes()).unwrap();
        let mut all = String::new();
        s.read_to_string(&mut all).unwrap();
        all
    }

    fn post(at: SocketAddr, workflow: i64, id: &str, sent: i64, sig: &str, body: &str) -> String {
        ask(
            at,
            &format!(
                "POST /workflows/{workflow} HTTP/1.1\r\nHost: {at}\r\nConnection: close\r\n\
                 Langrad-Id: {id}\r\nLangrad-Time: {sent}\r\nLangrad-Signature: {sig}\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    #[test]
    fn a_signed_message_starts_a_workflow_once() {
        let home = std::env::temp_dir().join(format!("langrad-listen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let mut a = Automations::open(&home).unwrap();
        let w = r#"{"name":"n","trigger":"webhook","actions":[{"note":{"text":"{{who}}"}}]}"#;
        let w: automate::Workflow = serde_json::from_str(w).unwrap();
        assert_eq!(w.trigger, Trigger::Webhook);
        let now = learn::now().unwrap();
        let id = a.add(&w, now).unwrap();
        let secret = a.webhook_secret(id).unwrap();
        let (woken, wakes) = channel();
        let at = start(&home, 0, woken).unwrap();

        let body = r#"{"who":"Ann"}"#;
        let sig = sign(&secret, "m-1", now, body.as_bytes());
        let first = post(at, id, "m-1", now, &sig, body);
        assert!(first.starts_with("HTTP/1.1 202"), "{first}");
        wakes.recv_timeout(Duration::from_secs(10)).unwrap();
        let again = post(at, id, "m-1", now, &sig, body);
        assert!(again.starts_with("HTTP/1.1 200"), "{again}");
        assert!(again.contains("\"repeated\":true"), "{again}");

        // The same answer for a wrong signature and an unknown workflow
        let bad = "0".repeat(64);
        let one = post(at, id, "m-2", now, &bad, body);
        let two = post(at, id + 1, "m-2", now, &sig, body);
        for r in [&one, &two] {
            assert!(r.starts_with("HTTP/1.1 401"), "{r}");
            assert!(r.contains(REFUSED), "{r}");
        }
        a.pause(id, now).unwrap();
        let sig = sign(&secret, "m-3", now, body.as_bytes());
        let paused = post(at, id, "m-3", now, &sig, body);
        assert!(paused.starts_with("HTTP/1.1 400"), "{paused}");
        assert!(paused.contains("paused"), "{paused}");

        // Refused before anything of the message is read
        let head = format!("Host: {at}\r\nConnection: close\r\n");
        let named = "Langrad-Id: m\r\nLangrad-Time: 1\r\nLangrad-Signature: 00\r\n";
        for (text, status) in [
            (format!("GET /workflows/1 HTTP/1.1\r\n{head}\r\n"), 405),
            (format!("GET / HTTP/1.1\r\n{head}\r\n"), 404),
            (
                format!("POST /workflows/1 HTTP/1.1\r\n{head}Content-Length: 0\r\n\r\n"),
                400,
            ),
            (
                format!(
                    "POST /workflows/1 HTTP/1.1\r\n{head}{named}Langrad-Id: n\r\nContent-Length: 0\r\n\r\n"
                ),
                400,
            ),
            (
                format!(
                    "POST /workflows/1 HTTP/1.1\r\n{head}{named}Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
                ),
                411,
            ),
            (
                format!(
                    "POST /workflows/1 HTTP/1.1\r\n{head}{named}Content-Length: 999999999\r\n\r\n"
                ),
                413,
            ),
        ] {
            let r = ask(at, &text);
            assert!(r.starts_with(&format!("HTTP/1.1 {status}")), "{text}{r}");
        }
        assert!(wakes.try_recv().is_err());
        // Windows erases no file that is still open.
        drop(a);
        std::fs::remove_dir_all(&home).unwrap();
    }
}

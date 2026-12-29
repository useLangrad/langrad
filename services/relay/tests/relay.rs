//! A real relay on this computer, with raw connections. What is inside the
//! messages does not matter here, so plain bytes stand for sealed ones.

use base64::{Engine, prelude::BASE64_STANDARD};
use relay::{Config, Limits, Running, address_of};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;
use tungstenite::{Message, WebSocket, client::IntoClientRequest};

const PAGE: &str = "https://page.example";
const ANN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BOB: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Test {
    runtime: Runtime,
    relay: Option<Running>,
    address: SocketAddr,
}

impl Test {
    fn new(change: impl FnOnce(&mut Limits)) -> Self {
        Self::with(false, change)
    }

    fn with(behind_proxy: bool, change: impl FnOnce(&mut Limits)) -> Self {
        let mut limits = Limits {
            requests: 1000,
            for_one_address: 100,
            ..Default::default()
        };
        change(&mut limits);
        let runtime = Runtime::new().unwrap();
        let config = Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            origins: vec![PAGE.into()],
            behind_proxy,
            limits,
        };
        let relay = runtime.block_on(relay::start(config)).unwrap();
        Self {
            address: relay.address,
            relay: Some(relay),
            runtime,
        }
    }

    fn socket(&self) -> Socket {
        Socket::open(self.address)
    }

    fn computer(&self, secret: &str) -> Socket {
        let mut c = self.socket();
        c.say(json!({ "secret": secret }));
        assert_eq!(c.told(), json!({"ready": address_of(secret)}));
        c
    }

    fn browser(&self, secret: &str) -> Socket {
        let mut b = self.socket();
        b.say(json!({"address": address_of(secret)}));
        assert_eq!(b.told(), json!({"ready": true}));
        b
    }

    /// Status and body of one request
    fn post(&self, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String) {
        request(self.address, "POST", path, headers, body)
    }

    fn waiting(&self) -> usize {
        self.relay.as_ref().unwrap().waiting()
    }
}

fn request(
    to: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> (u16, String) {
    let mut s = TcpStream::connect(to).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (n, v) in headers {
        head += &format!("{n}: {v}\r\n");
    }
    // A refused body can end the connection while it is still being sent.
    let _ = s.write_all(&[head.as_bytes(), b"\r\n", body].concat());
    let mut all = Vec::new();
    let _ = s.read_to_end(&mut all);
    let text = String::from_utf8_lossy(&all).into_owned();
    let status = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let whole = if method == "OPTIONS" { head } else { body };
    (status, whole.to_string())
}

struct Socket(WebSocket<TcpStream>);

impl Socket {
    fn try_open(to: SocketAddr, headers: &[(&str, &str)]) -> Result<Self, String> {
        let stream = TcpStream::connect(to).map_err(|e| e.to_string())?;
        let limit = Some(Duration::from_secs(10));
        stream.set_read_timeout(limit).unwrap();
        let mut ask = format!("ws://{to}/v1/connect")
            .into_client_request()
            .unwrap();
        for (n, v) in headers {
            let name: tungstenite::http::HeaderName = n.parse().unwrap();
            ask.headers_mut().insert(name, v.parse().unwrap());
        }
        match tungstenite::client(ask, stream) {
            Ok((s, _)) => Ok(Self(s)),
            Err(e) => Err(e.to_string()),
        }
    }

    fn open(to: SocketAddr) -> Self {
        Self::try_open(to, &[]).unwrap()
    }

    fn say(&mut self, v: Value) {
        self.0.send(Message::text(v.to_string())).unwrap();
    }

    fn send(&mut self, bytes: &[u8]) {
        self.0.send(Message::binary(bytes.to_vec())).unwrap();
    }

    fn send_to(&mut self, channel: u32, bytes: &[u8]) {
        self.send(&[&channel.to_be_bytes(), bytes].concat());
    }

    fn next(&mut self) -> Message {
        loop {
            match self.0.read().unwrap() {
                Message::Ping(_) | Message::Pong(_) => {}
                m => return m,
            }
        }
    }

    fn told(&mut self) -> Value {
        match self.next() {
            Message::Text(t) => serde_json::from_str(&t).unwrap(),
            other => panic!("not a text: {other:?}"),
        }
    }

    fn bytes(&mut self) -> Vec<u8> {
        match self.next() {
            Message::Binary(b) => b.to_vec(),
            other => panic!("not sealed: {other:?}"),
        }
    }

    /// The code with which the relay closed, whatever came before
    fn closed(&mut self) -> u16 {
        loop {
            match self.0.read() {
                Ok(Message::Close(Some(f))) => return f.code.into(),
                Ok(_) => {}
                Err(e) => panic!("no reason: {e}"),
            }
        }
    }

    /// The number the relay gave to a browser that just came
    fn joined(&mut self) -> u32 {
        self.told()["joined"].as_u64().unwrap() as u32
    }
}

#[test]
fn addresses_are_made_as_the_computer_makes_them() {
    assert_eq!(address_of(ANN), sync::address_of(ANN));
    assert!(Limits::default().message >= sync::MAX_FRAME);
}

#[test]
fn messages_reach_only_their_own_computer_and_browser() {
    let t = Test::new(|_| ());
    let (mut ann, mut bob) = (t.computer(ANN), t.computer(BOB));
    let (mut a1, mut b1) = (t.browser(ANN), t.browser(BOB));
    let one = ann.joined();
    let mut a2 = t.browser(ANN);
    let two = ann.joined();
    assert_ne!(one, two);
    let other = bob.joined();
    for n in 0..50_u8 {
        a1.send(&[1, n]);
        a2.send(&[2, n]);
        b1.send(&[3, n]);
        ann.send_to(one, &[11, n]);
        ann.send_to(two, &[12, n]);
        bob.send_to(other, &[13, n]);
    }
    // Numbers of others are known to nobody and lead nowhere.
    ann.send_to(77, b"lost");
    let mut seen = (Vec::new(), Vec::new());
    for _ in 0..100 {
        let m = ann.bytes();
        match (&m[..4], m[4]) {
            (c, 1) if c == one.to_be_bytes() => seen.0.push(m[5]),
            (c, 2) if c == two.to_be_bytes() => seen.1.push(m[5]),
            _ => panic!("a message of somebody else"),
        }
    }
    let order: Vec<u8> = (0..50).collect();
    assert_eq!(seen, (order.clone(), order.clone()));
    for n in 0..50 {
        assert_eq!(a1.bytes(), [11, n]);
        assert_eq!(a2.bytes(), [12, n]);
        assert_eq!(b1.bytes(), [13, n]);
        assert_eq!(&bob.bytes()[4..], [3, n]);
    }
    drop(a1);
    assert_eq!(ann.told(), json!({ "left": one }));
    assert_eq!(t.waiting(), 0);
}

#[test]
fn a_room_is_for_one_computer_and_only_for_a_while() {
    let t = Test::new(|l| l.room = Duration::from_millis(1500));
    let (mut ann, mut bob) = (t.computer(ANN), t.computer(BOB));
    let enter = |room: &str| {
        let mut b = t.socket();
        b.say(json!({ "room": room }));
        b
    };
    assert_eq!(enter("K7QMR").closed(), 4001);
    ann.say(json!({"room": "K7QMR"}));
    assert_eq!(ann.told(), json!({"room": "K7QMR"}));
    bob.say(json!({"room": "K7QMR"}));
    assert_eq!(bob.told(), json!({"room_taken": "K7QMR"}));
    let mut b = enter("K7QMR");
    assert_eq!(b.told(), json!({"ready": true}));
    let joined = ann.told();
    assert_eq!(joined["room"], "K7QMR");
    // Closing the room keeps the browser that is already in.
    ann.say(json!({ "room": null }));
    b.send(b"hello");
    assert_eq!(&ann.bytes()[4..], b"hello");
    assert_eq!(enter("K7QMR").closed(), 4001);
    bob.say(json!({"room": "K7QMR"}));
    assert_eq!(bob.told(), json!({"room": "K7QMR"}));
    std::thread::sleep(Duration::from_millis(1600));
    assert_eq!(enter("K7QMR").closed(), 4001);
    for wrong in ["k7qmr", "K7QM", "K7QMR-4XTPW", "../..", ""] {
        assert_eq!(enter(wrong).closed(), 4006, "{wrong}");
    }
}

#[test]
fn a_removed_browser_gets_nothing_more() {
    let t = Test::new(|_| ());
    let mut ann = t.computer(ANN);
    let (mut a, mut b) = (t.browser(ANN), t.browser(ANN));
    let (one, two) = (ann.joined(), ann.joined());
    ann.send_to(one, b"before");
    assert_eq!(a.bytes(), b"before");
    ann.say(json!({ "drop": one }));
    ann.send_to(one, b"after");
    ann.send_to(two, b"still here");
    assert_eq!(a.closed(), 4003);
    assert_eq!(b.bytes(), b"still here");
    assert_eq!(ann.told(), json!({ "left": one }));
}

#[test]
fn a_computer_that_comes_back_replaces_its_old_connection() {
    let t = Test::new(|_| ());
    let mut old = t.computer(ANN);
    let mut a = t.browser(ANN);
    old.joined();
    let mut new = t.computer(ANN);
    assert_eq!(old.closed(), 4005);
    assert_eq!(a.closed(), 4002);
    let mut a = t.browser(ANN);
    let one = new.joined();
    // The end of the old connection does not close the new one.
    drop(old);
    std::thread::sleep(Duration::from_millis(200));
    a.send(b"x");
    assert_eq!(new.bytes(), [&one.to_be_bytes()[..], b"x"].concat());
    drop(new);
    assert_eq!(a.closed(), 4002);
    let mut late = t.socket();
    late.say(json!({"address": address_of(ANN)}));
    assert_eq!(late.closed(), 4002);
}

#[test]
fn wrong_messages_end_only_the_connection_they_came_from() {
    let t = Test::new(|l| l.hello = Duration::from_millis(500));
    let mut ann = t.computer(ANN);
    let mut good = t.browser(ANN);
    let one = ann.joined();
    let end = |first: Message| {
        let mut s = t.socket();
        s.0.send(first).unwrap();
        s.closed()
    };
    for text in [
        "",
        "{}",
        "[]",
        r#"{"secret":"abc"}"#,
        r#"{"address":"abc"}"#,
        r#"{"address":"../../../../../../../../../../../.."}"#,
        r#"{"other":1}"#,
        r#"{"secret":"a","address":"b"}"#,
    ] {
        assert_eq!(end(Message::text(text)), 4006, "{text}");
    }
    assert_eq!(end(Message::binary(vec![1])), 4006);
    assert_eq!(t.socket().closed(), 4010);
    // Only a computer gives orders.
    let mut b = t.browser(ANN);
    let two = ann.joined();
    b.say(json!({ "drop": one }));
    assert_eq!(b.closed(), 4006);
    assert_eq!(ann.told(), json!({ "left": two }));
    let mut b = t.browser(ANN);
    ann.joined();
    let _ = b.0.send(Message::binary(vec![0; 40_000]));
    assert_eq!(b.closed(), 4008);
    let mut bob = t.computer(BOB);
    bob.send(&[0, 0, 0, 1]);
    assert_eq!(bob.closed(), 4006);
    let mut bob = t.computer(BOB);
    bob.say(json!({"room": "../.."}));
    assert_eq!(bob.closed(), 4006);
    ann.send_to(one, b"fine");
    assert_eq!(good.bytes(), b"fine");
}

#[test]
fn a_flood_is_slowed_and_harms_nobody_else() {
    let t = Test::new(|l| {
        l.messages = 100;
        l.patience = Duration::from_millis(300);
        l.waiting_bytes = 200_000;
    });
    let mut ann = t.computer(ANN);
    let mut bad = t.browser(ANN);
    let one = ann.joined();
    let mut good = t.browser(ANN);
    let two = ann.joined();
    let start = Instant::now();
    let flood = std::thread::spawn(move || {
        for _ in 0..1000 {
            if bad.0.send(Message::binary(vec![7; 100])).is_err() {
                break;
            }
        }
        bad
    });
    std::thread::sleep(Duration::from_millis(100));
    good.send(b"hello");
    let mut count = 0;
    while ann.bytes()[4..] != b"hello"[..] {
        count += 1;
    }
    assert!(start.elapsed() < Duration::from_secs(2));
    while start.elapsed() < Duration::from_secs(3) {
        ann.bytes();
        count += 1;
    }
    // Two hundred at once and a hundred in each second
    assert!((300..700).contains(&count), "{count} messages in 3 s");
    let _bad = flood.join().unwrap();

    // The flooding browser does not read. Everything for it is thrown away
    // together, and the other one is served.
    let mut most = 0;
    for _ in 0..600 {
        ann.send_to(one, &[1; 32_000]);
        most = most.max(t.waiting());
    }
    // The limit, and at most two messages that are just being refused
    assert!(most <= 264_000, "{most} bytes waited");
    ann.send_to(two, b"served");
    assert_eq!(good.bytes(), b"served");
    assert!(t.waiting() < 400_000);
    loop {
        if let Message::Text(t) = ann.next() {
            assert_eq!(t.as_str(), json!({ "left": one }).to_string());
            break;
        }
    }
    let end = Instant::now() + Duration::from_secs(5);
    while t.waiting() > 0 {
        assert!(Instant::now() < end, "{} bytes are left", t.waiting());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_computer_that_does_not_read_costs_little_memory() {
    let t = Test::new(|l| {
        l.messages = 100_000;
        l.bytes = 100_000_000;
        l.delivery = Duration::from_secs(1);
    });
    let mut ann = t.computer(ANN);
    let mut b = t.browser(ANN);
    ann.joined();
    let mut most = 0;
    for _ in 0..3000 {
        if b.0.send(Message::binary(vec![7; 32_000])).is_err() {
            break;
        }
        most = most.max(t.waiting());
    }
    assert!(most <= Limits::default().waiting_bytes, "{most}");
    assert!(b.0.send(Message::binary(vec![7])).is_err() || matches!(b.closed(), 4002 | 4004));
}

#[test]
fn connections_are_limited_for_one_address_and_for_all() {
    let t = Test::new(|l| l.for_one_address = 3);
    let mut all: Vec<_> = (0..3).map(|_| t.socket()).collect();
    assert!(Socket::try_open(t.address, &[]).is_err());
    all.pop();
    std::thread::sleep(Duration::from_millis(200));
    t.socket();
    let t = Test::new(|l| l.connections = 2);
    let _all = (t.socket(), t.socket());
    let refused = Socket::try_open(t.address, &[]);
    assert!(refused.is_err_and(|e| e.contains("503")));
    // Browsers of one computer
    let t = Test::new(|l| l.browsers = 4);
    let _ann = t.computer(ANN);
    let _two = (t.browser(ANN), t.browser(ANN));
    let mut third = t.socket();
    third.say(json!({"address": address_of(ANN)}));
    assert_eq!(third.closed(), 4007);
    // Requests
    let t = Test::new(|l| l.requests = 1);
    let answers: Vec<u16> = (0..15)
        .map(|_| request(t.address, "GET", "/health", &[], b"").0)
        .collect();
    assert_eq!(answers[..10], [200; 10]);
    assert_eq!(answers[14], 429);
}

#[test]
fn behind_a_proxy_only_its_own_word_counts() {
    let t = Test::with(true, |l| {
        l.for_one_address = 1;
        l.requests = 1000;
    });
    assert_eq!(request(t.address, "GET", "/health", &[], b"").0, 200);
    let from = |a| Socket::try_open(t.address, &[("x-forwarded-for", a)]);
    assert!(Socket::try_open(t.address, &[]).is_err());
    assert!(from("nonsense").is_err());
    let _one = from("1.1.1.1").unwrap();
    assert!(from("1.1.1.1").is_err());
    // A visitor can invent the first part, not the last.
    assert!(from("9.9.9.9, 1.1.1.1").is_err());
    let _two = from("1.1.1.1, 2.2.2.2").unwrap();
}

#[test]
fn only_known_pages_may_use_it() {
    let t = Test::new(|_| ());
    let from = |o| Socket::try_open(t.address, &[("origin", o)]);
    assert!(from(PAGE).is_ok());
    for bad in [
        "https://evil.example",
        "null",
        "https://page.example.evil",
        "http://page.example",
    ] {
        assert!(from(bad).is_err_and(|e| e.contains("403")), "{bad}");
        assert_eq!(t.post("/v1/open", &[("origin", bad)], b"{}").0, 403);
    }
    let (status, head) = request(t.address, "OPTIONS", "/v1/send", &[("origin", PAGE)], b"");
    assert_eq!(status, 204);
    let head = head.to_lowercase();
    assert!(head.contains(&format!("access-control-allow-origin: {PAGE}")));
    assert!(head.contains("x-langrad-number"));
    assert_eq!(request(t.address, "GET", "/other", &[], b"").0, 404);
}

#[test]
fn plain_requests_work_where_websockets_do_not() {
    let t = Test::new(|l| l.poll = Duration::from_millis(700));
    let mut ann = t.computer(ANN);
    let hello = json!({"address": address_of(ANN)}).to_string();
    let (status, body) = t.post("/v1/open", &[("origin", PAGE)], hello.as_bytes());
    assert_eq!(status, 200, "{body}");
    let body: Value = serde_json::from_str(&body).unwrap();
    let session = body["session"].as_str().unwrap().to_string();
    let one = ann.joined();
    let call = |path: &str, n: &str, body: &[u8]| {
        let head = [
            ("x-langrad-session", session.as_str()),
            ("x-langrad-number", n),
        ];
        t.post(path, &head, body)
    };
    let receive = |n: &str| -> Value {
        let (status, body) = call("/v1/receive", n, b"");
        assert_eq!(status, 200, "{body}");
        serde_json::from_str::<Value>(&body).unwrap()["messages"].take()
    };
    assert_eq!(
        receive("0"),
        json!([{"number": 1, "text": "{\"ready\":true}"}])
    );
    // The same message again, because the answer was lost
    assert_eq!(call("/v1/send", "1", b"one").0, 204);
    assert_eq!(call("/v1/send", "1", b"one").0, 204);
    assert_eq!(call("/v1/send", "3", b"three").0, 400);
    assert_eq!(call("/v1/send", "2", b"two").0, 204);
    assert_eq!(&ann.bytes()[4..], b"one");
    assert_eq!(&ann.bytes()[4..], b"two");
    ann.send_to(one, b"\x00\xff");
    let sealed = json!([{"number": 2, "sealed": BASE64_STANDARD.encode(b"\x00\xff")}]);
    assert_eq!(receive("1"), sealed);
    assert_eq!(receive("1"), sealed, "not given again");
    assert_eq!(receive("2"), json!([]));
    assert_eq!(call("/v1/receive", "9", b"").0, 400);
    assert_eq!(call("/v1/send", "3", &vec![0; 40_000]).0, 413);
    let wrong = [("x-langrad-session", "guess"), ("x-langrad-number", "0")];
    assert_eq!(t.post("/v1/receive", &wrong, b"").0, 410);
    // Removed while it waits
    std::thread::scope(|s| {
        let waits = s.spawn(|| call("/v1/receive", "2", b""));
        std::thread::sleep(Duration::from_millis(200));
        ann.say(json!({ "drop": one }));
        let (status, body) = waits.join().unwrap();
        assert_eq!(status, 410);
        assert!(body.contains("removed"), "{body}");
    });
    assert_eq!(ann.told(), json!({ "left": one }));
    assert_eq!(call("/v1/send", "3", b"x").0, 410);
}

#[test]
fn who_is_silent_is_disconnected() {
    let t = Test::new(|l| l.silence = Duration::from_millis(1500));
    let mut ann = t.computer(ANN);
    // This one never reads, so it does not answer the relay's questions.
    let mut b = t.browser(ANN);
    let one = ann.joined();
    let hello = json!({"address": address_of(ANN)}).to_string();
    assert_eq!(t.post("/v1/open", &[], hello.as_bytes()).0, 200);
    let two = ann.joined();
    let mut left = [ann.told(), ann.told()].map(|v| v["left"].as_u64().unwrap());
    left.sort_unstable();
    assert_eq!(left, [u64::from(one), u64::from(two)]);
    assert_eq!(b.closed(), 4010);
}

#[test]
fn slow_visitors_do_not_hold_a_place() {
    let t = Test::new(|l| l.hello = Duration::from_millis(500));
    let mut s = TcpStream::connect(t.address).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
    s.write_all(b"POST /v1/open HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\n{")
        .unwrap();
    let mut answer = [0; 12];
    s.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 410");
    let mut s = TcpStream::connect(t.address).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
    s.write_all(b"GET /hea").unwrap();
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).unwrap();
}

#[test]
fn stopping_tells_everybody() {
    let mut t = Test::new(|_| ());
    let mut ann = t.computer(ANN);
    let mut b = t.browser(ANN);
    let mut silent = t.socket();
    let relay = t.relay.take().unwrap();
    let reader = std::thread::spawn(move || (ann.closed(), b.closed()));
    let start = Instant::now();
    t.runtime.block_on(relay.stop());
    assert!(start.elapsed() < Duration::from_secs(6));
    assert_eq!(reader.join().unwrap(), (1001, 1001));
    let _ = silent.0.send(Message::text("{}"));
    assert!(TcpStream::connect(t.address).is_err());
}

#[test]
fn unclear_settings_are_refused() {
    let runtime = Runtime::new().unwrap();
    for origin in [
        "*",
        "page.example",
        "https://",
        "https://*.example",
        "https://a/b",
    ] {
        let config = Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            origins: vec![origin.into()],
            behind_proxy: false,
            limits: Limits::default(),
        };
        assert!(runtime.block_on(relay::start(config)).is_err(), "{origin}");
    }
}

/// The program itself: where it listens, what it writes, how it ends.
#[test]
#[cfg(unix)]
fn the_program_keeps_its_log_free_of_everything_private() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    let mut program = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(program.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let address: SocketAddr = line
        .trim()
        .strip_prefix("listening on ")
        .unwrap()
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback());
    let mut ann = Socket::open(address);
    ann.say(json!({ "secret": ANN }));
    ann.told();
    let mut b = Socket::open(address);
    b.say(json!({"address": address_of(ANN)}));
    b.told();
    b.send(b"very private words");
    ann.joined();
    ann.bytes();
    assert!(Socket::try_open(address, &[("origin", PAGE)]).is_err());
    let mut c = Socket::open(address);
    c.say(json!({"room": "PRIVATE ROOM"}));
    c.closed();
    let ended = Command::new("/bin/kill")
        .arg(program.id().to_string())
        .status()
        .unwrap();
    assert!(ended.success());
    assert_eq!(ann.closed(), 1001);
    drop((ann, b, c));
    assert!(program.wait().unwrap().success());
    let mut log = String::new();
    out.read_to_string(&mut log).unwrap();
    assert!(log.contains("stopped"));
    let mut errors = String::new();
    program
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .unwrap();
    assert!(errors.contains("a browser connected"), "{errors}");
    for private in [
        ANN,
        &address_of(ANN),
        "private words",
        "PRIVATE",
        "127.0.0.1",
    ] {
        assert!(!format!("{log}{errors}").contains(private), "{private}");
    }
}

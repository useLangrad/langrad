mod common;
use common::*;
use gateway::{
    Limits, Scope,
    http::{Config, Server},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    sync::atomic::Ordering::SeqCst,
    time::{Duration, Instant},
};

struct Web {
    s: Setup,
    server: Server,
    secret: String,
}

struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
    fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or("").into()
    }
}

fn read_head(r: &mut impl BufRead) -> Option<(u16, BTreeMap<String, String>)> {
    let mut first = String::new();
    r.read_line(&mut first).ok()?;
    let status = first.split(' ').nth(1)?.parse().ok()?;
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        let Some((k, v)) = line.trim_end().split_once(": ") else {
            return Some((status, headers));
        };
        headers.insert(k.to_lowercase(), v.into());
    }
}

impl Web {
    fn new(units: i64, change: impl FnOnce(&mut Config)) -> Self {
        let s = Setup::with(units, Limits::default());
        let (_, secret) = s.key(|_| {}, learn::now().unwrap());
        let mut config = Config {
            addr: ([127, 0, 0, 1], 0).into(),
            ..Config::default()
        };
        change(&mut config);
        let server = Server::start(s.g().clone(), config).unwrap();
        Self {
            s,
            server,
            secret: secret.0,
        }
    }

    fn open(&self, raw: &[u8]) -> BufReader<TcpStream> {
        let mut c = TcpStream::connect(self.server.addr()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let _ = c.write_all(raw);
        BufReader::new(c)
    }

    fn raw(&self, raw: &[u8]) -> Option<Answer> {
        let mut r = self.open(raw);
        let (status, headers) = read_head(&mut r)?;
        let mut body = Vec::new();
        r.read_to_end(&mut body).ok()?;
        Some(Answer {
            status,
            headers,
            body: String::from_utf8(body).unwrap(),
        })
    }

    fn text(&self, method: &str, path: &str, extra: &[(&str, &str)], body: &str) -> String {
        let mut h = BTreeMap::from([
            ("Host", self.server.addr().to_string()),
            ("Authorization", format!("Bearer {}", self.secret)),
            ("Content-Type", "application/json".into()),
            ("Content-Length", body.len().to_string()),
        ]);
        for (k, v) in extra {
            h.insert(k, v.to_string());
        }
        let h: String = h.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        format!("{method} {path} HTTP/1.1\r\n{h}\r\n{body}")
    }

    fn send(&self, method: &str, path: &str, extra: &[(&str, &str)], body: &Value) -> Answer {
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        self.raw(self.text(method, path, extra, &body).as_bytes())
            .expect("no answer")
    }

    fn get(&self, path: &str) -> Answer {
        self.send("GET", path, &[], &Value::Null)
    }
}

fn question(model: &str) -> Value {
    json!({"model": model, "messages": [{"role": "user", "content": "a test question"}],
           "max_tokens": 220})
}

const CHAT: &str = "/v1/chat/completions";

#[test]
fn one_key_works_for_models_of_two_creators() {
    let w = Web::new(100_000, |_| {});
    let list = w.get("/v1/models").json();
    let ids: Vec<_> = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].clone())
        .collect();
    assert_eq!(ids[0], "langrad/auto");
    assert!(ids.contains(&json!("ann/echo@v1")) && ids.contains(&json!("bob/echo@v1")));

    for model in ["ann/echo@v1", "bob/echo"] {
        let a = w.send("POST", CHAT, &[], &question(model));
        assert_eq!(a.status, 200, "{}", a.body);
        let v = a.json();
        assert_eq!(v["object"], "chat.completion");
        assert_eq!(v["model"], format!("{}@v1", model.trim_end_matches("@v1")));
        assert_eq!(
            v["choices"][0]["message"]["content"],
            "Hello world\n\ndata: [DONE]"
        );
        assert_eq!(v["choices"][0]["finish_reason"], "stop");
        assert_eq!(
            v["usage"],
            json!({"prompt_tokens": 40, "completion_tokens": 160, "total_tokens": 200})
        );
        assert_eq!(v["langrad"]["units"], 900);
        assert_eq!(a.headers["x-langrad-receipt"], v["langrad"]["receipt"]);
        assert!(a.headers["x-request-id"].starts_with("req_"));
    }
    let auto = w.send("POST", CHAT, &[], &question("langrad/auto")).json();
    assert_eq!(auto["langrad"]["choice"]["how"], "ranked");
    assert!(auto["model"].as_str().unwrap().ends_with("@v1"));

    let pass = w.get("/v1/me/pass").json();
    assert_eq!(
        (&pass["used"], &pass["reserved"]),
        (&json!(2700), &json!(0))
    );
    let usage = w.get("/v1/me/usage").json();
    let sum: i64 = usage["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["units"].as_i64().unwrap())
        .sum();
    assert_eq!(sum, 2700);
    let first = w.get("/v1/me/receipts?limit=2").json();
    assert_eq!(
        (first["data"].as_array().unwrap().len(), &first["has_more"]),
        (2, &json!(true))
    );
    let next = first["next_after"].as_str().unwrap();
    let rest = w
        .get(&format!("/v1/me/receipts?limit=2&after={next}"))
        .json();
    assert_eq!(
        (rest["data"].as_array().unwrap().len(), &rest["has_more"]),
        (1, &json!(false))
    );
    assert_eq!(rest["next_after"], Value::Null);
}

fn stream_data(body: &str) -> Vec<&str> {
    body.split("\n\n")
        .filter_map(|p| p.strip_prefix("data: "))
        .collect()
}

#[test]
fn a_stream_has_one_end_mark_after_a_complete_answer() {
    let w = Web::new(10_000, |_| {});
    let mut q = question("ann/echo");
    q["stream"] = json!(true);
    q["stream_options"] = json!({"include_usage": true});
    let a = w.send("POST", CHAT, &[], &q);
    assert_eq!(a.headers["content-type"], "text/event-stream");
    let all = stream_data(&a.body);
    assert_eq!(all.last(), Some(&"[DONE]"));
    let parts: Vec<Value> = all[..all.len() - 1]
        .iter()
        .map(|p| serde_json::from_str(p).unwrap())
        .collect();
    let text: String = parts
        .iter()
        .filter_map(|p| p["choices"][0]["delta"]["content"].as_str())
        .collect();
    // What a model writes cannot end the stream early.
    assert_eq!(text, "Hello world\n\ndata: [DONE]");
    assert_eq!(parts[0]["choices"][0]["delta"]["role"], "assistant");
    assert_eq!(
        parts[parts.len() - 2]["choices"][0]["finish_reason"],
        "stop"
    );
    assert_eq!(parts[parts.len() - 1]["usage"]["total_tokens"], 200);

    q["model"] = json!("ann/fails");
    let a = w.send("POST", CHAT, &[], &q);
    let all = stream_data(&a.body);
    assert!(!all.contains(&"[DONE]"));
    let last: Value = serde_json::from_str(all.last().unwrap()).unwrap();
    assert_eq!(last["error"]["code"], "unavailable");
    let a = w.send("POST", CHAT, &[], &question("ann/fails"));
    assert_eq!((a.status, a.code().as_str()), (503, "unavailable"));
}

#[test]
fn a_run_goes_on_without_its_client_and_can_be_read_again() {
    let w = Web::new(10_000, |_| {});
    let mut q = question("ann/slow");
    q["stream"] = json!(true);
    let name = [("Idempotency-Key", "one")];
    let mut c = w.open(w.text("POST", CHAT, &name, &q.to_string()).as_bytes());
    let (status, headers) = read_head(&mut c).unwrap();
    assert_eq!(status, 200);
    let run = headers["x-langrad-run"].clone();
    let mut line = String::new();
    while !line.contains("Hello") {
        line.clear();
        assert_ne!(c.read_line(&mut line).unwrap(), 0);
    }
    drop(c);
    std::thread::sleep(Duration::from_millis(100));
    let status = w.get(&format!("/v1/runs/{run}")).json();
    assert_eq!(status["status"], "running");
    w.s.models.gate.store(true, SeqCst);

    let events = w.get(&format!("/v1/runs/{run}/events")).body;
    let part = |id: &str| events.find(&format!("id: {id}\n"));
    assert!(part("1").is_some() && events.contains("event: end"));
    let rest = w.get(&format!("/v1/runs/{run}/events?after=2")).body;
    assert_eq!(rest, events[part("3").unwrap()..]);
    let same = w.send(
        "GET",
        &format!("/v1/runs/{run}/events"),
        &[("Last-Event-ID", "2")],
        &Value::Null,
    );
    assert_eq!(same.body, rest);
    // The same request gives the same answer and costs nothing more.
    let again = w.send("POST", CHAT, &name, &q);
    assert_eq!(again.headers["x-langrad-run"], run);
    assert!(again.body.contains("wor") && again.body.ends_with("data: [DONE]\n\n"));
    until("settled", || w.s.billing.state() == (9100, 0, 900));
    assert_eq!(w.s.models.calls.lock().unwrap().len(), 1);
}

#[test]
fn runs_start_once_and_can_be_cancelled() {
    let w = Web::new(10_000, |_| {});
    let q = question("ann/slow");
    let a = w.send("POST", "/v1/runs", &[], &q);
    assert_eq!((a.status, a.code().as_str()), (400, "invalid"));
    let name = [("Idempotency-Key", "job")];
    let a = w.send("POST", "/v1/runs", &name, &q);
    assert_eq!(
        (a.status, a.headers["x-langrad-repeated"].as_str()),
        (202, "false")
    );
    let first = a.json();
    let b = w.send("POST", "/v1/runs", &name, &q);
    assert_eq!(
        (
            b.json()["id"].clone(),
            b.headers["x-langrad-repeated"].as_str()
        ),
        (first["id"].clone(), "true")
    );
    let other = w.send("POST", "/v1/runs", &name, &question("bob/echo"));
    assert_eq!((other.status, other.code().as_str()), (409, "conflict"));
    let cancel = first["cancel_url"].as_str().unwrap();
    assert_eq!(w.send("POST", cancel, &[], &Value::Null).status, 200);
    let events = w.get(first["events_url"].as_str().unwrap()).body;
    assert!(events.contains("\"outcome\":\"cancelled\""));
    assert_eq!(
        w.send("POST", cancel, &[], &Value::Null).json()["status"],
        "cancelled"
    );
}

#[test]
fn what_is_not_understood_is_refused_by_name() {
    let w = Web::new(100_000, |_| {});
    let with = |k: &str, v: Value| {
        let mut q = question("ann/echo");
        q[k] = v;
        q
    };
    let cases = [
        (with("tools", json!([])), 422, "tools"),
        (with("n", json!(2)), 422, "\"n\""),
        (with("stop", json!("x")), 422, "stop"),
        (with("max_completion_tokens", json!(5)), 400, "not both"),
        (with("temperature", json!(9)), 400, "temperature"),
        (with("max_tokens", json!(0)), 400, "max_tokens"),
        (with("max_tokens", json!(-1)), 400, ""),
        (with("max_tokens", json!(5000)), 422, "4096"),
        (with("messages", json!([])), 400, "messages"),
        (
            with("messages", json!([{"role": "tool", "content": "x"}])),
            400,
            "tool",
        ),
        (
            with(
                "messages",
                json!([{"role": "user", "content": [{"type": "image_url", "text": ""}]}]),
            ),
            400,
            "only text",
        ),
        (with("langrad", json!({"unknown": 1})), 400, "unknown"),
        (
            with("stream_options", json!({"include_usage": true})),
            400,
            "stream",
        ),
        (with("model", json!("eva/nobody@v1")), 404, "no such model"),
        (json!([]), 400, "object"),
    ];
    for (body, status, word) in cases {
        let a = w.send("POST", CHAT, &[], &body);
        assert_eq!(a.status, status, "{body} {}", a.body);
        let e = &a.json()["error"];
        assert!(e["message"].as_str().unwrap().contains(word), "{e}");
        assert!(e["next"].is_string() && e["retryable"] == json!(false));
        assert_eq!(e["request_id"], a.headers["x-request-id"]);
    }
    let mut ok = with("n", json!(1));
    ok["stop"] = Value::Null;
    ok["messages"][0]["content"] = json!([{"type": "text", "text": "a test"}]);
    assert_eq!(w.send("POST", CHAT, &[], &ok).status, 200);

    let q = question("ann/echo");
    for bad in [
        "paid",
        "paid_up_to=",
        "paid_up_to=-5",
        "paid_up_to=1.5",
        "paid_up_to=0",
    ] {
        let a = w.send("POST", CHAT, &[("X-Langrad-Funding", bad)], &q);
        assert_eq!(a.status, 400, "{bad}");
    }
    // The key may not spend bought credits.
    let a = w.send("POST", CHAT, &[("X-Langrad-Funding", "paid_up_to=5")], &q);
    assert_eq!((a.status, a.code().as_str()), (402, "limit"));
    assert_eq!(
        w.send("POST", CHAT, &[("Content-Type", "text/plain")], &q)
            .status,
        400
    );
    for (method, path, status) in [
        ("GET", "/v1/nothing", 404),
        ("GET", "/v1/runs/run_x", 404),
        ("GET", "/v1/runs/run_x/events?after=x", 400),
        ("GET", "/v1/models?x=1", 400),
        ("GET", "/v1/me/receipts?limit=0", 400),
        ("DELETE", "/v1/models", 405),
        ("GET", CHAT, 405),
    ] {
        assert_eq!(
            w.send(method, path, &[], &Value::Null).status,
            status,
            "{method} {path}"
        );
    }
}

#[test]
fn keys_and_other_websites() {
    let w = Web::new(10_000, |_| {});
    let status = |extra: &[(&str, &str)]| w.send("GET", "/v1/models", extra, &Value::Null).status;
    assert_eq!(status(&[]), 200);
    assert_eq!(status(&[("Authorization", "Bearer lgr_wrong")]), 401);
    assert_eq!(status(&[("Authorization", "Basic abc")]), 401);
    assert_eq!(status(&[("Host", "evil.example")]), 403);
    assert_eq!(status(&[("Host", "localhost:1")]), 403);
    assert_eq!(status(&[("Origin", "https://evil.example")]), 403);
    assert_eq!(status(&[("Origin", "null")]), 403);
    assert_eq!(status(&[("Sec-Fetch-Site", "cross-site")]), 403);

    let now = learn::now().unwrap();
    let (_, few) = w.s.key(|k| k.scopes = vec![Scope::Models], now);
    let few = format!("Bearer {}", few.0);
    let a = w.send(
        "GET",
        "/v1/me/pass",
        &[("Authorization", &few)],
        &Value::Null,
    );
    assert_eq!((a.status, a.code().as_str()), (403, "forbidden"));

    let (id, slow) = w.s.key(|k| k.per_minute = 1, now);
    let slow = format!("Bearer {}", slow.0);
    let all: Vec<_> = (0..3)
        .map(|_| {
            w.send(
                "GET",
                "/v1/models",
                &[("Authorization", &slow)],
                &Value::Null,
            )
        })
        .collect();
    // A new minute may begin in between, but not twice.
    let busy = all.iter().find(|a| a.status == 429).unwrap();
    assert!(busy.headers["retry-after"].parse::<i64>().unwrap() <= 60);
    assert_eq!(busy.json()["error"]["retryable"], true);
    w.s.g()
        .store
        .revoke_key("test-account", &id.id, now)
        .unwrap();
    assert_eq!(status(&[("Authorization", &slow)]), 401);
}

#[test]
fn unclear_and_large_requests_do_not_get_in() {
    let w = Web::new(10_000, |c| c.most_body = 2000);
    let host = w.server.addr().to_string();
    let head = |h: &str| format!("POST {CHAT} HTTP/1.1\r\nHost: {host}\r\n{h}\r\n");
    let cases = [
        (head("Content-Length: 5\r\nContent-Length: 6\r\n"), 400),
        (
            head("Content-Length: 5\r\nTransfer-Encoding: chunked\r\n"),
            400,
        ),
        (head("Content-Length: +5\r\n"), 400),
        (head("Content-Length : 5\r\n"), 400),
        (head("Content-Length: 99999999999999999999999\r\n"), 413),
        (head("Content-Length: 2001\r\n"), 413),
        (head(" folded: x\r\n"), 400),
        (head("X: a\nY: b\r\n"), 400),
        (head("Host: other\r\n"), 400),
        (head(&"A".repeat(20_000)), 413),
        (
            head(&(0..70).map(|i| format!("X-{i}: 1\r\n")).collect::<String>()),
            413,
        ),
        ("GET / HTTP/2.0\r\n\r\n".into(), 400),
        ("GET http://evil.example/ HTTP/1.1\r\n\r\n".into(), 400),
        ("\u{16}\u{3}\u{1}\r\n\r\n".into(), 400),
        // Going around the door with a guessed header does not work.
        (head("X-Langrad-Door: x\r\n"), 401),
    ];
    for (raw, status) in cases {
        let a = w
            .raw(raw.as_bytes())
            .unwrap_or_else(|| panic!("no answer to {raw:.200}"));
        assert_eq!(a.status, status, "{raw:.200}");
        assert!(a.json()["error"]["request_id"].is_string());
    }
    // Larger bodies than the library reads at once, also with a first question
    let mut q = question("ann/echo");
    q["messages"][0]["content"] = json!("x".repeat(1700));
    let a = w.send("POST", CHAT, &[("Expect", "100-continue")], &q);
    assert!([100, 200].contains(&a.status), "{}", a.status);
    assert!(a.body.contains("chat.completion"));
}

#[test]
fn slow_and_many_clients_do_not_block_others() {
    let w = Web::new(10_000, |c| {
        c.receive = Duration::from_secs(2);
        c.most_connections = 3;
    });
    // One sends a byte now and then; the time counts for the whole request.
    let since = Instant::now();
    let mut slow = w.open(b"GET /v1/mod");
    let mut c = slow.get_ref().try_clone().unwrap();
    let dripping = std::thread::spawn(move || {
        while since.elapsed() < Duration::from_secs(20) && c.write_all(b"x").is_ok() {
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    assert_eq!(read_head(&mut slow).unwrap().0, 408);
    assert!(since.elapsed() < Duration::from_secs(15));
    drop(slow);
    dripping.join().unwrap();

    until("free", || {
        w.raw(w.text("GET", "/v1/models", &[], "").as_bytes())
            .is_some_and(|a| a.status == 200)
    });
    let idle: Vec<_> = (0..3).map(|_| w.open(b"GET ")).collect();
    std::thread::sleep(Duration::from_millis(100));
    // Too many: a short no, or a closed connection
    let a = w.raw(w.text("GET", "/v1/models", &[], "").as_bytes());
    assert!(a.is_none_or(|a| a.status == 503));
    drop(idle);
    until("free again", || {
        w.raw(w.text("GET", "/v1/models", &[], "").as_bytes())
            .is_some_and(|a| a.status == 200)
    });
}

#[test]
fn only_this_computer_unless_hosts_are_named() {
    assert!(Config::default().addr.ip().is_loopback());
    let s = Setup::new(0);
    let open = Config {
        addr: ([0, 0, 0, 0], 0).into(),
        ..Config::default()
    };
    let e = Server::start(s.g().clone(), open).err().unwrap();
    assert!(e.to_string().contains("other computers"));
}

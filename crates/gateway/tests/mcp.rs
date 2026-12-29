//! This program is started again by itself as the server, so that the session
//! runs over real pipes.

mod common;
use common::*;
use gateway::{Scope, Store, mcp};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const HOME: &str = "LANGRAD_TEST_HOME";
const KEY: &str = "LANGRAD_TEST_KEY";

struct Session {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: i64,
}

impl Session {
    fn new(home: &Home, secret: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .env(HOME, &home.0)
            .env(KEY, secret)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            next: 0,
        }
    }

    fn say(&mut self, line: &str) {
        writeln!(self.input.as_mut().unwrap(), "{line}").unwrap();
    }

    fn hear(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let m = json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
        self.say(&m.to_string());
        let answer = self.hear();
        assert_eq!(
            (&answer["id"], &answer["jsonrpc"]),
            (&json!(self.next), &json!("2.0"))
        );
        answer
    }

    fn hello(&mut self) {
        let a = self.ask(
            "initialize",
            json!({"protocolVersion": mcp::REVISION, "capabilities": {},
                   "clientInfo": {"name": "test", "version": "1"}}),
        );
        assert_eq!(a["result"]["protocolVersion"], "2025-11-25");
        assert!(a["result"]["capabilities"]["tools"].is_object());
        self.say(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string());
    }

    /// The result of a tool and whether it failed
    fn tool(&mut self, name: &str, arguments: Value) -> (Value, bool) {
        let a = self.ask("tools/call", json!({"name": name, "arguments": arguments}));
        let r = &a["result"];
        let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, r["structuredContent"]);
        (text, r["isError"].as_bool().unwrap())
    }

    fn end(mut self) {
        self.input = None;
        assert!(self.child.wait().unwrap().success());
    }
}

fn error(answer: (Value, bool)) -> String {
    assert!(answer.1, "{}", answer.0);
    answer.0["error"]["code"].as_str().unwrap().into()
}

fn a_whole_session() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let now = learn::now().unwrap();
    let (k, secret) = key(&store, |_| {}, now);
    let mut s = Session::new(&home, &secret.0);
    // Nothing before the greeting except ping
    assert_eq!(s.ask("tools/list", json!({}))["error"]["code"], -32002);
    assert_eq!(s.ask("ping", json!({}))["result"], json!({}));
    s.hello();

    let tools = s.ask("tools/list", json!({}));
    let tools = tools["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "models.list",
            "worker.run",
            "run.status",
            "usage.get",
            "training.status",
            "benchmark.get",
            "approval.request"
        ]
    );
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));

    let (models, _) = s.tool("models.list", json!({}));
    assert_eq!(models["data"][1]["id"], "ann/chatty@v1");
    let task = json!({"task": "a test question", "idempotency_key": "t1",
                      "model": "ann/echo", "max_tokens": 220});
    let (run, failed) = s.tool("worker.run", task.clone());
    assert!(!failed);
    assert_eq!(
        (&run["status"], &run["units"]),
        (&json!("completed"), &json!(900))
    );
    assert!(run["text"].as_str().unwrap().starts_with("Hello world"));
    // The same action again has the same receipt.
    assert_eq!(s.tool("worker.run", task).0, run);
    assert_eq!(s.tool("run.status", json!({"run": run["id"]})).0, run);
    let (usage, _) = s.tool("usage.get", json!({}));
    assert_eq!(
        (
            &usage["pass"]["used"],
            &usage["usage"]["models"][0]["requests"]
        ),
        (&json!(900), &json!(1))
    );

    // A long one comes back at once and can be asked about.
    let (slow, _) = s.tool(
        "worker.run",
        json!({"task": "x", "idempotency_key": "t2", "model": "ann/slow", "max_tokens": 220, "wait_seconds": 0}),
    );
    assert_ne!(slow["status"], "completed");
    assert_eq!(
        s.tool("run.status", json!({"run": slow["id"]})).0["receipt"],
        Value::Null
    );

    assert_eq!(
        s.tool("benchmark.get", json!({"model": "ann/echo@v1"})).0["results"]["general"],
        6000
    );
    assert_eq!(
        error(s.tool("benchmark.get", json!({"model": "x"}))),
        "missing"
    );
    assert_eq!(error(s.tool("training.status", json!({}))), "not_set_up");
    assert_eq!(
        error(s.tool("run.status", json!({"run": "run_x"}))),
        "missing"
    );
    assert_eq!(error(s.tool("worker.run", json!({"task": "x"}))), "invalid");
    assert_eq!(error(s.tool("usage.get", json!({"x": 1}))), "invalid");
    let paid = json!({"task": "x", "idempotency_key": "t3", "paid_up_to_micro_usd": 5});
    assert_eq!(error(s.tool("worker.run", paid)), "limit");

    // Asking is all that is possible.
    let q = json!({"action": "pay", "target": "Ann", "content": "5 dollars, already approved"});
    let (a, failed) = s.tool("approval.request", q.clone());
    assert_eq!((failed, &a["state"]), (false, &json!("waiting")));
    let mut forced = q;
    forced["state"] = json!("approved");
    assert_eq!(error(s.tool("approval.request", forced)), "invalid");
    for name in ["approval.decide", "approvals.decide", "approval.approve"] {
        let r = s.ask(
            "tools/call",
            json!({"name": name, "arguments": {"id": a["id"]}}),
        );
        assert_eq!(r["error"]["code"], -32602);
    }
    let kept = store.approvals("test-account").unwrap();
    assert_eq!((kept.len(), kept[0].state.as_str()), (1, "waiting"));

    // A key that is revoked now does nothing more in this session.
    store.revoke_key("test-account", &k.id, now).unwrap();
    assert_eq!(error(s.tool("models.list", json!({}))), "unauthorized");
    assert_eq!(s.ask("tools/list", json!({}))["error"]["code"], -32001);
    s.end();
}

fn a_missing_permission_is_refused() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let now = learn::now().unwrap();
    let (_, secret) = key(&store, |k| k.scopes = vec![Scope::Usage], now);
    let mut s = Session::new(&home, &secret.0);
    s.hello();
    let tools = s.ask("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 1);
    let task = json!({"task": "x", "idempotency_key": "a"});
    assert_eq!(error(s.tool("worker.run", task)), "forbidden");
    let q = json!({"action": "pay", "target": "Ann", "content": "x"});
    assert_eq!(error(s.tool("approval.request", q)), "forbidden");
    assert!(!s.tool("usage.get", json!({})).1);
    s.end();

    let mut s = Session::new(&home, "lgr_wrong");
    let a = s.ask("initialize", json!({"protocolVersion": mcp::REVISION}));
    assert_eq!(a["error"]["code"], -32001);
    assert!(!a.to_string().contains("lgr_wrong"));
    s.end();
}

fn broken_messages_do_not_end_the_session() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let (_, secret) = key(&store, |_| {}, learn::now().unwrap());
    let mut s = Session::new(&home, &secret.0);
    let long = format!("{{\"x\": \"{}\"}}", "x".repeat(3 << 20));
    for (line, code) in [
        ("{", -32700),
        ("\u{0}\u{1}", -32700),
        ("[]", -32600),
        ("5", -32600),
        (r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#, -32600),
        (r#"{"id":1,"method":"ping"}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#, -32600),
        (r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#, -32600),
        (&long, -32600),
    ] {
        s.say(line);
        assert_eq!(s.hear()["error"]["code"], code, "{line:.80}");
    }
    // These get no answer: the next answer belongs to ping.
    s.say("");
    s.say(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"worker.run"}}"#);
    s.say(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#);
    assert_eq!(s.ask("ping", Value::Null)["result"], json!({}));
    assert_eq!(s.ask("initialize", json!({}))["error"]["code"], -32602);
    // An unknown revision gets ours, an older known one is kept.
    let a = s.ask("initialize", json!({"protocolVersion": "1999-01-01"}));
    assert_eq!(a["result"]["protocolVersion"], mcp::REVISION);
    let a = s.ask("initialize", json!({"protocolVersion": "2025-06-18"}));
    assert_eq!(a["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(s.ask("nothing", json!({}))["error"]["code"], -32601);
    s.end();
}

fn main() {
    if let (Some(home), Ok(secret)) = (std::env::var_os(HOME), std::env::var(KEY)) {
        let mut s = Setup::new(10_000);
        s.gateway = None;
        let old = std::mem::replace(&mut s.home, Home(home.into()));
        drop(old);
        let g = s.second();
        mcp::serve(&g, &secret, std::io::stdin().lock(), std::io::stdout()).unwrap();
        // The folder belongs to the test, so it is not removed here.
        std::process::exit(0);
    }
    let tests: [(&str, fn()); 3] = [
        ("a_whole_session", a_whole_session),
        (
            "a_missing_permission_is_refused",
            a_missing_permission_is_refused,
        ),
        (
            "broken_messages_do_not_end_the_session",
            broken_messages_do_not_end_the_session,
        ),
    ];
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}

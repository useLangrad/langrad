use super::*;
use crate::builtin;
use learn::versions::Workers;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tiny_http::{Method, Response, Server};

const TINY: &str = include_str!("../../../../fixtures/langrad-tiny.json");
const KEY: &str = "rpa_only_for_this_test";

/// Stands in for Runpod: one machine, which is this computer.
#[derive(Default)]
struct Fake {
    orders: Mutex<Vec<Value>>,
    /// The name of the machine that runs now
    runs: Mutex<Option<String>>,
    /// What it asks for an hour, once it is rented
    cost: f64,
    /// The answer to the order is lost
    silent: bool,
    never_starts: bool,
    /// How often the way to the machine loses the work that is offered to it
    loses: u32,
}

/// Stands between this computer and the machine, as the proxy of Runpod does,
/// and answers 404 itself for the first times the work is offered.
fn way(to: String, mut loses: u32) -> String {
    let (server, at) = listen();
    std::thread::spawn(move || {
        let agent = agent(60);
        for mut r in server.incoming_requests() {
            let start = *r.method() == Method::Post && r.url() == "/start";
            if start && loses > 0 {
                loses -= 1;
                let _ = r.respond(Response::empty(404));
                continue;
            }
            let mut body = Vec::new();
            r.as_reader().read_to_end(&mut body).unwrap();
            let key = r.headers().iter().find(|h| h.field.equiv("Authorization"));
            let q = ureq::http::Request::builder()
                .method(r.method().as_str())
                .uri(format!("{to}{}", r.url()))
                .header("Authorization", key.map_or("", |h| h.value.as_str()))
                .body(&body[..])
                .unwrap();
            let mut reply = agent.run(q).unwrap();
            let code = reply.status().as_u16();
            let raw = reply
                .body_mut()
                .with_config()
                .limit(1 << 30)
                .read_to_vec()
                .unwrap();
            let _ = r.respond(Response::from_data(raw).with_status_code(code));
        }
    });
    at
}

fn listen() -> (Server, String) {
    let s = Server::http("127.0.0.1:0").unwrap();
    let at = format!("http://{}", s.server_addr());
    (s, at)
}

fn runpod(fake: Arc<Fake>, home: PathBuf) -> (String, String) {
    let (server, api) = listen();
    let (there, machine) = listen();
    let loses = fake.loses;
    // Without it, nobody answers at that address.
    let there = (!fake.never_starts).then(|| Arc::new(there));
    std::thread::spawn(move || {
        for mut r in server.incoming_requests() {
            let known = r.headers().iter().any(|h| {
                h.field.equiv("Authorization") && h.value.as_str() == format!("Bearer {KEY}")
            });
            let (method, path) = (r.method().clone(), r.url().to_string());
            let (code, v) = match (method, path.as_str()) {
                _ if !known => (401, json!({"title": "Unauthorized"})),
                (Method::Post, "/pods") => {
                    let v: Value = serde_json::from_reader(r.as_reader()).unwrap();
                    *fake.runs.lock().unwrap() = Some(v["name"].as_str().unwrap().into());
                    if let Some(there) = &there {
                        let secret = v["env"]["LANGRAD_GPU_SECRET"].as_str().unwrap().to_string();
                        let (there, home) = (there.clone(), home.join("machine"));
                        std::thread::spawn(move || {
                            let until = Instant::now() + Duration::from_secs(600);
                            machine::serve(&there, &home, &secret, Device::Auto, until).unwrap();
                        });
                    }
                    fake.orders.lock().unwrap().push(v);
                    match fake.silent {
                        true => (502, json!(null)),
                        false => (201, json!({"id": "pod1", "cost": fake.cost})),
                    }
                }
                (Method::Get, p) if p.starts_with("/pods?") => {
                    let runs = fake.runs.lock().unwrap().clone();
                    let mut all = vec![json!({"id": "other", "name": "of-the-person"})];
                    all.extend(runs.map(|n| json!({"id": "pod1", "name": n})));
                    (200, json!({ "pods": all }))
                }
                (Method::Get, "/pods/pod1") if fake.runs.lock().unwrap().is_some() => {
                    (200, json!({"id": "pod1", "status": "RUNNING"}))
                }
                (Method::Delete, "/pods/pod1") => {
                    *fake.runs.lock().unwrap() = None;
                    (204, json!(null))
                }
                (Method::Delete, p) => panic!("must not end {p}"),
                _ => (404, json!({"title": "Not found"})),
            };
            let _ = r.respond(Response::from_string(v.to_string()).with_status_code(code));
        }
    });
    let machine = match loses {
        0 => machine,
        n => way(machine, n),
    };
    (api, machine)
}

fn offer() -> Offer {
    Offer {
        id: "NVIDIA RTX 2000 Ada Generation".into(),
        name: "RTX 2000 Ada".into(),
        memory: 16,
        price: 0.24,
    }
}

/// A home with a worker that may learn from a file, and a fake Runpod.
fn begin(name: &str, fake: Fake, public: bool) -> (PathBuf, Store, Arc<Fake>) {
    let home = std::env::temp_dir().join(format!("langrad-gpu-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    let store = Store::new(&home);
    let mut m: Manifest = serde_json::from_str(TINY).unwrap();
    let from = m.clone();
    if !public {
        m.name = "mine".into();
        m.source = "a folder on this computer".into();
    }
    store
        .import(&m, |f| Ok(Box::new(builtin::file(&from, f).unwrap())))
        .unwrap();
    Workers::open(&home)
        .unwrap()
        .create("desk", &m.name)
        .unwrap();
    let pairs: String = ["red", "green", "blue"]
        .iter()
        .map(|c| format!("{{\"question\":\"Say {c}\",\"answer\":\"{c}!\"}}\n"))
        .collect();
    crate::examples::add(&home, &store, "desk", "colours.jsonl", &pairs).unwrap();
    let fake = Arc::new(fake);
    let (api, machine) = runpod(fake.clone(), home.clone());
    let a = Account {
        key: KEY.into(),
        api,
        machine,
        program: program(),
        rented: None,
    };
    save(&home, &a).unwrap();
    (home, store, fake)
}

fn cheap() -> Fake {
    Fake {
        cost: 0.24,
        ..Fake::default()
    }
}

const SOON: Duration = Duration::from_millis(50);

#[test]
fn a_rented_machine_teaches_and_is_ended() {
    // Its own model, so that it has to be sent.
    let (home, store, fake) = begin("teach", cheap(), false);
    rent(&home, &store, "desk", &offer(), 30).unwrap();
    assert_eq!(state(&home).unwrap()["rented"]["worker"], "desk");
    let told = Mutex::new(Vec::new());
    let say = |v: Value| told.lock().unwrap().push(v["phase"].to_string());
    let r = follow(&home, &store, SOON, &say, &|| false).unwrap();
    assert_eq!((&r["version"], &r["done"]), (&json!(1), &json!(true)));
    assert_eq!(r["total"], 3);
    assert!(r["still_running"].is_null());
    let told = told.into_inner().unwrap();
    for phase in ["sending", "learning", "fetching"] {
        assert!(told.contains(&format!("\"{phase}\"")), "{phase}");
    }
    // The version is here and fits, and nothing is used without being asked.
    let workers = Workers::open(&home).unwrap();
    assert_eq!(workers.versions("desk").unwrap().len(), 1);
    assert_eq!(workers.active("desk").unwrap().number, 0);
    workers.keep("desk", 1).unwrap();
    drop(workers);
    // The machine is gone, and so is all about it.
    assert!(fake.runs.lock().unwrap().is_none());
    assert!(state(&home).unwrap()["rented"].is_null());
    // It can only learn from what was allowed, and that is on record.
    let used = |run: &str| {
        run.replace('\\', "/")
            .contains("workers/desk/teach-langrad-")
    };
    let (used, _) = Corrections::open(&home).unwrap().learned(used).unwrap();
    assert_eq!(used.len(), 3);
    let order = &fake.orders.lock().unwrap()[0];
    assert_eq!(order["restarts"]["terminateOnExit"], json!(true));
    assert!(order["stopAt"].as_str().unwrap().ends_with('Z'));
    assert!(!order.to_string().contains(KEY));
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn work_that_got_lost_on_the_way_is_offered_again() {
    // As on 30 December 2026 with a real machine: it said that it waits, and
    // the proxy before it answered 404 to the work.
    let lost = |loses| Fake { loses, ..cheap() };
    let (home, store, fake) = begin("lost", lost(3), true);
    rent(&home, &store, "desk", &offer(), 30).unwrap();
    let r = follow(&home, &store, SOON, &|_| {}, &|| false).unwrap();
    assert_eq!((&r["version"], &r["done"]), (&json!(1), &json!(true)));
    assert!(fake.runs.lock().unwrap().is_none());
    fs::remove_dir_all(&home).unwrap();

    // A machine that never takes it is ended, and the reason is said.
    let (home, store, fake) = begin("never-taken", lost(u32::MAX), true);
    rent(&home, &store, "desk", &offer(), 30).unwrap();
    let e = follow(&home, &store, SOON, &|_| {}, &|| false).unwrap_err();
    let e = format!("{e:#}");
    assert!(
        e.contains("did not take the work") && e.contains("404"),
        "{e}"
    );
    assert!(fake.runs.lock().unwrap().is_none());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn whatever_goes_wrong_the_machine_is_ended() {
    // It costs more than was agreed.
    let dear = Fake {
        cost: 2.0,
        ..Fake::default()
    };
    let (home, store, fake) = begin("dear", dear, true);
    let e = rent(&home, &store, "desk", &offer(), 30).unwrap_err();
    assert!(format!("{e:#}").contains("costs $2"), "{e:#}");
    assert!(fake.runs.lock().unwrap().is_none());
    fs::remove_dir_all(&home).unwrap();

    // The answer to the order is lost: it is found by its name.
    let silent = Fake {
        silent: true,
        ..cheap()
    };
    let (home, store, fake) = begin("silent", silent, true);
    rent(&home, &store, "desk", &offer(), 30).unwrap_err();
    assert_eq!(fake.orders.lock().unwrap().len(), 1);
    assert!(fake.runs.lock().unwrap().is_none());
    assert!(state(&home).unwrap()["rented"].is_null());
    fs::remove_dir_all(&home).unwrap();

    // The person stops while it starts.
    let never = || Fake {
        never_starts: true,
        ..cheap()
    };
    let (home, store, fake) = begin("stopped", never(), true);
    rent(&home, &store, "desk", &offer(), 30).unwrap();
    // The key stays as long as it is needed to end the machine.
    assert!(disconnect(&home).is_err());
    let e = follow(&home, &store, SOON, &|_| (), &|| true).unwrap_err();
    assert!(format!("{e:#}").contains("stopped"));
    assert!(fake.runs.lock().unwrap().is_none());
    fs::remove_dir_all(&home).unwrap();

    // It ends by itself.
    let (home, store, fake) = begin("gone", never(), true);
    rent(&home, &store, "desk", &offer(), 30).unwrap();
    *fake.runs.lock().unwrap() = None;
    let e = follow(&home, &store, SOON, &|_| (), &|| false).unwrap_err();
    assert!(format!("{e:#}").contains("ended by itself"), "{e:#}");
    disconnect(&home).unwrap();
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn the_machine_obeys_only_its_owner() {
    let (server, at) = listen();
    let home = std::env::temp_dir().join(format!("langrad-machine-{}", std::process::id()));
    let (there, secret) = (home.clone(), "s".repeat(52));
    let until = Instant::now() + Duration::from_secs(60);
    let mine = secret.clone();
    let runs =
        std::thread::spawn(move || machine::serve(&server, &there, &mine, Device::Cpu, until));
    let with = |secret: &str| There {
        at: at.clone(),
        secret: secret.into(),
        agent: agent(10),
        quick: agent(10),
    };
    let e = with("another").json("GET", "state", &[]).unwrap_err();
    assert!(e.to_string().contains("403"));
    let me = with(&secret);
    assert_eq!(me.json("GET", "state", &[]).unwrap()["phase"], "waiting");
    assert!(me.json("PUT", "part/..%2Fx/0", b"x").is_err());
    assert!(me.json("PUT", "part/../0", b"x").is_err());
    me.json("PUT", "part/a/0", b"abcd").unwrap();
    assert!(me.json("PUT", "part/a/9", b"x").is_err());
    // Sent twice, it counts once.
    me.json("PUT", "part/a/2", b"xy").unwrap();
    assert_eq!(fs::read(home.join("in/a")).unwrap(), b"abxy");
    assert_eq!(me.ask("GET", "trained", &[]).unwrap().status(), 404);
    me.ask("POST", "end", &[]).unwrap();
    runs.join().unwrap().unwrap();
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn only_fitting_cards_are_offered() {
    let card = |name: &str, availability: &str, price: f64| {
        json!({"id": name, "name": name, "manufacturer": "NVIDIA", "secure": true,
               "memory": 24, "availability": availability, "price": {"secure": price}})
    };
    let v = json!({"gpus": [card("RTX 4090", "LOW", 0.89), card("RTX A5000", "HIGH", 0.27),
        card("L4", "NONE", 0.1), card("B200", "HIGH", 8.99), card("RTX 3070", "LOW", 0.0)]});
    let names: Vec<_> = offers(&v).into_iter().map(|o| o.name).collect();
    assert_eq!(names, ["RTX A5000", "RTX 4090"]);
    assert_eq!(written(1_798_614_000), "2026-12-30T07:00:00Z");
    assert_eq!(written(1_709_164_800), "2024-02-29T00:00:00Z");
}

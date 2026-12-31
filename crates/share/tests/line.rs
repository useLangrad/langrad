//! A worker and a visitor through a relay that runs only in this test.

use anyhow::Result;
use serde_json::{Value, json};
use share::{
    Ask, Card, RELAYS,
    host::{self, Answerer, Door, News, Open, Shared},
    link,
    net::{new_key, now},
    visit::{Visit, list},
};
use std::{
    net::{TcpListener, TcpStream},
    ops::ControlFlow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tungstenite::Message;

/// The smallest relay: passes on what fits the question, keeps cards.
fn relay() -> (String, Arc<Mutex<Vec<Value>>>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", server.local_addr().unwrap());
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let all = events.clone();
    thread::spawn(move || {
        for tcp in server.incoming() {
            let (tcp, all) = (tcp.unwrap(), all.clone());
            thread::spawn(move || serve(tcp, &all));
        }
    });
    (url, events)
}

fn serve(tcp: TcpStream, all: &Mutex<Vec<Value>>) -> Option<()> {
    let mut socket = tungstenite::accept(tcp).ok()?;
    let short = Some(Duration::from_millis(5));
    socket.get_ref().set_read_timeout(short).ok()?;
    let mut wanted = Value::Null;
    let mut at = 0;
    loop {
        match socket.read() {
            Ok(Message::Text(t)) => {
                let v: Value = serde_json::from_str(&t).ok()?;
                match v[0].as_str()? {
                    "EVENT" => all.lock().unwrap().push(v[1].clone()),
                    "REQ" => wanted = v[2].clone(),
                    _ => {}
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(_)) => {}
            Err(_) => return None,
        }
        let new: Vec<Value> = all.lock().unwrap()[at..].to_vec();
        if wanted.is_null() {
            continue;
        }
        at += new.len();
        for e in new {
            let to = wanted["#p"][0].as_str();
            let ours = to.is_none_or(|p| e["tags"][0] == json!(["p", p]));
            if e["kind"] == wanted["kinds"][0] && ours {
                let text = json!(["EVENT", "langrad", e]).to_string();
                socket.send(Message::text(text)).ok()?;
            }
        }
    }
}

struct Echo;
impl Answerer for Echo {
    fn answer(&mut self, a: &Ask, piece: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<()> {
        let q = a.question.clone().unwrap_or_default();
        anyhow::ensure!(q != "fail", "/Users/secret/path is missing");
        for w in ["You ", "said ", &q, &format!(" after {}", a.turns.len())] {
            let _ = piece(w);
            thread::sleep(Duration::from_millis(250));
        }
        Ok(())
    }
}

struct Running {
    stop: Arc<AtomicBool>,
    news: Arc<Mutex<Vec<News>>>,
    link: String,
    thread: Option<thread::JoinHandle<()>>,
}

impl Running {
    fn start(url: &str, listed: bool, door: impl Door) -> Self {
        let (stop, news) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let shared = Shared {
            key: new_key().unwrap(),
            card: Card {
                name: "Echo".into(),
                hello: "Say something".into(),
                ..Card::default()
            },
            relays: vec![url.to_string()],
            listed,
            desk: None,
        };
        let link = link("page", &shared.key.public(), &shared.relays);
        let (s, n) = (stop.clone(), Arc::<Mutex<Vec<News>>>::clone(&news));
        let thread = thread::spawn(move || {
            host::run(&shared, Echo, door, &s, |x| n.lock().unwrap().push(x)).unwrap();
        });
        // Wait until it hears.
        while news.lock().unwrap().is_empty() {
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(100));
        Self {
            stop,
            news,
            link,
            thread: Some(thread),
        }
    }

    fn end(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}

#[test]
fn a_visitor_talks_to_a_shared_worker() {
    let (url, events) = relay();
    let mut w = Running::start(&url, false, Open::new(3));
    let mut v = Visit::open(&w.link).unwrap();
    assert_eq!(v.card().unwrap().name, "Echo");
    let mut pieces = Vec::new();
    assert!(v.ask("hello", |p| pieces.push(p.to_string())).unwrap());
    assert_eq!(pieces.concat(), "You said hello after 0");
    assert!(pieces.len() > 1, "it arrives while it is written");
    let mut text = String::new();
    assert!(v.ask("more", |p| text.push_str(p)).unwrap());
    assert_eq!(text, "You said more after 1");
    // The reason of a failure stays with the owner, and it costs no answer.
    text.clear();
    assert!(!v.ask("fail", |p| text.push_str(p)).unwrap());
    assert!(!text.contains("secret"), "{text}");
    text.clear();
    assert!(v.ask("third", |p| text.push_str(p)).unwrap());
    text.clear();
    assert!(!v.ask("fourth", |p| text.push_str(p)).unwrap());
    assert!(text.contains("enough for now"));
    w.end();
    let seen = serde_json::to_string(&*events.lock().unwrap()).unwrap();
    assert!(!seen.contains("hello") && !seen.contains("Echo"));
    let n = w.news.lock().unwrap();
    assert!(
        n.iter()
            .any(|n| matches!(n, News::Failed(e) if e.contains("secret")))
    );
}

#[test]
fn a_repeated_message_is_answered_once() {
    let (url, events) = relay();
    let mut w = Running::start(&url, false, Open::new(10));
    let mut v = Visit::open(&w.link).unwrap();
    v.ask("hello", |_| {}).unwrap();
    let old = events.lock().unwrap()[0].clone();
    events.lock().unwrap().push(old);
    thread::sleep(Duration::from_millis(1500));
    w.end();
    let n = w.news.lock().unwrap();
    let answered = n.iter().filter(|n| matches!(n, News::Answered { .. }));
    assert_eq!(answered.count(), 1);
}

#[test]
fn the_list_shows_who_is_there_now() {
    let (url, _) = relay();
    let relays = [url.clone()];
    let mut w = Running::start(&url, true, Open::new(1));
    let quiet = Running::start(&url, false, Open::new(1));
    let look = || list(&relays, Duration::from_millis(500)).unwrap();
    let all = look();
    assert_eq!(all.len(), 1);
    assert!(w.link.contains(&all[0].0) && all[0].1.name == "Echo");
    w.end();
    assert!(look().is_empty());
    drop(quiet);
}

/// Through the real public relays: two ends on this computer.
#[test]
#[ignore = "uses the internet"]
fn public_relays() {
    let (stop, key) = (Arc::new(AtomicBool::new(false)), new_key().unwrap());
    let relays = RELAYS.map(String::from).to_vec();
    let public = key.public();
    let shared = Shared {
        key,
        card: Card {
            name: "Line test".into(),
            hello: format!("Test at {}", now()),
            ..Card::default()
        },
        relays: relays.clone(),
        listed: true,
        desk: None,
    };
    let s = stop.clone();
    let host = thread::spawn(move || {
        host::run(&shared, Echo, Open::new(9), &s, |n| println!("{n:?}")).unwrap();
    });
    thread::sleep(Duration::from_secs(3));
    let start = Instant::now();
    let all = list(&relays, Duration::from_secs(3)).unwrap();
    println!("{} in the list", all.len());
    let found = all.iter().any(|(k, _)| *k == public);
    let mut v = Visit::open(&format!("#{public}")).unwrap();
    let mut text = String::new();
    v.ask("hello", |p| {
        println!("{:?} {p}", start.elapsed());
        text.push_str(p);
    })
    .unwrap();
    stop.store(true, Ordering::Relaxed);
    host.join().unwrap();
    thread::sleep(Duration::from_secs(1));
    let after = list(&relays, Duration::from_secs(3)).unwrap();
    assert_eq!(text, "You said hello after 0");
    assert!(found);
    assert!(!after.iter().any(|(k, _)| *k == public));
}

/// The away desk as the server keeps it, without its limits
#[derive(Default)]
struct PretendDesk {
    cards: Mutex<Vec<share::Event>>,
    left: Mutex<Vec<share::Event>>,
}

impl host::Desk for PretendDesk {
    fn put(&self, e: &share::Event) -> Result<()> {
        e.check()?;
        match e.kind {
            share::away::AWAY_CARD => {
                let mut cards = self.cards.lock().unwrap();
                cards.retain(|c| c.pubkey != e.pubkey);
                if e.content.is_empty() {
                    let gone = Some(&e.pubkey);
                    self.left.lock().unwrap().retain(|l| l.tag("p") != gone);
                } else {
                    cards.push(e.clone());
                }
            }
            share::away::LEFT => self.left.lock().unwrap().push(e.clone()),
            share::away::DONE => {
                let ids: Vec<String> = serde_json::from_str(&e.content)?;
                let mine = Some(&e.pubkey);
                let mut left = self.left.lock().unwrap();
                left.retain(|l| !(ids.contains(&l.id) && l.tag("p") == mine));
            }
            other => anyhow::bail!("the desk takes no {other}"),
        }
        Ok(())
    }

    fn waiting(&self, key: &str) -> Result<Vec<share::Event>> {
        let all = self.left.lock().unwrap();
        let mine = |e: &&share::Event| e.tag("p").is_some_and(|p| p == key);
        Ok(all.iter().filter(mine).cloned().collect())
    }
}

#[test]
fn questions_left_while_the_computer_was_off_are_answered_when_it_is_back() {
    use share::{
        Reply,
        away::{left, read_away_card, read_left},
        net::random,
    };
    let (url, _) = relay();
    let desk = Arc::new(PretendDesk::default());
    let (worker, visitor, second) = (new_key().unwrap(), new_key().unwrap(), new_key().unwrap());
    let public = worker.public();
    let again = share::Key::from_hex(&worker.secret()).unwrap();
    let ask = |id: &str, q: &str| Ask {
        id: id.into(),
        question: Some(q.into()),
        turns: vec![],
    };
    let leave = |from: &share::Key, a: &Ask| {
        let e = left(from, &public, a, now(), &random().unwrap()).unwrap();
        host::Desk::put(desk.as_ref(), &e).unwrap();
    };
    // The computer is off: something that is no question waits, and three
    // questions.
    leave(&second, &ask("question4", "  "));
    leave(&visitor, &ask("question1", "hello"));
    leave(&visitor, &ask("question2", "fail"));
    leave(&second, &ask("question3", "you too"));
    assert_eq!(
        host::Desk::waiting(desk.as_ref(), &public).unwrap().len(),
        4
    );

    let shared = Shared {
        key: worker,
        card: Card {
            name: "Echo".into(),
            hello: "Say something".into(),
            ..Card::default()
        },
        relays: vec![url],
        listed: false,
        desk: Some(desk.clone()),
    };
    let (stop, news) = (
        Arc::new(AtomicBool::new(false)),
        Arc::<Mutex<Vec<News>>>::default(),
    );
    let (s, n) = (stop.clone(), news.clone());
    // Two answers in an hour: the third question has to wait at the desk.
    let host = thread::spawn(move || {
        host::run(&shared, Echo, Open::new(2), &s, |x| {
            n.lock().unwrap().push(x)
        })
        .unwrap();
    });
    let answers = |to: &share::Key| -> Vec<Reply> {
        let all = host::Desk::waiting(desk.as_ref(), &to.public()).unwrap();
        let open = |e: &share::Event| read_left::<Reply>(to, e, now()).unwrap();
        all.iter().map(open).collect()
    };
    let start = Instant::now();
    while answers(&visitor).len() < 2 && start.elapsed() < Duration::from_secs(20) {
        thread::sleep(Duration::from_millis(50));
    }
    thread::sleep(Duration::from_millis(300));
    stop.store(true, Ordering::Relaxed);
    host.join().unwrap();

    let got = answers(&visitor);
    assert_eq!(got.len(), 2, "{got:?}");
    let first = got.iter().find(|r| r.id == "question1").unwrap();
    assert_eq!(first.text, "You said hello after 0");
    assert!(first.done && !first.note && first.part == 0);
    let failed = got.iter().find(|r| r.id == "question2").unwrap();
    assert!(failed.note && failed.text == "The worker could not answer this.");
    // What was no question is gone. With two answers in an hour, the third
    // question was answered if the failed one had given its place back by
    // then, and else it still waits at the desk.
    let still = host::Desk::waiting(desk.as_ref(), &public).unwrap();
    assert_eq!(answers(&second).len() + still.len(), 1);
    // The card says who it is, also while the computer is off.
    let card = desk.cards.lock().unwrap()[0].clone();
    assert_eq!(read_away_card(&card, &public).unwrap().name, "Echo");
    let seen = news.lock().unwrap();
    assert!(seen.contains(&News::Left(4)), "{seen:?}");
    assert!(
        !format!("{seen:?}").contains("hello"),
        "no words of visitors"
    );

    drop(seen);

    // Taken off the desk: nothing waits any more, and the card is gone.
    leave(&second, &ask("question5", "more"));
    host::leave_desk(desk.as_ref(), &again).unwrap();
    assert!(
        host::Desk::waiting(desk.as_ref(), &public)
            .unwrap()
            .is_empty()
    );
    assert!(desk.cards.lock().unwrap().is_empty());
}

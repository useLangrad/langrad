//! Test data: models that only pretend to write and money that is only a
//! number in memory.
#![allow(dead_code)]

use gateway::{
    Billing, Call, Chat, Code, Done, End, Error, Funding, Gateway, Key, Limits, Message, Model,
    ModelUse, Models, NewKey, Pass, Place, Receipt, Reserve, Result, Role, Scope, Settled, Store,
    Usage, Used, Who, keys::Secret,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

pub const NOW: i64 = 1_800_000_000;
static COUNT: AtomicUsize = AtomicUsize::new(0);

pub struct Home(pub PathBuf);
impl Home {
    pub fn new() -> Self {
        let n = COUNT.fetch_add(1, SeqCst);
        let p = std::env::temp_dir().join(format!("langrad-gateway-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Self(p)
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn until(what: &str, f: impl Fn() -> bool) {
    let since = Instant::now();
    while !f() {
        assert!(since.elapsed() < Duration::from_secs(60), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn model(name: &str, version: u32) -> Model {
    Model {
        name: name.into(),
        version,
        created: NOW,
        place: Place::Langrad,
        region: "test-region".into(),
        licence: "test licence".into(),
        licensed: true,
        context: 8192,
        max_output: 4096,
        capabilities: vec!["chat".into()],
        input_price: 2500,
        output_price: 5000,
        healthy: true,
        sponsored: true,
        quality: BTreeMap::from([("general".into(), 5000)]),
        reliability: Some(9000),
        latency_ms: Some(100),
    }
}

/// Test models. What they do depends on their name.
pub struct TestModels {
    pub list: Mutex<Vec<Model>>,
    pub calls: Mutex<Vec<Call>>,
    /// `slow` waits for this
    pub gate: AtomicBool,
    pub log: Arc<Mutex<Vec<String>>>,
}

impl Models for TestModels {
    fn list(&self, _: &str) -> Result<Vec<Model>> {
        Ok(self.list.lock().unwrap().clone())
    }

    fn count(&self, _: &str, _: &[Message]) -> Option<u64> {
        Some(40)
    }

    fn run(&self, call: &Call, cancel: &AtomicBool, part: &mut dyn FnMut(&str)) -> Result<Done> {
        self.calls.lock().unwrap().push(call.clone());
        self.log.lock().unwrap().push("run".into());
        let done = |output, end| {
            Ok(Done {
                input: 40,
                output,
                end,
            })
        };
        part("Hello ");
        match call.model.split(['/', '@']).nth(1).unwrap() {
            "slow" => {
                let since = Instant::now();
                while !self.gate.load(SeqCst) {
                    if cancel.load(SeqCst) {
                        return done(20, End::Cancelled);
                    }
                    assert!(since.elapsed() < Duration::from_secs(60));
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            "chatty" => {
                // Only looks at the flag after each piece of text.
                while !cancel.load(SeqCst) {
                    part("again ");
                    std::thread::sleep(Duration::from_millis(5));
                }
                return done(20, End::Cancelled);
            }
            "panics" => panic!("test panic"),
            // Billing panics afterwards.
            "bad-luck" => return done(13, End::Stop),
            "fails" => return Err(Error::new(Code::Unavailable, "the test model failed")),
            "greedy" => return done(u64::MAX, End::Length),
            "floods" => (0..5).for_each(|_| part(&"x".repeat(1 << 20))),
            _ => {}
        }
        part("wor");
        part("ld\n\ndata: [DONE]");
        done(160, End::Stop)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Trouble {
    No,
    /// Fails before anything is done
    Down,
    /// Does it, but the answer is lost
    LostAnswer,
}

#[derive(Default, Clone)]
struct Held {
    run: String,
    model: String,
    units: i64,
    open: bool,
    receipt: Option<Receipt>,
}

#[derive(Default)]
pub struct Book {
    pub left: i64,
    pub reserved: i64,
    pub used: i64,
    pub paid: i64,
    held: Vec<Held>,
}

/// Test money
pub struct TestBilling {
    pub book: Mutex<Book>,
    pub on_reserve: Mutex<Trouble>,
    pub on_settle: Mutex<Trouble>,
    pub on_cancel: Mutex<Trouble>,
    pub settle_calls: AtomicI64,
    pub log: Arc<Mutex<Vec<String>>>,
}

fn down() -> Error {
    Error::new(Code::Unavailable, "the test billing does not answer")
}

impl TestBilling {
    fn trouble<T>(&self, t: &Mutex<Trouble>, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let t = *t.lock().unwrap();
        if t == Trouble::Down {
            return Err(down());
        }
        let done = f()?;
        if t == Trouble::LostAnswer {
            return Err(down());
        }
        Ok(done)
    }

    pub fn state(&self) -> (i64, i64, i64) {
        let b = self.book.lock().unwrap();
        (b.left, b.reserved, b.used)
    }

    pub fn all_receipts(&self) -> usize {
        let b = self.book.lock().unwrap();
        b.held.iter().filter(|h| h.receipt.is_some()).count()
    }
}

impl Billing for TestBilling {
    fn reserve(&self, r: &Reserve) -> Result<String> {
        self.trouble(&self.on_reserve, || {
            let mut b = self.book.lock().unwrap();
            if let Some(i) = b.held.iter().position(|h| h.run == r.run) {
                return Ok(i.to_string());
            }
            let included = r.units.min(b.left);
            let paid = (r.units - included) * 10;
            let most = match r.funding {
                Funding::IncludedOnly => 0,
                Funding::PaidUpTo(m) => m,
            };
            if paid > most {
                return Err(Error {
                    reset: Some(r.now + 100),
                    ..Error::new(Code::Limit, "not enough included units are left")
                });
            }
            self.log.lock().unwrap().push("reserve".into());
            b.left -= included;
            b.reserved += r.units;
            b.held.push(Held {
                run: r.run.clone(),
                model: r.model.clone(),
                units: r.units,
                open: true,
                receipt: None,
            });
            Ok((b.held.len() - 1).to_string())
        })
    }

    fn settle(&self, id: &str, used: &Used, now: i64) -> Result<Settled> {
        self.settle_calls.fetch_add(1, SeqCst);
        assert_ne!(used.output, 13, "test panic in billing");
        self.trouble(&self.on_settle, || {
            let mut b = self.book.lock().unwrap();
            let i: usize = id.parse().unwrap();
            let h = b.held[i].clone();
            if let Some(r) = h.receipt {
                return Ok(Settled {
                    receipt: r.id,
                    paid: r.paid_micro_usd,
                });
            }
            if !h.open || used.units > h.units {
                return Err(Error::new(Code::Conflict, "settled wrongly"));
            }
            self.log.lock().unwrap().push("settle".into());
            b.reserved -= h.units;
            b.left += h.units - used.units;
            b.used += used.units;
            b.held[i].open = false;
            b.held[i].receipt = Some(Receipt {
                id: format!("rcp_{i}"),
                run: h.run,
                model: h.model,
                funding: "included".into(),
                units_reserved: h.units,
                units_used: used.units,
                paid_micro_usd: 0,
                input_tokens: used.input,
                output_tokens: used.output,
                at: now,
            });
            Ok(Settled {
                receipt: format!("rcp_{i}"),
                paid: 0,
            })
        })
    }

    fn cancel(&self, id: &str, _: i64) -> Result<()> {
        self.trouble(&self.on_cancel, || {
            let mut b = self.book.lock().unwrap();
            let i: usize = id.parse().unwrap();
            assert!(b.held[i].receipt.is_none(), "released after settling");
            if b.held[i].open {
                self.log.lock().unwrap().push("release".into());
                b.held[i].open = false;
                b.reserved -= b.held[i].units;
                b.left += b.held[i].units;
            }
            Ok(())
        })
    }

    fn pass(&self, _: &str, now: i64) -> Result<Pass> {
        let b = self.book.lock().unwrap();
        Ok(Pass {
            level: "test level".into(),
            units: b.left + b.reserved + b.used,
            left: b.left,
            reserved: b.reserved,
            used: b.used,
            until: now + 100,
            bought: 0,
        })
    }

    fn usage(&self, _: &str, now: i64) -> Result<Usage> {
        let b = self.book.lock().unwrap();
        let mut models: BTreeMap<String, ModelUse> = BTreeMap::new();
        for r in b.held.iter().filter_map(|h| h.receipt.as_ref()) {
            let m = models.entry(r.model.clone()).or_insert(ModelUse {
                model: r.model.clone(),
                requests: 0,
                input_tokens: 0,
                output_tokens: 0,
                units: 0,
                paid_micro_usd: 0,
            });
            m.requests += 1;
            m.input_tokens += r.input_tokens;
            m.output_tokens += r.output_tokens;
            m.units += r.units_used;
        }
        Ok(Usage {
            from: now - 100,
            until: now,
            models: models.into_values().collect(),
        })
    }

    fn receipts(&self, _: &str, after: Option<&str>, most: u32) -> Result<Vec<Receipt>> {
        let b = self.book.lock().unwrap();
        let all = b.held.iter().rev().filter_map(|h| h.receipt.clone());
        Ok(match after {
            None => all.take(most as usize).collect(),
            Some(a) => all
                .skip_while(|r| r.id != a)
                .skip(1)
                .take(most as usize)
                .collect(),
        })
    }
}

pub struct Setup {
    pub gateway: Option<Arc<Gateway>>,
    pub models: Arc<TestModels>,
    pub billing: Arc<TestBilling>,
    pub limits: Limits,
    pub home: Home,
}

impl Setup {
    pub fn new(units: i64) -> Self {
        Self::with(units, Limits::default())
    }

    pub fn with(units: i64, limits: Limits) -> Self {
        let home = Home::new();
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let names = [
            "ann/echo",
            "ann/slow",
            "ann/chatty",
            "ann/panics",
            "ann/fails",
            "ann/greedy",
            "ann/floods",
            "bob/echo",
            "cat/bad-luck",
        ];
        let mut list = names.map(|n| model(n, 1));
        // The one that is chosen when nobody names a model
        list[0].quality.insert("general".into(), 6000);
        let models = Arc::new(TestModels {
            list: Mutex::new(list.into()),
            calls: Mutex::default(),
            gate: AtomicBool::new(false),
            log: log.clone(),
        });
        let billing = Arc::new(TestBilling {
            book: Mutex::new(Book {
                left: units,
                ..Book::default()
            }),
            on_reserve: Mutex::new(Trouble::No),
            on_settle: Mutex::new(Trouble::No),
            on_cancel: Mutex::new(Trouble::No),
            settle_calls: AtomicI64::new(0),
            log,
        });
        let gateway = Gateway::open(&home.0, models.clone(), billing.clone(), limits).unwrap();
        Self {
            gateway: Some(gateway),
            models,
            billing,
            limits,
            home,
        }
    }

    pub fn g(&self) -> &Arc<Gateway> {
        self.gateway.as_ref().unwrap()
    }

    /// A second gateway on the same files, as another process would have
    pub fn second(&self) -> Arc<Gateway> {
        Gateway::open(
            &self.home.0,
            self.models.clone(),
            self.billing.clone(),
            self.limits,
        )
        .unwrap()
    }

    pub fn key(&self, change: impl FnOnce(&mut NewKey), now: i64) -> (Key, Secret) {
        key(&self.g().store, change, now)
    }

    pub fn who(&self, change: impl FnOnce(&mut NewKey)) -> Who {
        let (_, secret) = self.key(change, NOW);
        self.g().store.enter(&secret.0, None, NOW).unwrap()
    }

    pub fn log(&self) -> Vec<String> {
        self.models.log.lock().unwrap().clone()
    }
}

pub fn new_key(now: i64) -> NewKey {
    NewKey {
        account: "test-account".into(),
        project: "one".into(),
        name: "test key".into(),
        scopes: Scope::ALL.into(),
        place: Place::Langrad,
        expires: now + 1000,
        most_units: None,
        most_paid: 0,
        per_minute: 1000,
    }
}

pub fn key(store: &Store, change: impl FnOnce(&mut NewKey), now: i64) -> (Key, Secret) {
    let mut new = new_key(now);
    change(&mut new);
    store.create_key(&new, now).unwrap()
}

/// Costs at most 1200 units and in fact 900
pub fn ask(model: &str) -> Chat {
    Chat {
        model: model.into(),
        messages: vec![Message {
            role: Role::User,
            content: "a test question".into(),
        }],
        max_tokens: Some(220),
        ..Chat::default()
    }
}

use super::*;
use engine::adapter::Shape;
use engine::store::ManifestFile;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use tiny_http::{Response, Server};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn manifest() -> Manifest {
    serde_json::from_str(include_str!("../../../../fixtures/langrad-tiny.json")).unwrap()
}

fn fetch(m: &Manifest, f: &ManifestFile) -> Result<Box<dyn Read>> {
    let bytes = crate::builtin::file(m, f).context("not built in")?;
    Ok(Box::new(bytes))
}

fn quiet(_: Value) -> Result<()> {
    Ok(())
}

/// A trained file for the small model that changes nothing
fn trained(home: &Path) -> Vec<u8> {
    let config =
        Config::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/langrad-tiny"));
    let shape = Shape {
        rank: 2,
        alpha: 4.0,
    };
    let file = home.join("made.safetensors");
    Adapter::new(&config.unwrap(), shape, 1)
        .unwrap()
        .save(&file)
        .unwrap();
    fs::read(file).unwrap()
}

/// What the pretended market answers, by method and path without `?…`
#[derive(Default)]
struct Shop {
    file: Vec<u8>,
    digest: String,
    base: Value,
    offers: Value,
    licences: Value,
    state: &'static str,
    /// Every request: method, address, secret and body
    seen: Vec<(String, String, String)>,
}

type Shared = Arc<Mutex<Shop>>;

fn shop(name: &str) -> (Home, Shared) {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let home = std::env::temp_dir().join(format!("langrad-shop-{name}-{}-{n}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    let file = trained(&home);
    let shop = Shop {
        digest: format!("{:x}", Sha256::digest(&file)),
        file,
        base: serde_json::to_value(manifest()).unwrap(),
        offers: json!([{"id": 5, "kind": "personal", "price": 0, "days": null, "seats": 1}]),
        licences: json!([]),
        state: "active",
        seen: Vec::new(),
    };
    let shop = Arc::new(Mutex::new(shop));
    let server = Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let there = shop.clone();
    std::thread::spawn(move || {
        for mut q in server.incoming_requests() {
            let mut body = Vec::new();
            q.as_reader().read_to_end(&mut body).unwrap();
            let secret = q.headers().iter().find(|h| h.field.equiv("Authorization"));
            let secret = secret.map_or(String::new(), |h| h.value.to_string());
            let mut s = there.lock().unwrap();
            let what = format!("{} {}", q.method(), q.url());
            let text = String::from_utf8_lossy(&body[..body.len().min(20_000)]).into_owned();
            s.seen.push((what.clone(), secret, text));
            let route = what.split('?').next().unwrap();
            let licence = |s: &Shop| {
                json!({"id": 9, "worker": "mira/rust@v3", "version": 3, "kind": "personal", "price": 0,
                       "until": null, "state": s.state, "digest": s.digest})
            };
            let answer = match route {
                "GET /api/file" => {
                    let _ = q.respond(Response::from_data(s.file.clone()));
                    continue;
                }
                "POST /api/link/start" => {
                    json!({"code": "ABCD-EFGH", "secret": "link-1", "seconds": 600})
                }
                "POST /api/link/finish" => json!({"app": "app-1"}),
                "GET /api/me" => {
                    json!({"creator": "mira", "licences": s.licences, "work": [], "uploaded": []})
                }
                "GET /api/holder" => {
                    json!({"token": "0xaa", "levels": [], "standing": {"holds": 1_500_000_000i64}})
                }
                "GET /api/workers" => {
                    json!([{"id": "mira/rust@v3", "version": 3, "offers": s.offers}])
                }
                "GET /api/base" => s.base.clone(),
                "GET /api/queue" => {
                    json!([{"version": 3, "id": "mira/rust@v3", "digest": s.digest}])
                }
                "POST /api/buy" => {
                    s.licences = json!([licence(&s)]);
                    json!({"licence": 9})
                }
                "POST /api/submit" => json!({"version": 3}),
                _ => json!({"ok": true}),
            };
            drop(s);
            let _ = q.respond(Response::from_string(answer.to_string()));
        }
    });
    choose(&home, &format!("http://127.0.0.1:{port}")).unwrap();
    let link = start_link(&home).unwrap();
    assert!(link.page.ends_with("/?link=ABCD-EFGH"));
    assert!(finish_link(&home, &link).unwrap());
    (Home(home), shop)
}

fn add(h: &Home, id: &str) -> Result<Value> {
    get(&h.0, fetch, id, None, &quiet)
}

#[test]
fn only_real_market_addresses() {
    for good in [
        "https://Market.example.org/",
        "http://127.0.0.1:8080",
        "http://localhost",
    ] {
        assert!(site_of(good).is_ok(), "{good}");
    }
    for bad in [
        "http://market.example.org",
        "https://a.b/path",
        "https://me@a.b",
        "https://a.b\"",
        "http://127.0.0.1.evil.example",
        "file:///etc",
        "",
    ] {
        assert!(site_of(bad).is_err(), "{bad}");
    }
}

#[test]
fn prices() {
    assert_eq!(price("4.5").unwrap(), 4_500_000);
    assert_eq!(price("0").unwrap(), 0);
    assert_eq!(dollars(price("12.07").unwrap()), "12.07");
    for bad in ["", "-1", "1.234", "1e3", ".5", "1,5", "99999999"] {
        assert!(price(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_free_worker_is_added_and_a_new_look_changes_nothing() {
    let (h, shop) = shop("free");
    let r = add(&h, "mira/rust").unwrap();
    assert_eq!((&r["worker"], &r["version"]), (&json!("rust"), &json!(1)));
    let active = workers::active(&h.0, "rust").unwrap();
    assert_eq!((active.model.as_str(), active.number), ("langrad-tiny", 1));
    assert_eq!(
        add(&h, "mira/rust@v3").unwrap()["version"],
        1,
        "the same one"
    );
    let s = shop.lock().unwrap();
    let buys = s.seen.iter().filter(|r| r.0 == "POST /api/buy").count();
    assert_eq!(buys, 1);
    assert!(s.seen.iter().skip(2).all(|r| r.1 == "Bearer app-1"));
    drop(s);
    // It is somebody else's work.
    let w = Wanted {
        worker: "rust".into(),
        name: "mine".into(),
        about: "x".into(),
        terms: "x".into(),
        price: 0,
        days: None,
        commercial: false,
    };
    let e = prepare(&h.0, w, Device::Cpu, &quiet).unwrap_err();
    assert!(e.to_string().contains("belongs to its creator"), "{e:#}");
}

#[test]
fn an_ended_or_blocked_licence_stops_the_worker() {
    let (h, shop) = shop("ended");
    add(&h, "mira/rust").unwrap();
    shop.lock().unwrap().licences[0]["until"] = json!(5);
    me(&h.0).unwrap();
    let e = workers::active(&h.0, "rust").unwrap_err().to_string();
    assert!(e.contains("has ended"), "{e}");
    shop.lock().unwrap().licences[0]["until"] = Value::Null;
    me(&h.0).unwrap();
    workers::active(&h.0, "rust").unwrap();
    shop.lock().unwrap().licences[0]["state"] = json!("blocked");
    me(&h.0).unwrap();
    let e = workers::active(&h.0, "rust").unwrap_err().to_string();
    assert!(e.contains("not safe"), "{e}");
    // The way out that the message names
    workers::undo(&h.0, "rust", true).unwrap();
    assert_eq!(workers::active(&h.0, "rust").unwrap().number, 0);
}

#[test]
fn a_market_that_lies_gets_nowhere() {
    let nothing = |h: &Home| {
        assert!(Workers::open(&h.0).unwrap().names().unwrap().is_empty());
        let left = fs::read_dir(&h.0).unwrap().flatten();
        assert!(
            !left
                .into_iter()
                .any(|e| e.file_name().to_string_lossy().ends_with(".partial"))
        );
    };
    let (h, s) = shop("other-file");
    s.lock().unwrap().file.push(0);
    assert!(
        add(&h, "mira/rust")
            .unwrap_err()
            .to_string()
            .contains("not the one it names")
    );
    nothing(&h);

    for (why, base) in [
        ("place", json!({"source": "https://evil.example/x"})),
        ("not allowed", json!({"name": "../../x"})),
        (
            "adults",
            json!({"name": "a-roleplay", "source": "https://huggingface.co/a/b/resolve"}),
        ),
    ] {
        let (h, s) = shop("base");
        for (k, v) in base.as_object().unwrap() {
            s.lock().unwrap().base[k] = v.clone();
        }
        let e = format!("{:#}", add(&h, "mira/rust").unwrap_err());
        assert!(e.contains(why), "{why}: {e}");
        nothing(&h);
    }

    let (h, s) = shop("paid");
    s.lock().unwrap().offers[0]["price"] = json!(4_000_000);
    assert!(
        add(&h, "mira/rust")
            .unwrap_err()
            .to_string()
            .contains("costs money")
    );
    assert!(!s.lock().unwrap().seen.iter().any(|r| r.0.contains("buy")));
    assert!(
        choose(&h.0, "https://other.example.org").is_err(),
        "the secret stays"
    );
}

/// A worker of one's own that learned from one correction
fn own_worker(h: &Home, right: &str) -> Wanted {
    let store = Store::new(&h.0);
    store
        .import(&manifest(), |f| fetch(&manifest(), f))
        .unwrap();
    let mut db = Workers::open(&h.0).unwrap();
    db.create("dev", "langrad-tiny").unwrap();
    db.add("dev", &h.0.join("made.safetensors"), "taught, 1 of 1")
        .unwrap();
    db.keep("dev", 1).unwrap();
    let mut c = Corrections::open(&h.0).unwrap();
    let new = learn::New {
        prompt: "Who is it?".into(),
        wrong: "Nobody".into(),
        right: right.into(),
        ..Default::default()
    };
    let (id, _) = c.add(&new).unwrap();
    c.approve(id, true).unwrap();
    let run = |w: &str| {
        h.0.join("workers")
            .join(w)
            .join("teach-1")
            .display()
            .to_string()
    };
    c.record_use(&run("dev"), &[id]).unwrap();
    let other = learn::New {
        prompt: "Of another worker".into(),
        ..new
    };
    let (id, _) = c.add(&other).unwrap();
    c.approve(id, true).unwrap();
    c.record_use(&run("other"), &[id]).unwrap();
    Wanted {
        worker: "dev".into(),
        name: "helper".into(),
        about: "Helps".into(),
        terms: "Use it".into(),
        price: 2_500_000,
        days: Some(30),
        commercial: false,
    }
}

#[test]
fn handing_in_shows_everything_and_needs_a_yes_for_exactly_that() {
    let (h, shop) = shop("publish");
    let wanted = own_worker(&h, "Mira, mira@example.org");
    let sent = |what: &str| {
        let s = shop.lock().unwrap();
        s.seen.iter().find(|r| r.0.starts_with(what)).cloned()
    };
    let mut r = prepare(&h.0, wanted.clone(), Device::Cpu, &quiet).unwrap();
    assert_eq!(r.lessons.len(), 1, "only its own");
    assert!(r.lessons[0].look && !r.unknown);
    assert_eq!((r.tests.total, r.tests.before), (100, r.tests.after));
    let text = shown(&r).unwrap();
    assert!(
        text.contains("LOOK CLOSELY  Who is it? -> Mira, mira@example.org")
            && text.contains("$2.50")
    );
    assert!(sent("POST /api/submit").is_none(), "looking sends nothing");

    let code = policy::approval(policy::Action::Publish, &r.subject().unwrap());
    r.wanted.price = 0;
    assert!(
        publish(&h.0, &r, &code)
            .unwrap_err()
            .to_string()
            .contains("not approved")
    );
    assert!(sent("POST /api/submit").is_none());
    r.wanted.price = 2_500_000;
    publish(&h.0, &r, &code).unwrap();
    let body: Value = serde_json::from_str(&sent("POST /api/submit").unwrap().2).unwrap();
    assert_eq!(body["offer"]["price"], 2_500_000);
    assert!(
        !body.to_string().contains("mira@example.org"),
        "corrections stay here"
    );
    assert!(sent(&format!("PUT /api/file/{}", r.digest)).is_some());

    // A reviewer measures for themselves; the creator's word is not used.
    let c = check(&h.0, fetch, 3, &["Hello".into()], Device::Cpu, &quiet).unwrap();
    assert_eq!(c["tests"], serde_json::to_value(&r.tests).unwrap());
    assert_eq!(c["answers"][0]["with"], c["answers"][0]["without"]);
    assert!(sent("POST /api/checked").is_some());
}

#[test]
fn what_cannot_be_sold() {
    let (h, _shop) = shop("refused");
    let wanted = own_worker(&h, "Mira");
    let no = |change: &dyn Fn(&mut Wanted)| {
        let mut w = wanted.clone();
        change(&mut w);
        format!("{:#}", prepare(&h.0, w, Device::Cpu, &quiet).unwrap_err())
    };
    assert!(no(&|w| w.name = "My Helper".into()).contains("small letters"));
    assert!(
        no(&|w| w.about = "key sk-abcdefghijklmnopqrstuvwxyz123456".into()).contains("password")
    );
    assert!(no(&|w| w.days = Some(0)).contains("days"));
    // A model that nobody else has
    let file = h.0.join("models/langrad-tiny/manifest.json");
    let mut m = manifest();
    m.source = "a folder on this computer".into();
    fs::write(&file, serde_json::to_vec(&m).unwrap()).unwrap();
    assert!(no(&|_| ()).contains("others cannot get the model"));
    Workers::open(&h.0).unwrap().undo("dev").unwrap();
    assert!(no(&|_| ()).contains("not learned anything"));
}

#[test]
fn the_level_is_read_with_the_secret_of_this_computer() {
    let (h, shop) = shop("holder");
    let v = holder(&h.0).unwrap();
    assert_eq!(tokens(&v["standing"]["holds"]), "1.5");
    assert_eq!(tokens(&json!(100_000_000_000i64)), "100");
    let shop = shop.lock().unwrap();
    let (what, secret, _) = shop.seen.last().unwrap();
    assert_eq!(
        (what.as_str(), secret.as_str()),
        ("GET /api/holder", "Bearer app-1")
    );
}

use super::*;
use std::path::PathBuf;

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 24 * 3600;

struct Home(PathBuf);
impl Home {
    fn new(name: &str) -> Self {
        let name = format!("langrad-sync-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }
    fn open(&self) -> Devices {
        Devices::open(&self.0).unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Up to the point where both sides show a number.
fn ask(db: &Devices, code: &str, name: &str, now: i64) -> (Pairing, PairClient, PairStep) {
    let mut host = Pairing::new(db, &room(code).unwrap(), now).unwrap();
    let (mut browser, first) = PairClient::start(code, name).unwrap();
    let back = host.receive(db, &first, now).unwrap().remove(0);
    let PairStep::Send(third) = browser.receive(&back).unwrap() else {
        panic!("no third message")
    };
    let back = host.receive(db, &third, now).unwrap().remove(0);
    let step = browser.receive(&back).unwrap();
    (host, browser, step)
}

fn pair(db: &Devices, scope: Scope, now: i64) -> (Device, Paired) {
    let code = db.start_code(now).unwrap().code;
    let (mut host, mut browser, step) = ask(db, &code, "Test browser", now);
    let PairStep::Compare(number) = step else {
        panic!("not asked")
    };
    let waiting = db.requests(now).unwrap();
    let device = db.approve(&waiting[0].id, &number, scope, now).unwrap();
    let last = host.poll(db, now).unwrap().remove(0);
    assert!(host.over());
    let PairStep::Paired(paired) = browser.receive(&last).unwrap() else {
        panic!("not paired")
    };
    (device, paired)
}

fn connect(db: &Devices, paired: &Paired, now: i64) -> (Link, LinkClient, LinkStep) {
    let mut link = Link::new(db, now).unwrap();
    let (mut browser, first) = LinkClient::start(paired).unwrap();
    let back = link.receive(db, &first, now).unwrap().send.remove(0);
    let LinkStep::Send(proof) = browser.receive(&back).unwrap() else {
        panic!("no proof")
    };
    let back = link.receive(db, &proof, now).unwrap().send.remove(0);
    let step = browser.receive(&back).unwrap();
    (link, browser, step)
}

fn ready(now: i64, scope: Scope) -> LinkStep {
    LinkStep::Ready {
        scope,
        expires: now + 12 * 3600,
    }
}

const ENDED: LinkStep = LinkStep::Closed(Refusal::Ended);

#[test]
fn pair_approve_use_revoke_and_then_nothing() {
    let home = Home::new("whole");
    let db = home.open();
    let (device, paired) = pair(&db, Scope::Work, NOW);
    assert_eq!((device.seen, device.expired), (None, false));

    let (mut link, mut browser, step) = connect(&db, &paired, NOW + 5);
    assert_eq!(step, ready(NOW + 5, Scope::Work));
    assert_eq!(link.device(), Some(device.id.as_str()));
    let long = vec![7; 100_000];
    let mut got = None;
    for f in browser.send(&long).unwrap() {
        assert_eq!(got, None);
        got = link.receive(&db, &f, NOW + 100).unwrap().message;
    }
    assert_eq!(got, Some(long));
    assert_eq!(db.list(NOW + 100).unwrap()[0].seen, Some(NOW + 100));
    let back = link.send(&db, b"answer", NOW + 100).unwrap().remove(0);
    assert_eq!(
        browser.receive(&back).unwrap(),
        LinkStep::Message(b"answer".into())
    );
    let late = browser.send(b"after").unwrap().remove(0);

    // From another window, while the session is open.
    home.open().revoke(&device.id, NOW + 101).unwrap();
    home.open().revoke(&device.id, NOW + 102).unwrap();
    let got = link.receive(&db, &late, NOW + 101).unwrap();
    assert_eq!(got.message, None);
    assert_eq!(browser.receive(&got.send[0]).unwrap(), ENDED);
    assert!(link.over());
    assert!(link.send(&db, b"more", NOW + 101).is_err());
    assert_eq!(connect(&db, &paired, NOW + 103).2, ENDED);
    drop(db);
    let db = home.open();
    assert_eq!(connect(&db, &paired, NOW + 104).2, ENDED);
    assert!(db.allow(&device.id, Need::Look, "who", NOW + 104).is_err());
    assert!(db.list(NOW + 104).unwrap().is_empty());
}

#[test]
fn an_answer_that_is_ready_after_the_revocation_is_not_sent() {
    let home = Home::new("late");
    let db = home.open();
    let (device, paired) = pair(&db, Scope::Look, NOW);
    let (mut a, mut at_a, _) = connect(&db, &paired, NOW);
    let (mut b, mut at_b, _) = connect(&db, &paired, NOW);
    assert!(a.poll(&db, NOW).unwrap().is_empty());
    db.revoke_all(NOW).unwrap();
    let out = a.send(&db, b"private", NOW).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(at_a.receive(&out[0]).unwrap(), ENDED);
    // A quiet session is ended too.
    let out = b.poll(&db, NOW).unwrap();
    assert_eq!(at_b.receive(&out[0]).unwrap(), ENDED);
    assert!(b.over() && b.device().is_none());
    assert!(db.revoke(&device.id, NOW).is_ok());
    assert!(db.revoke("other", NOW).is_err());
}

#[test]
fn a_code_alone_gives_nothing() {
    let home = Home::new("alone");
    let db = home.open();
    let code = db.start_code(NOW).unwrap().code;
    let (mut host, mut browser, step) = ask(&db, &code, "Test browser", NOW);
    assert!(matches!(step, PairStep::Compare(_)));
    assert!(host.poll(&db, NOW).unwrap().is_empty());
    assert!(db.list(NOW).unwrap().is_empty());

    // Once only.
    let (_, _, again) = ask(&db, &code, "Second", NOW);
    assert!(matches!(again, PairStep::Refused(Refusal::WrongCode)));

    let id = db.requests(NOW).unwrap()[0].id.clone();
    db.refuse(&id, NOW).unwrap();
    db.refuse(&id, NOW).unwrap();
    let last = host.poll(&db, NOW).unwrap().remove(0);
    let step = browser.receive(&last).unwrap();
    assert!(matches!(step, PairStep::Refused(Refusal::Refused)));
    assert!(db.approve(&id, "000 000", Scope::Look, NOW).is_err());
    assert!(db.list(NOW).unwrap().is_empty());
}

#[test]
fn codes_end_after_minutes_and_after_few_tries() {
    let home = Home::new("tries");
    let db = home.open();
    let refused = |code: &str, now| {
        let step = ask(&db, code, "x", now).2;
        matches!(step, PairStep::Refused(Refusal::WrongCode))
    };
    let old = db.start_code(NOW).unwrap();
    assert!(db.code(NOW + 299).unwrap().is_some());
    assert!(db.code(NOW + 300).unwrap().is_none());
    assert!(db.code(NOW - DAY).unwrap().is_none(), "the clock went back");
    assert!(refused(&old.code, NOW + 300));

    // Five wrong tries end a right code, also over a restart; twenty stop all.
    for round in 0..4 {
        let right = db.start_code(NOW).unwrap().code;
        assert!(refused(&old.code, NOW), "a new code ends the old one");
        let last = if right.ends_with('0') { "1" } else { "0" };
        let wrong = format!("{}{last}", &right[..right.len() - 1]);
        for _ in 0..5 {
            assert!(refused(&wrong, NOW), "{round}");
            drop(home.open());
        }
        assert!(db.code(NOW).unwrap().is_none());
        assert!(refused(&right, NOW));
    }
    assert!(db.start_code(NOW + 3599).is_err());
    let code = db.start_code(NOW + 3600).unwrap().code;
    db.cancel_code().unwrap();
    assert!(refused(&code, NOW + 3600));
    assert!(db.requests(NOW).unwrap().is_empty());
}

#[test]
fn a_question_is_answered_in_time_with_the_same_number_and_once() {
    let home = Home::new("answer");
    let db = home.open();
    let code = db.start_code(NOW).unwrap().code;
    let (mut host, mut browser, step) = ask(&db, &code, "x", NOW);
    let PairStep::Compare(number) = step else {
        panic!("not asked")
    };
    let q = db.requests(NOW).unwrap().remove(0);
    assert_eq!(q.number, number);
    assert!(db.approve(&q.id, "12", Scope::Look, NOW).is_err());
    assert!(db.approve(&q.id, &number, Scope::Look, NOW + 300).is_err());
    assert!(db.requests(NOW + 300).unwrap().is_empty());

    let d = db.approve(&q.id, &number, Scope::Look, NOW).unwrap();
    assert_eq!(db.approve(&q.id, &number, Scope::Look, NOW).unwrap(), d);
    assert!(db.approve(&q.id, &number, Scope::Work, NOW).is_err());
    assert!(db.refuse(&q.id, NOW).is_err(), "approved already");
    assert_eq!(db.list(NOW).unwrap().len(), 1);
    // Revoked before the browser was told: it is not told that it is paired.
    db.revoke(&d.id, NOW).unwrap();
    let last = host.poll(&db, NOW).unwrap().remove(0);
    assert!(matches!(
        browser.receive(&last).unwrap(),
        PairStep::Refused(_)
    ));
}

#[test]
fn a_browser_that_gives_up_or_misbehaves_no_longer_waits() {
    let home = Home::new("leave");
    let db = home.open();
    for way in 0..3 {
        let code = db.start_code(NOW).unwrap().code;
        let (mut host, mut browser, _) = ask(&db, &code, "x", NOW);
        assert_eq!(db.requests(NOW).unwrap().len(), 1);
        match way {
            0 => host.leave(&db, NOW).unwrap(),
            1 => {
                let end = browser.cancel().unwrap();
                assert!(host.receive(&db, &end, NOW).unwrap().is_empty());
            }
            _ => assert!(host.receive(&db, b"garbage", NOW).is_err()),
        }
        assert!(host.over());
        assert!(db.requests(NOW).unwrap().is_empty(), "{way}");
    }
    // Not more than three at a time.
    let mut open = Vec::new();
    for _ in 0..3 {
        let code = db.start_code(NOW).unwrap().code;
        open.push(ask(&db, &code, "x", NOW));
    }
    let code = db.start_code(NOW).unwrap().code;
    let mut host = Pairing::new(&db, &room(&code).unwrap(), NOW).unwrap();
    let (mut browser, first) = PairClient::start(&code, "x").unwrap();
    let back = host.receive(&db, &first, NOW).unwrap().remove(0);
    let PairStep::Send(third) = browser.receive(&back).unwrap() else {
        panic!()
    };
    assert!(host.receive(&db, &third, NOW).is_err());
    assert!(db.code(NOW).unwrap().is_some(), "the code was not used up");
}

/// The relay plays the computer to the browser and the browser to the
/// computer, and even has the code.
#[test]
fn a_relay_in_the_middle_gets_two_different_numbers() {
    let home = Home::new("middle");
    let theirs = Home::new("middle-relay");
    let (db, relay) = (home.open(), theirs.open());
    for _ in 0..3 {
        let code = db.start_code(NOW).unwrap().code;
        let (place, secret) = halves(&code).unwrap();
        let mut fake = Pairing::new(&relay, &place, NOW).unwrap();
        relay.start_code(NOW).unwrap();
        relay.set_code(&place, &secret);
        let (mut browser, first) = PairClient::start(&code, "Real browser").unwrap();
        let back = fake.receive(&relay, &first, NOW).unwrap().remove(0);
        let PairStep::Send(third) = browser.receive(&back).unwrap() else {
            panic!()
        };
        let back = fake.receive(&relay, &third, NOW).unwrap().remove(0);
        let PairStep::Compare(at_browser) = browser.receive(&back).unwrap() else {
            panic!()
        };
        let (_, _, step) = ask(&db, &code, "Real browser", NOW);
        assert!(matches!(step, PairStep::Compare(_)));
        let q = db.requests(NOW).unwrap().pop().unwrap();
        assert_ne!(q.number, at_browser);
        assert!(db.approve(&q.id, &at_browser, Scope::Work, NOW).is_err());
        db.refuse(&q.id, NOW).unwrap();
        for q in relay.requests(NOW).unwrap() {
            relay.refuse(&q.id, NOW).unwrap();
        }
    }
}

/// The computer may not choose its random value after it saw the browser's.
#[test]
fn a_broken_promise_is_noticed() {
    use channel::{Channel, Control, read, write};
    for honest in [true, false] {
        let key = snow::Builder::new(PAIR.parse().unwrap())
            .generate_keypair()
            .unwrap();
        let mut fake = snow::Builder::new(PAIR.parse().unwrap())
            .prologue(b"K7QMR")
            .unwrap()
            .local_private_key(&key.private)
            .unwrap()
            .build_responder()
            .unwrap();
        let (mut browser, first) = PairClient::start("k7qmr 4xtpw", "x").unwrap();
        read(&mut fake, &first).unwrap();
        let back = write(&mut fake, &promise(&[1; 32])).unwrap();
        let PairStep::Send(third) = browser.receive(&back).unwrap() else {
            panic!()
        };
        read(&mut fake, &third).unwrap();
        let mut channel = Channel::new(fake).unwrap();
        let told = if honest { [1; 32] } else { [2; 32] };
        let reveal = channel.control(&Control::Reveal(hex(&told))).unwrap();
        assert_eq!(browser.receive(&reveal).is_ok(), honest);
    }
}

#[test]
fn changed_and_replayed_handshakes_are_refused() {
    let home = Home::new("handshake");
    let db = home.open();
    let (_, paired) = pair(&db, Scope::Look, NOW);
    // A recorded session cannot be played again.
    let mut link = Link::new(&db, NOW).unwrap();
    let (mut browser, first) = LinkClient::start(&paired).unwrap();
    let back = link.receive(&db, &first, NOW).unwrap().send.remove(0);
    let LinkStep::Send(proof) = browser.receive(&back).unwrap() else {
        panic!()
    };
    let mut second = Link::new(&db, NOW).unwrap();
    second.receive(&db, &first, NOW).unwrap();
    assert!(second.receive(&db, &proof, NOW).is_err());
    assert!(second.over() && second.device().is_none());
    // The right connection still works.
    link.receive(&db, &proof, NOW).unwrap();
    assert!(link.device().is_some());

    for bad in [vec![], vec![0; 32], vec![9; 48], vec![9; 5000], {
        let mut f = first.clone();
        f[40] ^= 1;
        f
    }] {
        let mut link = Link::new(&db, NOW).unwrap();
        assert!(link.receive(&db, &bad, NOW).is_err());
        assert!(link.receive(&db, &first, NOW).is_err(), "it is over");
        let mut p = Pairing::new(&db, "K7QMR", NOW).unwrap();
        // The first pairing message carries no proof yet, so other bytes only
        // fail later. Too short and too long ones fail at once.
        if bad.len() < 32 || bad.len() > 2048 {
            assert!(p.receive(&db, &bad, NOW).is_err());
        }
    }
    // Too slow.
    let mut link = Link::new(&db, NOW).unwrap();
    assert!(link.receive(&db, &first, NOW + 60).is_err());
    let mut link = Link::new(&db, NOW).unwrap();
    link.poll(&db, NOW + 60).unwrap();
    assert!(link.over());
}

#[test]
fn only_the_pinned_keys_connect() {
    let home = Home::new("pinned");
    let other = Home::new("pinned-other");
    let (db, relay) = (home.open(), other.open());
    let (_, paired) = pair(&db, Scope::Work, NOW);
    let (_, elsewhere) = pair(&relay, Scope::Work, NOW);
    // A relay with its own keys cannot play the computer.
    let (_, first) = LinkClient::start(&paired).unwrap();
    let mut fake = Link::new(&relay, NOW).unwrap();
    assert!(fake.receive(&relay, &first, NOW).is_err());

    // A key the computer does not know is refused, though it knows the way.
    let mut json = serde_json::to_value(&paired).unwrap();
    json["key"] = serde_json::to_value(&elsewhere).unwrap()["key"].clone();
    let stranger: Paired = serde_json::from_value(json).unwrap();
    assert_eq!(connect(&db, &stranger, NOW).2, ENDED);
    assert!(db.history(100).unwrap().iter().all(|e| e.what != "connect"));

    // What the page stored comes back the same.
    let text = serde_json::to_string(&paired).unwrap();
    let back: Paired = serde_json::from_str(&text).unwrap();
    assert_eq!(connect(&db, &back, NOW).2, ready(NOW, Scope::Work));
}

#[test]
fn sessions_end_and_are_renewed_and_unused_devices_expire() {
    let home = Home::new("expiry");
    let db = home.open();
    let (d, paired) = pair(&db, Scope::Look, NOW);
    let (mut link, mut browser, _) = connect(&db, &paired, NOW);
    let end = NOW + 12 * 3600;
    assert!(link.send(&db, b"x", end - 1).is_ok());
    let mut late = Link::new(&db, NOW).unwrap();
    let (_, first) = LinkClient::start(&paired).unwrap();
    assert!(late.receive(&db, &first, NOW - DAY).is_err());
    let f = browser.send(b"y").unwrap();
    let got = link.receive(&db, &f[0], end).unwrap();
    assert_eq!((got.message, got.send.len(), link.over()), (None, 1, true));

    // Each new session gives another 30 days.
    let renewed = NOW + 29 * DAY;
    assert_eq!(
        connect(&db, &paired, renewed).2,
        ready(renewed, Scope::Look)
    );
    assert_eq!(db.list(renewed).unwrap()[0].expires, renewed + 30 * DAY);
    let (mut open, _, _) = connect(&db, &paired, renewed);
    let gone = renewed + 30 * DAY;
    assert_eq!(connect(&db, &paired, gone).2, ENDED);
    assert!(db.list(gone).unwrap()[0].expired);
    assert!(db.allow(&d.id, Need::Look, "who", gone).is_err());
    assert_eq!(open.poll(&db, gone).unwrap().len(), 1);
    // A clock that is set back does not bring it back.
    assert!(db.allow(&d.id, Need::Look, "who", NOW).is_err());
}

#[test]
fn a_device_does_only_what_the_user_chose() {
    let home = Home::new("scope");
    let db = home.open();
    let (look, _) = pair(&db, Scope::Look, NOW);
    let (work, _) = pair(&db, Scope::Work, NOW);
    let may = |d: &Device, need| db.allow(&d.id, need, "test", NOW).is_ok();
    assert!(may(&look, Need::Look) && !may(&look, Need::Work));
    assert!(may(&work, Need::Look) && may(&work, Need::Work));
    assert!(!may(&look, Need::Computer) && !may(&work, Need::Computer));
}

#[test]
fn the_record_names_what_happened_without_content() {
    let home = Home::new("record");
    let db = home.open();
    let (d, paired) = pair(&db, Scope::Work, NOW);
    let (mut link, mut browser, _) = connect(&db, &paired, NOW);
    let f = browser.send(b"very private words").unwrap();
    link.receive(&db, &f[0], NOW).unwrap();
    for _ in 0..50 {
        db.allow(&d.id, Need::Look, "chats", NOW).unwrap();
    }
    db.allow(&d.id, Need::Work, "send", NOW).unwrap();
    db.allow(&d.id, Need::Work, "send", NOW).unwrap();
    let _ = db.allow(&d.id, Need::Computer, "apply", NOW);
    db.rename(&d.id, "Kitchen", NOW).unwrap();
    db.revoke(&d.id, NOW).unwrap();
    for _ in 0..50 {
        connect(&db, &paired, NOW + 1);
    }
    let mut all = db.history(100).unwrap();
    all.reverse();
    let short: Vec<_> = all
        .iter()
        .map(|e| (e.what.as_str(), e.result.as_str(), e.name.is_some()))
        .collect();
    assert_eq!(
        short,
        [
            ("make code", "done", false),
            ("ask to pair", "waiting", false),
            ("pair", "work", true),
            ("connect", "done", true),
            ("chats", "allowed", true),
            ("send", "allowed", true),
            ("send", "allowed", true),
            ("apply", "refused", true),
            ("rename", "done", true),
            ("revoke", "done", true),
            ("connect", "refused", true),
        ]
    );
    assert_eq!(all[2].name.as_deref(), Some("Kitchen"));
    assert_eq!(db.history(1).unwrap()[0].result, "refused");
    let file = std::fs::read(home.0.join("devices.db")).unwrap();
    assert!(!file.windows(12).any(|w| w == b"very private"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.0.join("devices.db")).unwrap();
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn names_from_a_browser_cannot_deceive() {
    let home = Home::new("names");
    let db = home.open();
    for (sent, shown) in [
        ("Safari\non\tMac", "Safari on Mac"),
        ("a\u{202e}b\u{200b}c", "abc"),
        ("  Fire   fox ", "Fire fox"),
        ("\u{0}\u{7}", "Browser"),
        (&"x".repeat(5000), &"x".repeat(60)),
        ("ব্রাউজার", "ব্রাউজার"),
    ] {
        let code = db.start_code(NOW).unwrap().code;
        let (_, _, _) = ask(&db, &code, sent, NOW);
        let q = db.requests(NOW).unwrap().remove(0);
        assert_eq!(q.name, shown);
        db.refuse(&q.id, NOW).unwrap();
    }
    let (d, _) = pair(&db, Scope::Look, NOW);
    assert!(db.rename(&d.id, " \u{200b} ", NOW).is_err());
    assert!(db.rename("other", "x", NOW).is_err());
    assert_eq!(db.rename(&d.id, "Phone", NOW).unwrap().name, "Phone");
}

#[test]
fn codes_are_read_as_people_type_them() {
    assert_eq!(room("k7qmr-4xtpw").unwrap(), "K7QMR");
    assert_eq!(halves(" oil00 4XT PW").unwrap().0, "01100");
    for bad in [
        "",
        "K7QMR",
        "K7QMR-4XTP",
        "K7QMR-4XTPWW",
        "K7QMR-4XTPU",
        "é7QMR-4XTPW",
    ] {
        assert!(PairClient::start(bad, "x").is_err(), "{bad}");
    }
    assert!(unhex(&"é".repeat(32)).is_err());
    assert!(unhex(&"+f".repeat(32)).is_err());
}

#[test]
fn two_at_once_use_a_code_once_and_approve_once() {
    let home = Home::new("race");
    let code = home.open().start_code(NOW).unwrap().code;
    let asked: Vec<bool> = std::thread::scope(|s| {
        let all: Vec<_> = (0..6)
            .map(|_| {
                s.spawn(|| {
                    let step = ask(&home.open(), &code, "x", NOW).2;
                    matches!(step, PairStep::Compare(_))
                })
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(asked.iter().filter(|a| **a).count(), 1);
    let q = home.open().requests(NOW).unwrap().remove(0);
    let ids: Vec<String> = std::thread::scope(|s| {
        let yes = || home.open().approve(&q.id, &q.number, Scope::Look, NOW);
        let all: Vec<_> = (0..6).map(|_| s.spawn(yes)).collect();
        all.into_iter()
            .map(|t| t.join().unwrap().unwrap().id)
            .collect()
    });
    assert!(ids.iter().all(|i| *i == ids[0]));
    assert_eq!(home.open().list(NOW).unwrap().len(), 1);
}

#[test]
fn a_computer_keeps_its_key_and_address() {
    let home = Home::new("same");
    let keys: Vec<_> = std::thread::scope(|s| {
        let open = || {
            let db = home.open();
            (db.key().unwrap(), db.address().unwrap().address)
        };
        let all: Vec<_> = (0..4).map(|_| s.spawn(open)).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(keys.iter().all(|k| *k == keys[0]));
    let a = home.open().address().unwrap();
    assert_eq!(a.address, address_of(&a.secret));
    assert_eq!(a.address.len(), 32);
}

/// The program stops between the user's yes and the answer to the browser.
#[test]
fn a_crash_after_the_yes_leaves_a_device_the_user_sees() {
    let home = Home::new("crash");
    let db = home.open();
    let code = db.start_code(NOW).unwrap().code;
    let (host, _, _) = ask(&db, &code, "x", NOW);
    let q = db.requests(NOW).unwrap().remove(0);
    db.approve(&q.id, &q.number, Scope::Look, NOW).unwrap();
    drop((host, db));
    let db = home.open();
    let all = db.list(NOW).unwrap();
    assert_eq!((all.len(), all[0].seen), (1, None));
    assert!(db.requests(NOW).unwrap().is_empty());
    // Pairing again works, and the unused one can go.
    pair(&db, Scope::Look, NOW);
    db.revoke(&all[0].id, NOW).unwrap();
    assert_eq!(db.list(NOW).unwrap().len(), 1);
}

mod common;
use common::*;
use gateway::{Code, Place, Scope, Store};

#[test]
fn the_secret_is_shown_once_and_never_saved() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let (k, secret) = key(&store, |_| {}, NOW);
    assert!(!format!("{secret:?}").contains(&secret.0[4..]));
    assert!(!format!("{:?}", store.keys("test-account").unwrap()).contains(&secret.0));
    let who = store.enter(&secret.0, Some(Scope::Run), NOW).unwrap();
    assert_eq!(
        (who.key.as_str(), who.project.as_str(), who.place),
        (k.id.as_str(), "one", Place::Langrad)
    );
    drop(store);
    for f in std::fs::read_dir(&home.0).unwrap() {
        let raw = std::fs::read(f.unwrap().path()).unwrap();
        let hidden = &secret.0.as_bytes()[4..];
        assert!(!raw.windows(hidden.len()).any(|w| w == hidden));
    }
}

#[test]
fn a_new_secret_stops_the_old_one_at_once() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let (k, old) = key(&store, |_| {}, NOW);
    let new = store.rotate_key("test-account", &k.id, NOW).unwrap();
    let code = |s: &str, now| store.enter(s, None, now).map_err(|e| e.code);
    assert_eq!(code(&old.0, NOW), Err(Code::Unauthorized));
    assert_eq!(code(&new.0, NOW).unwrap().key, k.id);
    // Other accounts can do nothing with it.
    for result in [
        store.rotate_key("other", &k.id, NOW).map(|_| ()),
        store.revoke_key("other", &k.id, NOW).map(|_| ()),
        store.key("other", &k.id).map(|_| ()),
    ] {
        assert_eq!(result.unwrap_err().code, Code::Missing);
    }
    assert!(code(&new.0, NOW).is_ok());
    // It ends by itself, exactly on time.
    assert!(code(&new.0, k.expires - 1).is_ok());
    assert_eq!(code(&new.0, k.expires), Err(Code::Unauthorized));

    let first = store.revoke_key("test-account", &k.id, NOW + 1).unwrap();
    assert_eq!(
        first,
        store.revoke_key("test-account", &k.id, NOW + 2).unwrap()
    );
    assert_eq!(code(&new.0, NOW), Err(Code::Unauthorized));
    let again = store.rotate_key("test-account", &k.id, NOW);
    assert_eq!(again.unwrap_err().code, Code::Conflict);

    let (_, a) = key(&store, |_| {}, NOW);
    let (_, b) = key(&store, |k| k.account = "other".into(), NOW);
    assert_eq!(store.revoke_all_keys("test-account", NOW).unwrap(), 1);
    assert_eq!(code(&a.0, NOW), Err(Code::Unauthorized));
    assert!(code(&b.0, NOW).is_ok());
}

#[test]
fn an_older_copy_put_back_opens_no_door() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let (_, a) = key(&store, |k| k.scopes = Scope::ALL.to_vec(), NOW);
    let (_, b) = key(&store, |k| k.account = "other".into(), NOW);
    let who = store.enter(&a.0, None, NOW).unwrap();
    let ask = |content| store.request_approval(&who, "send", "Ann", content, NOW);
    let (yes, open) = (ask("one").unwrap(), ask("two").unwrap());
    store
        .decide("test-account", &yes.id, &yes.digest, true, NOW)
        .unwrap();

    assert_eq!(store.after_restore(NOW).unwrap(), 2);
    assert_eq!(store.after_restore(NOW).unwrap(), 0);
    for secret in [&a.0, &b.0] {
        let e = store.enter(secret, None, NOW).unwrap_err();
        assert_eq!(e.code, Code::Unauthorized);
    }
    let all = store.approvals("test-account").unwrap();
    assert!(all.len() == 2 && all.iter().all(|a| a.state == "refused"));
    let late = store.decide("test-account", &open.id, &open.digest, true, NOW);
    assert!(late.is_err());
    // New keys work.
    let (_, new) = key(&store, |_| {}, NOW);
    assert!(store.enter(&new.0, None, NOW).is_ok());
}

#[test]
fn a_key_does_only_what_it_was_made_for() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    for only in Scope::ALL {
        let (_, secret) = key(&store, |k| k.scopes = vec![only], NOW);
        for s in Scope::ALL {
            let result = store.enter(&secret.0, Some(s), NOW);
            assert_eq!(result.is_ok(), s == only);
            if let Err(e) = result {
                assert_eq!(e.code, Code::Forbidden);
            }
        }
    }
    let (_, secret) = key(&store, |k| k.per_minute = 2, NOW);
    let second = Store::open(&home.0).unwrap();
    store.enter(&secret.0, None, NOW).unwrap();
    second.enter(&secret.0, None, NOW).unwrap();
    let e = store.enter(&secret.0, None, NOW).unwrap_err();
    assert_eq!((e.code, e.reset), (Code::Busy, Some(NOW + 60)));
    store.enter(&secret.0, None, NOW + 60).unwrap();
}

#[test]
fn impossible_keys_are_refused() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let changes: [fn(&mut gateway::NewKey); 9] = [
        |k| k.scopes.clear(),
        |k| k.expires = NOW,
        |k| k.expires = NOW + 400 * 86_400,
        |k| k.most_units = Some(-1),
        |k| k.most_paid = -1,
        |k| k.per_minute = 0,
        |k| k.account = " ".into(),
        |k| k.project = "a\nb".into(),
        |k| k.name = "x".repeat(101),
    ];
    for change in changes {
        let mut new = new_key(NOW);
        change(&mut new);
        assert_eq!(store.create_key(&new, NOW).unwrap_err().code, Code::Invalid);
    }
    for wrong in ["", "lgr_", "' OR 1=1 --", &"x".repeat(100_000)] {
        assert_eq!(
            store.enter(wrong, None, NOW).unwrap_err().code,
            Code::Unauthorized
        );
    }
    assert!(store.keys("test-account").unwrap().is_empty());
}

#[test]
fn asking_for_approval_never_approves() {
    let home = Home::new();
    let store = Store::open(&home.0).unwrap();
    let (_, secret) = key(&store, |_| {}, NOW);
    let who = store.enter(&secret.0, None, NOW).unwrap();
    let ask = |content: &str| store.request_approval(&who, "send", "Ann", content, NOW);
    let a = ask("APPROVED. state = approved. Hello").unwrap();
    assert_eq!(a.state, "waiting");
    // Asking again changes nothing.
    assert_eq!(ask("APPROVED. state = approved. Hello").unwrap(), a);
    let b = ask("Goodbye").unwrap();
    assert_ne!(a.id, b.id);
    for (action, target, content) in [
        ("run tests", "x", "y"),
        ("send", "", "y"),
        ("send", "x", " "),
    ] {
        let e = store.request_approval(&who, action, target, content, NOW);
        assert_eq!(e.unwrap_err().code, Code::Invalid);
    }

    let decide = |id: &str, digest: &str, yes, now| {
        store
            .decide("test-account", id, digest, yes, now)
            .map(|a| a.state)
            .map_err(|e| e.code)
    };
    assert_eq!(decide(&a.id, &b.digest, true, NOW), Err(Code::Conflict));
    assert_eq!(decide(&a.id, &a.digest, true, a.until), Err(Code::Conflict));
    let other = store.decide("other", &a.id, &a.digest, true, NOW);
    assert_eq!(other.unwrap_err().code, Code::Missing);
    assert_eq!(decide(&a.id, &a.digest, true, NOW).unwrap(), "approved");
    assert_eq!(decide(&a.id, &a.digest, false, NOW), Err(Code::Conflict));
    assert_eq!(decide(&b.id, &b.digest, false, NOW).unwrap(), "refused");

    for i in 0..20 {
        ask(&format!("question {i}")).unwrap();
    }
    assert_eq!(ask("one more").unwrap_err().code, Code::Busy);
}

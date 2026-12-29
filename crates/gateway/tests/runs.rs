mod common;
use common::*;
use gateway::{Code, Funding, Gateway, Limits, Place, Result, Run, Who, runs::KEEP};
use std::{
    sync::{Arc, atomic::Ordering::SeqCst},
    time::Duration,
};

const FREE: Funding = Funding::IncludedOnly;

fn start(g: &Arc<Gateway>, who: &Who, idem: &str, model: &str) -> Result<String> {
    Ok(g.start(who, "test", Some(idem), &ask(model), FREE, NOW)?
        .run)
}

/// Wait until the end was announced
fn finish(g: &Gateway, who: &Who, run: &str) -> Run {
    g.follow(who, run, 0, &mut |_| true).unwrap();
    g.run(who, run).unwrap()
}

#[test]
fn reserve_run_settle_once() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    s.models.gate.store(false, SeqCst);
    let run = start(s.g(), &who, "a", "ann/slow").unwrap();
    assert_eq!(s.billing.state(), (8800, 1200, 0));
    s.models.gate.store(true, SeqCst);
    let r = finish(s.g(), &who, &run);
    assert_eq!(s.billing.state(), (9100, 0, 900));
    assert_eq!(s.log(), ["reserve", "run", "settle"]);
    assert_eq!(
        (r.status.as_str(), r.input_tokens, r.output_tokens, r.units),
        ("completed", 40, 160, 900)
    );
    assert_eq!(r.receipt.as_deref(), Some("rcp_0"));
    assert_eq!(
        s.g().text(&who, &run).unwrap(),
        "Hello world\n\ndata: [DONE]"
    );
    for i in 0..3 {
        assert_eq!(s.g().tick(NOW + i).unwrap(), 0);
    }
    assert_eq!(s.billing.settle_calls.load(SeqCst), 1);

    // The model learns the exact version, and nothing about who asked.
    let call = format!("{:?}", s.models.calls.lock().unwrap()[0]);
    assert!(call.contains("ann/slow@v1"));
    assert!(!call.contains(&who.key) && !call.contains("test-account"));
    // The question is not saved.
    let raw = std::fs::read(s.home.0.join("gateway.db")).unwrap();
    assert!(!raw.windows(15).any(|w| w == b"a test question"));
}

#[test]
fn the_same_request_again_is_the_same_run() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let second = s.second();
    let same: Vec<_> = std::thread::scope(|t| {
        let all: Vec<_> = (0..8)
            .map(|i| {
                let g = if i % 2 == 0 { s.g() } else { &second };
                let who = &who;
                t.spawn(move || start(g, who, "same", "ann/echo").unwrap())
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(same.iter().all(|r| *r == same[0]));
    finish(s.g(), &who, &same[0]);
    assert_eq!(s.models.calls.lock().unwrap().len(), 1);
    // Also when the model is gone by now.
    s.models.list.lock().unwrap().clear();
    assert_eq!(start(s.g(), &who, "same", "ann/echo").unwrap(), same[0]);
    // The same name for something else is a mistake.
    let e = start(s.g(), &who, "same", "bob/echo").unwrap_err();
    assert_eq!(e.code, Code::Conflict);
    let e = s.g().start(
        &who,
        "test",
        Some("same"),
        &ask("ann/echo"),
        Funding::PaidUpTo(1),
        NOW,
    );
    assert_eq!(e.unwrap_err().code, Code::Conflict);
    for bad in ["", "a b", "a\n", &"x".repeat(201)] {
        assert_eq!(
            start(s.g(), &who, bad, "ann/echo").unwrap_err().code,
            Code::Invalid
        );
    }
    assert_eq!(s.billing.state(), (9100, 0, 900));
}

#[test]
fn without_an_allowance_no_model_is_called() {
    let s = Setup::new(1199);
    let who = s.who(|k| k.most_paid = 1000);
    let e = start(s.g(), &who, "a", "ann/echo").unwrap_err();
    assert_eq!((e.code, e.reset), (Code::Limit, Some(NOW + 100)));
    assert!(s.models.calls.lock().unwrap().is_empty() && s.log().is_empty());
    // The name can be used again once there is an allowance.
    s.billing.book.lock().unwrap().left = 1200;
    let run = start(s.g(), &who, "a", "ann/echo").unwrap();
    assert_eq!(finish(s.g(), &who, &run).status, "completed");
    // Paid only when asked for, and up to the limit of the key
    s.billing.book.lock().unwrap().left = 1190;
    let paid = |most| {
        s.g()
            .start(
                &who,
                "test",
                None,
                &ask("ann/echo"),
                Funding::PaidUpTo(most),
                NOW,
            )
            .map_err(|e| e.code)
    };
    assert_eq!(paid(99), Err(Code::Limit));
    assert_eq!(paid(1001), Err(Code::Limit));
    assert_eq!(paid(-1), Err(Code::Invalid));
    assert!(paid(100).is_ok());
}

#[test]
fn two_clients_cannot_spend_the_same_units() {
    let s = Setup::new(100_000);
    let who = s.who(|k| k.most_units = Some(2000));
    let second = s.second();
    let results: Vec<_> = std::thread::scope(|t| {
        let all: Vec<_> = [s.g(), &second]
            .into_iter()
            .enumerate()
            .map(|(i, g)| {
                let who = &who;
                t.spawn(move || start(g, who, &format!("k{i}"), "ann/slow"))
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .flat_map(|r| r.as_ref().err())
            .all(|e| e.code == Code::Limit)
    );
    s.models.gate.store(true, SeqCst);
    let run = results.into_iter().flatten().next().unwrap();
    until("settled", || {
        s.g().run(&who, &run).unwrap().receipt.is_some()
    });
    // 900 of 2000 were used: 1100 are left, too few for 1200.
    assert_eq!(
        start(s.g(), &who, "c", "ann/echo").unwrap_err().code,
        Code::Limit
    );
    // A new secret does not bring a new limit.
    let secret = s
        .g()
        .store
        .rotate_key("test-account", &who.key, NOW)
        .unwrap();
    let who = s.g().store.enter(&secret.0, None, NOW).unwrap();
    assert_eq!(
        start(s.g(), &who, "d", "ann/echo").unwrap_err().code,
        Code::Limit
    );
}

#[test]
fn a_key_revoked_in_between_starts_nothing() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    s.g()
        .store
        .revoke_key("test-account", &who.key, NOW)
        .unwrap();
    assert_eq!(
        start(s.g(), &who, "a", "ann/echo").unwrap_err().code,
        Code::Unauthorized
    );
    assert_eq!(s.billing.state(), (10_000, 0, 0));
}

#[test]
fn leaving_is_not_cancelling() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let run = start(s.g(), &who, "a", "ann/slow").unwrap();
    let mut last = 0;
    s.g()
        .follow(&who, &run, 0, &mut |e| {
            last = e.map_or(last, |e| e.seq);
            last < 2
        })
        .unwrap();
    s.models.gate.store(true, SeqCst);
    // Coming back continues after what was already seen.
    let mut rest = Vec::new();
    s.g()
        .follow(&who, &run, last, &mut |e| {
            rest.extend(e.cloned());
            true
        })
        .unwrap();
    let kinds: Vec<_> = rest.iter().map(|e| (e.seq, e.kind.as_str())).collect();
    assert_eq!(kinds, [(3, "text"), (4, "text"), (5, "end")]);
    assert_eq!(rest[2].data["units"], 900);
}

#[test]
fn cancelling_charges_only_what_was_used() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let run = start(s.g(), &who, "a", "ann/slow").unwrap();
    until("begun", || s.g().text(&who, &run).unwrap() == "Hello ");
    s.g().cancel(&who, &run).unwrap();
    let r = finish(s.g(), &who, &run);
    assert_eq!((r.status.as_str(), r.units), ("cancelled", 200));
    assert_eq!(r.problem().unwrap().code, Code::Cancelled);
    assert_eq!(s.g().cancel(&who, &run).unwrap(), r);
    assert_eq!(s.billing.state(), (9800, 0, 200));

    // From another process
    let run = start(s.g(), &who, "b", "ann/chatty").unwrap();
    until("begun", || !s.g().text(&who, &run).unwrap().is_empty());
    s.second().cancel(&who, &run).unwrap();
    assert_eq!(finish(s.g(), &who, &run).status, "cancelled");
}

#[test]
fn a_run_that_takes_too_long_is_stopped() {
    let s = Setup::with(
        10_000,
        Limits {
            time: Duration::ZERO,
            ..Limits::default()
        },
    );
    let who = s.who(|_| {});
    let run = start(s.g(), &who, "a", "ann/slow").unwrap();
    s.g().tick(NOW).unwrap();
    assert_eq!(finish(s.g(), &who, &run).status, "cancelled");
}

#[test]
fn a_failed_model_costs_nothing() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    for name in ["ann/fails", "ann/panics", "ann/floods"] {
        let run = start(s.g(), &who, name, name).unwrap();
        let r = finish(s.g(), &who, &run);
        assert_eq!((r.status.as_str(), r.units), ("failed", 0), "{name}");
        assert_eq!(r.problem().unwrap().code, Code::Unavailable);
        assert_eq!(s.billing.state(), (10_000, 0, 0));
    }
    // One that claims more than agreed gets only what was reserved.
    let run = start(s.g(), &who, "greedy", "ann/greedy").unwrap();
    assert_eq!(finish(s.g(), &who, &run).units, 1200);
    assert_eq!(s.billing.state(), (8800, 0, 1200));
}

#[test]
fn a_crash_before_settling_charges_once() {
    for trouble in [Trouble::Down, Trouble::LostAnswer] {
        let mut s = Setup::new(10_000);
        let who = s.who(|_| {});
        *s.billing.on_settle.lock().unwrap() = trouble;
        let run = start(s.g(), &who, "a", "ann/echo").unwrap();
        // The answer is complete although the receipt is not there.
        let r = finish(s.g(), &who, &run);
        assert_eq!(
            (r.status.as_str(), r.units, r.receipt),
            ("settling", 900, None)
        );
        assert!(s.g().text(&who, &run).unwrap().starts_with("Hello world"));
        until("tried", || s.billing.settle_calls.load(SeqCst) == 1);
        until("open", || s.g().tick(NOW).unwrap() == 1);

        // The program ends here and starts again.
        s.gateway = None;
        *s.billing.on_settle.lock().unwrap() = Trouble::No;
        let new = s.second();
        assert_eq!(new.tick(NOW + 5).unwrap(), 0);
        assert_eq!(new.tick(NOW + 6).unwrap(), 0);
        let r = new.run(&who, &run).unwrap();
        assert_eq!(
            (r.status.as_str(), r.receipt.as_deref()),
            ("completed", Some("rcp_0"))
        );
        assert_eq!(s.billing.state(), (9100, 0, 900));
        assert_eq!(s.billing.all_receipts(), 1);
        assert_eq!(s.models.calls.lock().unwrap().len(), 1);
        assert_eq!(start(&new, &who, "a", "ann/echo").unwrap(), run);
    }
}

#[test]
fn a_panic_while_settling_leaves_the_run_to_the_next_try() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let run = start(s.g(), &who, "a", "cat/bad-luck").unwrap();
    until("measured", || {
        s.g().run(&who, &run).unwrap().status == "settling"
    });
    // Nobody works on it any more, so the next try begins, and panics again.
    until("tried again", || {
        let again = std::panic::AssertUnwindSafe(|| s.g().tick(NOW));
        std::panic::catch_unwind(again).is_err()
    });
    assert_eq!(s.billing.state(), (8800, 1200, 0));
}

#[test]
fn a_lost_answer_while_reserving_leaves_nothing_reserved() {
    let s = Setup::new(1200);
    let who = s.who(|_| {});
    *s.billing.on_reserve.lock().unwrap() = Trouble::LostAnswer;
    let e = start(s.g(), &who, "a", "ann/echo").unwrap_err();
    assert_eq!(e.code, Code::Unavailable);
    assert_eq!(s.billing.state(), (0, 1200, 0));
    assert_eq!(s.g().tick(NOW).unwrap(), 1);
    *s.billing.on_reserve.lock().unwrap() = Trouble::No;
    assert_eq!(s.g().tick(NOW).unwrap(), 0);
    assert_eq!(s.billing.state(), (1200, 0, 0));
    assert!(s.models.calls.lock().unwrap().is_empty());
    let run = start(s.g(), &who, "a", "ann/echo").unwrap();
    assert_eq!(finish(s.g(), &who, &run).status, "completed");
}

#[test]
fn releasing_is_tried_until_it_works() {
    for trouble in [Trouble::Down, Trouble::LostAnswer] {
        let s = Setup::new(10_000);
        let who = s.who(|_| {});
        *s.billing.on_cancel.lock().unwrap() = trouble;
        let run = start(s.g(), &who, "a", "ann/fails").unwrap();
        assert_eq!(finish(s.g(), &who, &run).status, "settling");
        *s.billing.on_cancel.lock().unwrap() = Trouble::No;
        until("released", || {
            s.g().tick(NOW).unwrap() == 0 && s.billing.state().1 == 0
        });
        assert_eq!(s.g().run(&who, &run).unwrap().status, "failed");
        assert_eq!(s.billing.state(), (10_000, 0, 0));
    }
}

/// The state a killed process leaves behind, written directly
#[test]
fn a_run_of_a_killed_process_is_released_and_a_living_one_is_left_alone() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let living = start(s.g(), &who, "a", "ann/slow").unwrap();
    let second = s.second();
    assert_eq!(second.tick(NOW).unwrap(), 0);
    assert_eq!(s.g().run(&who, &living).unwrap().status, "running");

    for state in ["running", "reserving"] {
        let db = rusqlite::Connection::open(s.home.0.join("gateway.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        let dead = format!("run_dead_{state}");
        gateway::Billing::reserve(
            &*s.billing,
            &gateway::Reserve {
                run: dead.clone(),
                account: who.account.clone(),
                project: who.project.clone(),
                model: "ann/echo@v1".into(),
                units: 1200,
                funding: FREE,
                now: NOW,
            },
        )
        .unwrap();
        db.execute(
            "INSERT INTO runs (id, account, project, key, route, idem, digest, model, choice,
                 input_price, output_price, max_units, max_paid, state, owner, reservation, created)
             SELECT ?1, account, project, key, route, ?1, digest, model, choice, input_price,
                 output_price, max_units, max_paid, ?2, 'gone', ?3, created
             FROM runs WHERE id = ?4",
            rusqlite::params![
                dead,
                state,
                (state == "running").then(|| s
                    .billing
                    .log
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|l| *l == "reserve")
                    .count()
                    .saturating_sub(1)
                    .to_string()),
                living
            ],
        )
        .unwrap();
        assert_eq!(s.billing.state().1, 2400);
        assert_eq!(second.tick(NOW).unwrap(), 0);
        assert_eq!(s.billing.state(), (8800, 1200, 0));
        assert_eq!(finish(&second, &who, &dead).status, "failed");
    }
    s.models.gate.store(true, SeqCst);
    assert_eq!(finish(s.g(), &who, &living).status, "completed");
}

#[test]
fn other_projects_and_accounts_see_nothing() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let run = start(s.g(), &who, "a", "ann/echo").unwrap();
    finish(s.g(), &who, &run);
    let project = s.who(|k| k.project = "two".into());
    let account = s.who(|k| k.account = "other".into());
    for w in [&project, &account] {
        let g = s.g();
        for result in [
            g.run(w, &run).map(|_| ()),
            g.text(w, &run).map(|_| ()),
            g.cancel(w, &run).map(|_| ()),
            g.follow(w, &run, 0, &mut |_| panic!("saw an event")),
        ] {
            assert_eq!(result.unwrap_err().code, Code::Missing);
        }
        // Their names for requests are their own.
        assert_ne!(start(g, w, "a", "ann/echo").unwrap(), run);
    }
}

#[test]
fn one_key_cannot_take_every_place() {
    let limits = Limits {
        per_key: 1,
        all: 2,
        ..Limits::default()
    };
    let s = Setup::with(100_000, limits);
    let (a, b, c) = (s.who(|_| {}), s.who(|_| {}), s.who(|_| {}));
    start(s.g(), &a, "1", "ann/slow").unwrap();
    assert_eq!(
        start(s.g(), &a, "2", "ann/slow").unwrap_err().code,
        Code::Busy
    );
    start(s.g(), &b, "1", "ann/slow").unwrap();
    assert_eq!(
        start(s.g(), &c, "1", "ann/slow").unwrap_err().code,
        Code::Busy
    );
    assert_eq!(s.billing.state().1, 2400);
    s.models.gate.store(true, SeqCst);
}

#[test]
fn a_request_cannot_go_farther_than_its_key() {
    let s = Setup::new(10_000);
    let who = s.who(|k| k.place = Place::ThisComputer);
    let mut chat = ask("ann/echo");
    chat.langrad.place = Some(Place::OtherProvider);
    let e = s
        .g()
        .start(&who, "test", None, &chat, FREE, NOW)
        .unwrap_err();
    assert_eq!(e.code, Code::NoModel);
    assert!(s.g().models(&who).unwrap().is_empty());
}

#[test]
fn old_answers_are_erased_but_their_cost_is_kept() {
    let s = Setup::new(10_000);
    let who = s.who(|_| {});
    let run = start(s.g(), &who, "a", "ann/echo").unwrap();
    let before = finish(s.g(), &who, &run);
    s.g().tick(NOW + KEEP - 1).unwrap();
    assert!(s.g().readable(&who, &run).is_ok());
    s.g().tick(NOW + KEEP + 60).unwrap();
    let e = s.g().follow(&who, &run, 0, &mut |_| true).unwrap_err();
    assert_eq!(e.code, Code::Missing);
    assert_eq!(s.g().run(&who, &run).unwrap(), before);
    let raw = std::fs::read(s.home.0.join("gateway.db")).unwrap();
    assert!(!raw.windows(6).any(|w| w == b"Hello "));
}

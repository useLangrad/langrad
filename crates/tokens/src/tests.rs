use super::*;
use launch::{Desk, Launched, Plan};
use std::{cell::RefCell, time::Duration};

const COIN: &str = "0x3333333333333333333333333333333333333333";
const LATER: &str = "0x5555555555555555555555555555555555555555";
const MAKER: &str = "0x4444444444444444444444444444444444444444";

fn who(n: u8) -> String {
    format!("0x{}", format!("{n:02x}").repeat(20))
}

struct Pretend {
    logs: Vec<Value>,
    widest: u64,
    owner: &'static str,
    papers: &'static str,
    contracts: Vec<String>,
}

fn log(contract: &str, block: u64, topics: Vec<String>, data: String) -> Value {
    json!({"address": contract, "topics": topics, "data": data,
           "blockNumber": format!("0x{block:x}"), "logIndex": "0x0"})
}

fn moved(block: u64, from: &str, to: &str, amount: u128) -> Value {
    let event = topic("Transfer(address,address,uint256)");
    let topics = vec![event, padded(from), padded(to)];
    log(COIN, block, topics, format!("0x{amount:064x}"))
}

fn launched(token: &str, block: u64) -> Value {
    let topics = vec![topic(LAUNCHED), padded(token), padded(MAKER), padded(ZERO)];
    let data = format!("0x{:064x}{:064x}{:064x}", 0, 77, 1);
    log(FACTORY, block, topics, data)
}

impl Node for Pretend {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let word = |a: &str| json!(padded(a));
        let is = |data: &str, f: &str| data.starts_with(&selector(f));
        Ok(match q {
            Ask::Block(_) => json!({"number": "0x1000000"}),
            Ask::Code(a) if *a == COIN || self.contracts.iter().any(|c| c == a) => json!("0x60"),
            Ask::Code(_) => json!("0x"),
            Ask::Slot(..) => json!("0x0"),
            Ask::Read(_, d) if is(d, "owner()") && self.owner.is_empty() => {
                return Err(Refused("reverted".into()).into());
            }
            Ask::Read(_, d) if is(d, "owner()") => word(self.owner),
            Ask::Read(to, d) if is(d, "ownerOf(uint256)") => {
                assert_eq!(*to, POSITIONS);
                assert!(d.ends_with(&format!("{:x}", 77)));
                word(self.papers)
            }
            Ask::Read(_, d) if is(d, "decimals()") => json!(format!("0x{:064x}", 2)),
            Ask::Read(..) => json!(format!("0x{:0<64}", "434f494e")),
            Ask::Logs {
                from,
                to,
                contracts,
                topics,
            } => {
                if to - from >= self.widest {
                    return Err(Refused("too many blocks".into()).into());
                }
                let fits = |l: &&Value| {
                    let block = whole(&l["blockNumber"]).unwrap();
                    (*from..=*to).contains(&block)
                        && l["address"] == json!(contracts.unwrap()[0])
                        && topics.as_array().unwrap().iter().enumerate().all(|(i, t)| {
                            t.is_null() || t.as_array().unwrap().contains(&l["topics"][i])
                        })
                };
                json!(self.logs.iter().filter(fits).collect::<Vec<_>>())
            }
            _ => bail!("not asked in these tests"),
        })
    }
}

fn token() -> Pretend {
    Pretend {
        logs: vec![
            moved(100, ZERO, FACTORY, 10_000),
            moved(100, FACTORY, POOL, 10_000),
            launched(COIN, 100),
            moved(105, POOL, MAKER, 900),
            moved(110, POOL, &who(1), 1_000),
            moved(5000, &who(1), &who(2), 400),
            moved(5001, &who(2), &who(3), 100),
            moved(6000, POOL, &who(4), 700),
            moved(7000, POOL, &who(9), 500),
            moved(8000, MAKER, POOL, 300),
            launched(LATER, 0xf00000),
        ],
        widest: 6_000_000,
        owner: "",
        papers: LOCKER,
        contracts: vec![who(9)],
    }
}

fn broken(r: &Report) -> Vec<&'static str> {
    let all = Rules::default().check(r);
    all.iter().filter(|c| c.broken).map(|c| c.what).collect()
}

#[test]
fn adds_up_a_token() {
    let r = look(&token(), COIN, None).unwrap();
    assert_eq!((r.symbol.as_str(), r.supply.as_str()), ("COIN", "100"));
    assert_eq!((r.transfers, r.holders), (9, 6));
    assert!((r.pool - 72.0).abs() < 1e-9);
    let c = r.creator.clone().unwrap();
    assert_eq!((c.address.as_str(), c.other_launches), (MAKER, 1));
    assert!((c.holds - 6.0).abs() < 1e-9 && (c.sent - 3.0).abs() < 1e-9);
    // One wallet passed tokens on to two others.
    assert_eq!(r.groups.len(), 1);
    assert_eq!(r.groups[0].0, [who(1), who(2), who(3)]);
    assert!((r.groups[0].1 - 10.0).abs() < 1e-9);
    // Only the wallet that bought in the first blocks counts, not the creator.
    assert!((r.early - 6.0).abs() < 1e-9, "{}", r.early);
    assert_eq!(r.top[0].kind, "pool");
    assert_eq!(r.top.iter().filter(|h| h.kind == "contract").count(), 1);
    assert_eq!(r.pool_locked, Some(true));
    let wrong = ["largest holder", "holders", "held by its creator"];
    assert!(wrong.iter().all(|w| broken(&r).contains(w)));
}

/// The newer kind: a contract sells the tokens first.
#[test]
fn a_token_that_is_still_sold_by_the_launchpad() {
    let curve = who(12);
    let mut t = token();
    let topics = vec![SOLD_BY.into(), padded(COIN), padded(&curve), padded(MAKER)];
    t.logs = vec![
        moved(100, ZERO, &curve, 10_000),
        log(SALES, 100, topics, "0x".into()),
        moved(100, &curve, MAKER, 400),
        moved(110, &curve, &who(1), 1_000),
        moved(120, MAKER, &curve, 100),
        launched(LATER, 0xf00000),
    ];
    let r = look(&t, COIN, None).unwrap();
    assert_eq!((r.top[0].kind, r.holders), ("sale", 2));
    assert!((r.pool - 87.0).abs() < 1e-9);
    assert!(r.groups.is_empty(), "the sale joins nobody");
    let c = r.creator.unwrap();
    assert_eq!((c.address.as_str(), c.other_launches), (MAKER, 1));
    assert!((c.holds - 3.0).abs() < 1e-9 && (c.sent - 1.0).abs() < 1e-9);
    assert_eq!(r.pool_locked, None);
    assert_eq!(new_launches(&t, 0x1000000).unwrap().len(), 2);
}

#[test]
fn an_older_block_gives_the_older_picture() {
    let r = look(&token(), COIN, Some(4000)).unwrap();
    assert_eq!((r.holders, r.groups.len()), (2, 0));
    assert_eq!(r.creator.unwrap().sent, 0.0);
    assert!(r.unknown.iter().any(|u| u.contains("as of now")));
    assert!(look(&token(), COIN, Some(u64::MAX)).is_err());
}

#[test]
fn dangers_are_named() {
    let mut t = token();
    t.owner = MAKER;
    t.papers = MAKER;
    t.logs.push(moved(9000, ZERO, MAKER, 50_000));
    let r = look(&t, COIN, None).unwrap();
    let b = broken(&r);
    for what in [
        "contract has an owner",
        "pool can be emptied",
        "tokens made after the start",
        "held by its creator",
        "largest holder",
    ] {
        assert!(b.contains(&what), "{what} is missing in {b:?}");
    }
}

#[test]
fn strange_contracts() {
    let mut t = token();
    // Sends more than it has
    t.logs.push(moved(9000, &who(7), &who(8), 5));
    let r = look(&t, COIN, None).unwrap();
    assert!(r.unknown[0].contains("do not add up"));
    t.logs.retain(|l| l["address"] != json!(FACTORY));
    let r = look(&t, COIN, None).unwrap();
    assert!(r.creator.is_none() && r.pool_locked.is_none());
    assert!(
        !Rules::default()
            .check(&r)
            .iter()
            .any(|c| c.what.contains("pool"))
    );
    t.logs.clear();
    assert!(look(&t, COIN, None).is_err());
    assert!(look(&t, &who(6), None).is_err());
    assert!(look(&t, &"ab".repeat(32), None).is_err());
}

#[test]
fn a_busy_service_is_asked_again() {
    struct Busy(Pretend, RefCell<u32>);
    impl Node for Busy {
        fn ask(&self, q: &Ask) -> Result<Value> {
            *self.1.borrow_mut() += 1;
            anyhow::ensure!(*self.1.borrow() != 3, "asked too often");
            self.0.ask(q)
        }
    }
    let r = look(&Busy(token(), RefCell::default()), COIN, None).unwrap();
    assert_eq!(r.holders, 6);
}

#[test]
fn newest_launches_come_first() {
    let all = new_launches(&token(), 0x1000000).unwrap();
    let expected = [(LATER.to_string(), 0xf00000), (COIN.to_string(), 100)];
    assert_eq!(all, expected);
}

#[test]
fn rules_can_be_changed_and_are_checked() {
    let mut r = Rules::default();
    r.set("largest=8").unwrap();
    r.set("holders = 20").unwrap();
    assert_eq!((r.largest, r.holders), (8.0, 20));
    for wrong in ["largest", "largest=x", "largest=101", "ten=-1", "price=3"] {
        assert!(r.set(wrong).is_err(), "{wrong}");
    }
    let home = std::env::temp_dir().join(format!("langrad-rules-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    assert_eq!(Rules::load(&home).unwrap(), Rules::default());
    r.save(&home).unwrap();
    assert_eq!(Rules::load(&home).unwrap(), r);
    std::fs::remove_dir_all(&home).unwrap();
}

fn plan() -> Plan {
    Plan {
        name: "Night Cat".into(),
        symbol: "NCAT".into(),
        image: b"\x89PNG....".to_vec(),
        creator_tax: 1.5,
        ..Plan::default()
    }
}

type Answer = Result<(u16, Value)>;
/// Path, body and number of one request
type Asked = (String, Option<Value>, Option<String>);

/// Answers in this order, and remembers what was asked
struct Script(RefCell<Vec<Answer>>, RefCell<Vec<Asked>>);

impl Script {
    fn new(mut answers: Vec<Answer>) -> Self {
        answers.reverse();
        Self(RefCell::new(answers), RefCell::default())
    }
}

impl Desk for Script {
    fn ask(&self, path: &str, body: Option<&Value>, once: Option<&str>) -> Result<(u16, Value)> {
        let asked = (path.to_string(), body.cloned(), once.map(str::to_string));
        self.1.borrow_mut().push(asked);
        self.0.borrow_mut().pop().unwrap()
    }
}

#[test]
fn a_launch_survives_a_broken_connection_and_happens_once() {
    let desk = Script::new(vec![
        Err(anyhow::anyhow!("broken")),
        Ok((
            202,
            json!({"id": "lch_1", "status": "queued", "poll_after_ms": 1}),
        )),
        Ok((200, json!({"status": "submitted"}))),
        Err(anyhow::anyhow!("broken")),
        Ok((
            200,
            json!({"status": "confirmed", "token": COIN, "tx_hash": "0xabc"}),
        )),
    ]);
    let mut said = Vec::new();
    let done = launch::launch(&desk, &plan(), "1", Duration::from_secs(5), |s| {
        said.push(s.to_string())
    });
    let expected = Launched {
        id: "lch_1".into(),
        token: COIN.into(),
        transaction: "0xabc".into(),
    };
    assert_eq!(done.unwrap(), expected);
    assert_eq!(said, ["submitted", "confirmed"]);
    let asked = desk.1.borrow();
    assert!(
        asked[0].2.is_some() && asked[0].2 == asked[1].2,
        "the same number both times"
    );
    assert_eq!(asked[0].1.as_ref().unwrap()["creator_tax_bps"], 150);
}

#[test]
fn a_launch_that_ended_differs_from_one_still_open() {
    let ends = |last: Value, most| {
        let begun = json!({"id": "lch_1", "poll_after_ms": 1});
        let desk = Script::new(vec![Ok((202, begun)), Ok((200, last))]);
        launch::launch(&desk, &plan(), "1", most, |_| {}).unwrap_err()
    };
    let long = Duration::from_secs(5);
    assert!(ends(json!({"status": "failed"}), long).is::<launch::Decided>());
    assert!(ends(json!({"status": "expired"}), long).is::<launch::Decided>());
    assert!(!ends(json!({"status": "queued"}), Duration::ZERO).is::<launch::Decided>());
}

#[test]
fn a_rehearsal_launches_nothing() {
    let desk = Script::new(vec![Ok((200, json!({})))]);
    launch::rehearse(&desk, &plan()).unwrap();
    assert_eq!(desk.1.borrow()[0].0, "/launches/preview");
    let no = json!({"error": {"code": "name_blocked", "message": "no", "retry_after": 5}});
    let desk = Script::new(vec![Ok((422, no))]);
    let e = launch::rehearse(&desk, &plan()).unwrap_err().to_string();
    assert!(e.contains("name_blocked") && e.contains("5 seconds"));
}

#[test]
fn wrong_plans_and_keys_are_refused_here() {
    let wrong = |change: fn(&mut Plan)| {
        let mut p = plan();
        change(&mut p);
        assert!(p.check().is_err(), "{p:?}");
    };
    wrong(|p| p.name = "Two  spaces".into());
    wrong(|p| p.name = "x".repeat(33));
    wrong(|p| p.symbol = "lower".into());
    wrong(|p| p.symbol = "ELEVENCHARS".into());
    wrong(|p| p.image = b"GIF89a".to_vec());
    wrong(|p| p.creator_tax = 11.0);
    assert!(launch::Pons::new(&"ab".repeat(32)).is_err());
    assert!(launch::Pons::new("pons_live_x\nHost: y").is_err());
    assert!(launch::Pons::new("pons_live_x").is_ok());
}

/// Reads a real, new token. Compares our sum with what the contract says.
#[test]
#[ignore = "uses the internet"]
fn a_real_token_adds_up() {
    use chain::node::{Network, Service};
    let node = Service::new(Network::Main.service()).unwrap();
    let new = new_launches(&node, 1_000_000).unwrap();
    println!("{} launches", new.len());
    for (token, _) in new.iter().skip(new.len() / 2).step_by(new.len() / 8 + 1) {
        let r = look(&node, token, None).unwrap();
        println!(
            "{} {} holders {} transfers {} pool {:.1}% early {:.1}% locked {:?} creator {:?}\n   broken {:?} unknown {:?}",
            r.symbol,
            token,
            r.holders,
            r.transfers,
            r.pool,
            r.early,
            r.pool_locked,
            r.creator,
            broken(&r),
            r.unknown
        );
        for h in r.top.iter().take(3) {
            let data = format!(
                "{}{}",
                selector("balanceOf(address)"),
                &padded(&h.address)[2..]
            );
            let now = number(&read(&node, token, &data).unwrap().unwrap()).unwrap();
            let all = number(
                &read(&node, token, &selector("totalSupply()"))
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            let share = now as f64 / all as f64 * 100.0;
            println!(
                "   {} {:.3}% here, {share:.3}% in the contract ({})",
                h.address, h.share, h.kind
            );
            assert!((share - h.share).abs() < 0.5, "traded in between, or wrong");
        }
    }
}

// The judge: limits learned from the user's own calls

use crate::judge::{self, Call};

fn measured(largest: f64, holders: usize) -> Measured {
    Measured {
        largest,
        ten: 20.0,
        group: 0.0,
        early: 0.0,
        holders,
        creator: Some(1.0),
        launches: Some(0),
        danger: false,
    }
}

fn call(n: usize, keep: bool, m: Measured) -> Call {
    Call {
        token: format!("0x{n:040x}"),
        symbol: format!("T{n}"),
        block: 1,
        keep,
        measured: m,
    }
}

/// A user who keeps up to 12% for the largest holder and wants 40 holders
fn twelve_calls() -> Vec<Call> {
    let seen = [
        (3.0, 300),
        (7.0, 150),
        (9.5, 120),
        (11.0, 45),
        (6.0, 60),
        (8.0, 200),
        (13.0, 300),
        (15.0, 150),
        (20.0, 500),
        (4.0, 30),
        (6.0, 20),
        (14.0, 35),
    ];
    seen.iter()
        .enumerate()
        .map(|(n, &(largest, holders))| {
            call(
                n,
                largest <= 12.0 && holders >= 40,
                measured(largest, holders),
            )
        })
        .collect()
}

#[test]
fn limits_are_learned_from_calls_and_tried_on_unseen_ones() {
    let calls = twelve_calls();
    let l = judge::learn(&Rules::default(), &calls).unwrap();
    assert_eq!((l.calls, l.kept, l.passed, l.set_aside), (12, 6, 6, 0));
    assert_eq!(l.old_right, 7, "the starting limits pass on 5 kept tokens");
    assert!(l.better && l.new_right > l.old_right, "{l:?}");
    assert_eq!(l.fits, 12);
    assert!(l.differs.is_empty());
    let changed: Vec<_> = l.changes.iter().map(|c| c.rule).collect();
    assert_eq!(changed, ["largest", "holders"], "other limits stay");
    assert!(
        (11.0..13.0).contains(&l.after.largest),
        "{}",
        l.after.largest
    );
    assert!((31..=45).contains(&l.after.holders), "{}", l.after.holders);
    assert_eq!(l.after.ten, Rules::default().ten);
}

#[test]
fn too_few_calls_or_limits_that_already_fit_change_nothing() {
    let calls = twelve_calls();
    let e = judge::learn(&Rules::default(), &calls[..7]).unwrap_err();
    assert!(e.to_string().contains("It takes 8 calls"), "{e}");
    let only_kept: Vec<_> = calls.iter().filter(|c| c.keep).cloned().collect();
    assert!(judge::learn(&Rules::default(), &only_kept).is_err());

    let mut mine = Rules::default();
    mine.set("largest=12").unwrap();
    mine.set("holders=40").unwrap();
    let l = judge::learn(&mine, &calls).unwrap();
    assert_eq!(l.old_right, 12);
    assert!(!l.better && l.changes.is_empty(), "{l:?}");
    let home = std::env::temp_dir().join(format!("langrad-judge-no-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    assert!(judge::keep(&home, &l).is_err());
    assert!(!home.join("token-rules.json").exists());
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_pass_that_a_danger_explains_moves_no_limit() {
    let mut calls = twelve_calls();
    for n in 0..4 {
        let mut m = measured(2.0, 400);
        m.danger = true;
        calls.push(call(100 + n, false, m));
    }
    let l = judge::learn(&Rules::default(), &calls).unwrap();
    assert_eq!((l.calls, l.set_aside), (12, 4));
    assert_eq!(l.fits, 12);
}

#[test]
fn a_kept_token_that_breaks_two_limits_is_reached() {
    let mut calls = vec![];
    for n in 0..5 {
        calls.push(call(n, true, measured(9.0 + n as f64 / 10.0, 50 + n)));
        calls.push(call(10 + n, false, measured(16.0, 20 + n)));
    }
    let l = judge::learn(&Rules::default(), &calls).unwrap();
    assert_eq!((l.old_right, l.fits), (5, 10), "{l:?}");
    assert!(l.better);
}

#[test]
fn calls_are_kept_replaced_forgotten_and_a_lesson_can_be_undone() {
    let home = std::env::temp_dir().join(format!("langrad-judge-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    assert!(judge::calls(&home).unwrap().is_empty());
    for c in twelve_calls() {
        judge::record(&home, &c).unwrap();
    }
    let mut again = twelve_calls()[0].clone();
    again.keep = false;
    judge::record(&home, &again).unwrap();
    let all = judge::calls(&home).unwrap();
    assert_eq!(all.len(), 12);
    assert_eq!(all.last(), Some(&again), "the later call counts");
    assert!(judge::forget(&home, &again.token.to_uppercase().replace("0X", "0x")).unwrap());
    assert!(!judge::forget(&home, &again.token).unwrap());
    assert_eq!(judge::calls(&home).unwrap().len(), 11);

    assert!(judge::undo(&home).is_err());
    let mut mine = Rules::default();
    mine.set("ten=30").unwrap();
    mine.save(&home).unwrap();
    let l = judge::learn(&mine, &twelve_calls()).unwrap();
    judge::keep(&home, &l).unwrap();
    assert_eq!(Rules::load(&home).unwrap(), l.after);
    assert_eq!(judge::undo(&home).unwrap(), mine);
    assert_eq!(Rules::load(&home).unwrap(), mine);
    assert!(judge::undo(&home).is_err(), "only one step back");
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn the_token_seen_last_needs_no_second_reading() {
    let home = std::env::temp_dir().join(format!("langrad-seen-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    assert!(judge::last_seen(&home, None).is_none());
    let r = look(&token(), COIN, None).unwrap();
    judge::saw(&home, &r).unwrap();
    let seen = judge::last_seen(&home, None).unwrap();
    assert_eq!(seen.measured, Measured::of(&r));
    assert!(judge::last_seen(&home, Some(&COIN.to_uppercase().replace("0X", "0x"))).is_some());
    assert!(judge::last_seen(&home, Some(&who(77))).is_none());
    assert_eq!(
        judge::says_pass(&Rules::default(), &seen.measured),
        !Rules::default().broken(&seen.measured).is_empty()
    );
    std::fs::remove_dir_all(&home).unwrap();
}

/// Numbers that look random and are the same on every run
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn token(&mut self) -> Measured {
        // Most numbers are small and a few are large, as with real tokens
        let mut low = |most: f64| self.next() * self.next() * most;
        let largest = 1.0 + low(19.0);
        Measured {
            largest,
            ten: largest + low(40.0),
            group: low(20.0),
            early: low(40.0),
            creator: Some(low(8.0)),
            launches: Some(low(6.0) as usize),
            holders: 20 + (self.next() * 580.0) as usize,
            danger: false,
        }
    }
}

/// The trial of docs/evidence/2026-12-31-token-judge.md. Pretended users with
/// limits of their own make calls on pretended tokens; the limits learned from
/// the calls are then compared with theirs on 400 tokens nobody called.
/// `cargo test -p tokens pretended_users -- --nocapture` prints the table.
#[test]
fn pretended_users_are_matched_better_after_their_calls() {
    let users = 20;
    let start = Rules::default();
    println!("careless  calls  kept  starting limits  learned limits  offered to  worse off");
    for careless in [0.0, 0.1] {
        for many in [12, 24, 48] {
            let (mut before, mut after, mut offered, mut kept, mut worse) = (0, 0, 0, 0, 0);
            for user in 0..users {
                let mut dice = Dice(1000 + user);
                let theirs = Rules {
                    largest: 6.0 + dice.next() * 8.0,
                    ten: 25.0 + dice.next() * 20.0,
                    early: 15.0 + dice.next() * 20.0,
                    holders: 30 + (dice.next() * 100.0) as usize,
                    ..Rules::default()
                };
                let calls: Vec<Call> = (0..many)
                    .map(|n| {
                        let m = dice.token();
                        let slip = dice.next() < careless;
                        call(n, judge::says_pass(&theirs, &m) == slip, m)
                    })
                    .collect();
                let new: Vec<Measured> = (0..400).map(|_| dice.token()).collect();
                let agree = |r: &Rules| {
                    new.iter()
                        .filter(|m| judge::says_pass(r, m) == judge::says_pass(&theirs, m))
                        .count()
                };
                before += agree(&start);
                kept += new.iter().filter(|m| !judge::says_pass(&theirs, m)).count();
                // What the user would have after the lesson: the learned
                // limits if they were offered, else the starting ones.
                let used = match judge::learn(&start, &calls) {
                    Ok(l) if l.better => {
                        offered += 1;
                        l.after
                    }
                    _ => start.clone(),
                };
                after += agree(&used);
                worse += usize::from(agree(&used) < agree(&start));
            }
            let percent = |n: usize| n as f64 / (users as f64 * 4.0);
            println!(
                "{:>7.0}%  {many:>5}  {:>3.0}%  {:>14.1}%  {:>13.1}%  {offered:>6} of {users}  {worse:>9}",
                careless * 100.0,
                percent(kept),
                percent(before),
                percent(after)
            );
            if many >= 24 {
                assert!(after > before, "{careless} {many}: {after} <= {before}");
            }
        }
    }
}

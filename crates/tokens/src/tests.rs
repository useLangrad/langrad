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

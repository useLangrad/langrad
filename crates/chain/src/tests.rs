use super::*;
use std::{cell::RefCell, path::PathBuf};

const ME: &str = "0x1111111111111111111111111111111111111111";
const FRIEND: &str = "0x2222222222222222222222222222222222222222";
const COIN: &str = "0x3333333333333333333333333333333333333333";

/// A small chain in memory
struct Pretend {
    chain: u64,
    latest: u64,
    last_final: u64,
    logs: Vec<Value>,
    balance: u128,
    sent: u64,
    code: String,
    /// Refuse to look at more blocks at once
    widest: u64,
    asked: RefCell<Vec<String>>,
}

impl Node for Pretend {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let (method, params) = q.question();
        self.asked.borrow_mut().push(method.into());
        Ok(match q {
            Ask::ChainNumber => json!(format!("0x{:x}", self.chain)),
            Ask::Block(tag) => {
                let n = if *tag == "latest" {
                    self.latest
                } else {
                    self.last_final
                };
                json!({"number": format!("0x{n:x}")})
            }
            Ask::Balance(_) => json!(format!("0x{:x}", self.balance)),
            Ask::Sent(_) => json!(format!("0x{:x}", self.sent)),
            Ask::Code(_) => json!(self.code),
            Ask::Slot(..) => json!("0x0"),
            Ask::Read(_, data) if **data == topic("decimals()")[..10] => json!("0x6"),
            Ask::Read(..) | Ask::ReadAt(..) => json!(format!("0x{:0<64}", "55534443")), // USDC
            Ask::Logs {
                from,
                to,
                contracts,
                ..
            } => {
                if to - from >= self.widest {
                    return Err(Refused("too many blocks".into()).into());
                }
                let topics = &params[0]["topics"];
                let fits = |l: &&Value| {
                    let block = whole(&l["blockNumber"]).unwrap();
                    (*from..=*to).contains(&block)
                        && contracts.is_none_or(|c| c.iter().any(|c| l["address"] == json!(c)))
                        && topics.as_array().unwrap().iter().enumerate().all(|(i, t)| {
                            t.is_null() || t.as_array().unwrap().contains(&l["topics"][i])
                        })
                };
                json!(self.logs.iter().filter(fits).collect::<Vec<_>>())
            }
        })
    }
}

fn log(event: &str, a: &str, b: &str, amount: u128, block: u64, tx: u8, index: u64) -> Value {
    json!({"address": COIN, "topics": [topic(event), padded(a), padded(b)],
           "data": format!("0x{amount:064x}"), "blockNumber": format!("0x{block:x}"),
           "logIndex": format!("0x{index:x}"), "transactionHash": format!("0x{}", format!("{tx:02x}").repeat(32))})
}

fn transfer(a: &str, b: &str, amount: u128, block: u64, tx: u8, index: u64) -> Value {
    log(
        "Transfer(address,address,uint256)",
        a,
        b,
        amount,
        block,
        tx,
        index,
    )
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup(name: &str) -> (Folder, Watch, Pretend) {
    let home = std::env::temp_dir().join(format!("langrad-chain-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let mut watch = Watch::open(&home).unwrap();
    watch.add(Network::Main, ME, "mine", "1").unwrap();
    let node = Pretend {
        chain: 4663,
        latest: 1000,
        last_final: 900,
        logs: vec![],
        balance: 5 * 10u128.pow(18),
        sent: 3,
        code: "0x".into(),
        widest: u64::MAX,
        asked: RefCell::default(),
    };
    assert_eq!(watch.check(Network::Main, &node).unwrap().told, []);
    (Folder(home), watch, node)
}

fn kinds(c: &Checked) -> Vec<&str> {
    c.told.iter().map(|e| e.kind.as_str()).collect()
}

#[test]
fn a_transfer_is_told_once() {
    let (_home, mut watch, mut node) = setup("once");
    node.logs = vec![
        transfer(FRIEND, ME, 1_500_000, 1010, 1, 0),
        transfer(FRIEND, COIN, 9, 1010, 1, 1), // not ours
        transfer(FRIEND, ME, 7, 990, 2, 0),    // from before we watched
    ];
    node.latest = 1020;
    let first = watch.check(Network::Main, &node).unwrap();
    assert_eq!(kinds(&first), ["received"]);
    let e = &first.told[0];
    assert_eq!((&*e.amount, &*e.symbol, &*e.state), ("1.5", "USDC", "new"));
    assert_eq!(e.other, pretty(FRIEND));
    for (latest, last_final) in [(1020, 900), (1500, 1009), (2000, 1400), (9000, 8000)] {
        (node.latest, node.last_final) = (latest, last_final);
        assert_eq!(watch.check(Network::Main, &node).unwrap().told, []);
    }
    let all = watch.events(true, 10).unwrap();
    assert_eq!((all.len(), &*all[0].state), (1, "final"));
}

#[test]
fn a_transfer_that_did_not_last_is_taken_back() {
    let (_home, mut watch, mut node) = setup("reversed");
    node.logs = vec![transfer(FRIEND, ME, 1_000_000, 1010, 1, 0)];
    node.latest = 1020;
    assert_eq!(
        kinds(&watch.check(Network::Main, &node).unwrap()),
        ["received"]
    );
    // Gone from the newest blocks, but nothing is final yet.
    let was = std::mem::take(&mut node.logs);
    node.latest = 1030;
    assert_eq!(watch.check(Network::Main, &node).unwrap().told, []);
    (node.latest, node.last_final) = (1200, 1100);
    let c = watch.check(Network::Main, &node).unwrap();
    assert_eq!((c.told.len(), &*c.told[0].state), (1, "reversed"));
    assert_eq!(watch.check(Network::Main, &node).unwrap().told, []);
    // Sent again much later: that is news.
    node.logs = was;
    node.logs[0]["blockNumber"] = json!("0x4b1"); // 1201
    node.latest = 1300;
    assert_eq!(
        kinds(&watch.check(Network::Main, &node).unwrap()),
        ["received"]
    );
    assert_eq!(watch.events(true, 10).unwrap().len(), 2);
}

#[test]
fn a_transaction_that_moved_to_another_block_is_the_same_one() {
    let (_home, mut watch, mut node) = setup("moved");
    node.logs = vec![transfer(ME, FRIEND, 1_000_000, 1010, 1, 0)];
    node.latest = 1020;
    assert_eq!(kinds(&watch.check(Network::Main, &node).unwrap()), ["sent"]);
    node.logs = vec![transfer(ME, FRIEND, 1_000_000, 1018, 1, 5)];
    for (latest, last_final) in [(1020, 900), (1100, 1012), (1200, 1100)] {
        (node.latest, node.last_final) = (latest, last_final);
        assert_eq!(watch.check(Network::Main, &node).unwrap().told, []);
    }
    let all = watch.events(true, 10).unwrap();
    assert_eq!(
        (all.len(), all[0].block, &*all[0].state),
        (1, 1018, "final")
    );
}

#[test]
fn nothing_is_missed_after_a_long_pause_or_a_refusal() {
    let (_home, mut watch, mut node) = setup("pause");
    node.widest = 700;
    node.latest = 6000;
    node.last_final = 5900;
    node.logs = (0..50)
        .map(|i| {
            transfer(
                FRIEND,
                ME,
                1_000_000 + u128::from(i),
                1001 + 99 * i,
                i as u8,
                0,
            )
        })
        .collect();
    assert_eq!(watch.check(Network::Main, &node).unwrap().told.len(), 50);
    node.widest = 1;
    node.latest = 7000;
    assert!(watch.check(Network::Main, &node).is_err());
    node.widest = 700;
    node.logs.push(transfer(FRIEND, ME, 5, 6500, 99, 0));
    assert_eq!(watch.check(Network::Main, &node).unwrap().told.len(), 1);
}

#[test]
fn limits_and_known_tricks() {
    let (_home, mut watch, mut node) = setup("limits");
    watch.limit(1, COIN, "100").unwrap();
    let approve = "Approval(address,address,uint256)";
    let mut everything = log(approve, ME, COIN, 0, 1012, 6, 0);
    everything["data"] = json!(format!("0x{}", "f".repeat(64)));
    node.logs = vec![
        transfer(ME, FRIEND, 99_999_999, 1010, 1, 0),
        transfer(ME, FRIEND, 100_000_000, 1010, 2, 1),
        transfer(ME, FRIEND, 0, 1010, 3, 2), // made by a stranger
        log(approve, ME, FRIEND, 5_000_000, 1011, 4, 0),
        log(approve, ME, FRIEND, 4_000_000, 1011, 5, 1), // the same one again
        everything,
        log(approve, ME, FRIEND, 0, 1013, 7, 0), // permission ended
    ];
    node.latest = 1020;
    let c = watch.check(Network::Main, &node).unwrap();
    assert_eq!(kinds(&c), ["sent", "may spend", "may spend"]);
    assert_eq!((&*c.told[0].amount, &*c.told[1].amount), ("100", "5"));
    assert_eq!(
        (&*c.told[2].amount, &*c.told[2].risk),
        ("all", "can take everything")
    );
    assert_eq!(watch.events(true, 99).unwrap().len(), 7);
    assert_eq!(watch.events(false, 99).unwrap().len(), 3);
}

#[test]
fn a_strange_log_does_not_stop_the_check() {
    let (_home, mut watch, mut node) = setup("strange");
    let mut long = log(
        "ApprovalForAll(address,address,bool)",
        ME,
        FRIEND,
        1,
        1010,
        1,
        0,
    );
    long["data"] = json!(format!("0x{}", "1".repeat(900)));
    let mut empty = transfer(FRIEND, ME, 0, 1010, 2, 1);
    empty["data"] = json!("0x");
    node.logs = vec![long, empty, transfer(ME, ME, 3_000_000, 1010, 3, 2)];
    node.latest = 1020;
    let c = watch.check(Network::Main, &node).unwrap();
    assert_eq!(kinds(&c), ["may spend all", "sent", "received"]);
}

#[test]
fn eth_code_and_transactions() {
    let (_home, mut watch, mut node) = setup("states");
    let eth = 10u128.pow(18);
    // Many small steps add up until they reach the limit.
    for (balance, told) in [
        (5 * eth - eth / 2, 0),
        (4 * eth, 1),
        (4 * eth, 0),
        (6 * eth, 1),
    ] {
        node.balance = balance;
        node.latest += 1;
        let c = watch.check(Network::Main, &node).unwrap();
        assert_eq!(c.told.len(), told, "{balance}");
    }
    assert_eq!(watch.events(true, 1).unwrap()[0].amount, "+2");
    node.latest += 1;
    node.sent = 5;
    node.code = "0xef0100".into();
    let c = watch.check(Network::Main, &node).unwrap();
    assert_eq!(kinds(&c), ["outgoing", "code"]);
    assert_eq!(
        (&*c.told[0].amount, &*c.told[1].risk),
        ("2", "wallet has code")
    );
    assert!(watch.list().unwrap()[0].is_contract);

    // From now on its own events count too.
    let mut upgrade = log("Upgraded(address)", FRIEND, ME, 0, 1010, 1, 0);
    upgrade["address"] = json!(ME);
    upgrade["topics"] = json!([topic("Upgraded(address)"), padded(FRIEND)]);
    node.logs = vec![upgrade];
    node.latest = 1020;
    let c = watch.check(Network::Main, &node).unwrap();
    assert_eq!(
        (kinds(&c), &*c.told[0].other),
        (vec!["new code"], &*pretty(FRIEND))
    );
}

#[test]
fn the_wrong_chain_is_refused() {
    let (_home, mut watch, mut node) = setup("wrong");
    node.chain = 1;
    assert!(watch.check(Network::Main, &node).is_err());
}

#[test]
fn the_list_is_private_and_never_takes_a_key() {
    let (home, watch, node) = setup("list");
    assert!(watch.add(Network::Main, ME, "again", "1").is_err());
    assert!(
        watch
            .add(Network::Main, &"ab".repeat(32), "key", "1")
            .is_err()
    );
    assert!(watch.add(Network::Main, FRIEND, "", "1").is_err());
    watch.add(Network::Test, ME, "test", "0.5").unwrap();
    assert_eq!(watch.networks().unwrap().len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.0.join("watch.db"))
            .unwrap()
            .permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
    #[cfg(not(unix))]
    let _ = home;
    assert!(watch.set_service(Network::Main, Some("http://x")).is_err());
    watch.set_service(Network::Main, Some("https://x")).unwrap();
    assert_eq!(watch.service(Network::Main).unwrap(), "https://x");
    watch.set_service(Network::Main, None).unwrap();
    assert_eq!(
        watch.service(Network::Main).unwrap(),
        Network::Main.service()
    );
    watch.remove(1).unwrap();
    assert!(watch.remove(1).is_err());
    assert!(node.asked.borrow().iter().all(|m| !m.contains("send")));
}

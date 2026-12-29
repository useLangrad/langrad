use super::*;
use chain::value::padded;
use serde_json::json;
use std::cell::RefCell;

const AT: &str = "0x00000000000000000000000000000000000000aa";
// As long as real ones: they do not fit into 128 bits.
const ANN: &str = "0xfa00000000000000000000000000000000000001";
const BOB: &str = "0xb000000000000000000000000000000000000002";

type Known = (String, Vec<(String, bool)>);

/// Behaves like the contract, for the parts that are read here
#[derive(Default)]
struct Pretend {
    code: String,
    /// creator and versions with whether they are revoked
    agents: RefCell<Vec<Known>>,
}

impl Node for Pretend {
    fn ask(&self, q: &Ask) -> Result<Value> {
        let (to, data) = match q {
            Ask::Code(_) => return Ok(json!(self.code)),
            Ask::Read(to, data) => (to, data),
            _ => panic!("asked for something else"),
        };
        assert_eq!(*to, AT);
        let arg = |i: usize| data[10 + 64 * i..10 + 64 * (i + 1)].to_string();
        let n = |i: usize| whole(&arg(i)).unwrap() as usize;
        let agents = self.agents.borrow();
        let agent = |i: usize| i.checked_sub(1).and_then(|i| agents.get(i));
        let zero = "0".repeat(64);
        let is = |f: &str| data.starts_with(&topic(f)[..10]);
        let words = if is("agentCount()") {
            vec![format!("{:064x}", agents.len())]
        } else if is("agents(uint256)") {
            match agent(n(0)) {
                Some((who, v)) => {
                    let who = padded(who)[2..].to_string();
                    vec![who.clone(), who, zero, format!("{:064x}", v.len())]
                }
                None => vec![zero; 4],
            }
        } else if is("versions(uint256,uint256)") {
            match agent(n(0)).and_then(|a| a.1.get(n(1).wrapping_sub(1))) {
                Some((f, r)) => vec![f[2..].to_string(), format!("{:064x}", u8::from(*r))],
                None => vec![zero; 2],
            }
        } else if is("versionOf(uint256,bytes32)") {
            let place = agent(n(0))
                .and_then(|a| a.1.iter().position(|(f, _)| f[2..] == arg(1)))
                .map_or(0, |p| p + 1);
            vec![format!("{place:064x}")]
        } else {
            panic!("unknown function {data}")
        };
        Ok(json!(format!("0x{}", words.concat())))
    }
}

fn mark(n: u8) -> String {
    fingerprint("m", &format!("{n:064x}")).unwrap()
}

#[test]
fn a_fingerprint_fits_one_file_and_one_model() {
    let one = mark(1);
    assert_eq!(one.len(), 66);
    assert_eq!(one, mark(1));
    assert_ne!(one, mark(2));
    assert_ne!(one, fingerprint("n", &format!("{:064x}", 1)).unwrap());
    let a = "AB".repeat(32);
    assert_eq!(
        fingerprint("m", &a).unwrap(),
        fingerprint("m", &a.to_lowercase()).unwrap()
    );
    assert!(fingerprint("m", "short").is_err());
    assert!(fingerprint("m\nx", &a).is_err());
    // Must never change: what was registered would no longer be found.
    assert_eq!(fingerprint("qwen3-1.7b", &"0".repeat(64)).unwrap(), FIXED);
}

const FIXED: &str = "0x5597e6d80519ab752cca6c21d2f53d48f14c0492948480701b7fdfda626ffd65";

#[test]
fn entries_are_what_the_contract_expects() {
    // Compared with the output of Foundry's `cast calldata`
    let fingerprint = format!("0x{}", "ab".repeat(32));
    let f = "ab".repeat(32);
    assert_eq!(
        Entry::Register {
            fingerprint: fingerprint.clone()
        }
        .data(),
        format!("0xe1fa8e84{f}")
    );
    assert_eq!(
        Entry::AddVersion { id: 7, fingerprint }.data(),
        format!("0x8f89890d{:064x}{f}", 7)
    );
    assert_eq!(
        Entry::Revoke {
            id: 7,
            version: 300
        }
        .data(),
        format!("0xb7da0aa2{:064x}{:064x}", 7, 300)
    );
}

#[test]
fn another_contract_is_refused() {
    let p = Pretend {
        code: "0x6000".into(),
        ..Default::default()
    };
    let e = Contract::open(&p, AT).err().unwrap().to_string();
    assert!(e.contains("no registry of workers"), "{e}");
    // A private key is refused before anything is asked.
    let e = Contract::open(&p, &format!("0x{}", "1".repeat(64)));
    assert!(e.err().unwrap().to_string().contains("private key"));
}

#[test]
fn reading_finds_what_is_there() {
    let p = Pretend::default();
    p.agents.borrow_mut().extend([
        (BOB.into(), vec![(mark(1), false)]),
        (ANN.into(), vec![(mark(1), true), (mark(2), false)]),
    ]);
    let c = Contract {
        node: &p,
        address: AT.into(),
    };
    assert_eq!(c.count().unwrap(), 2);
    let a = c.agent(2).unwrap().unwrap();
    assert_eq!((a.creator.as_str(), a.versions), (ANN, 2));
    assert_eq!(c.agent(3).unwrap(), None);
    assert_eq!(c.agent(0).unwrap(), None);
    assert!(c.find(2, &mark(1)).unwrap().unwrap().revoked);
    let v = c.find(2, &mark(2)).unwrap().unwrap();
    assert_eq!((v.number, v.revoked), (2, false));
    assert_eq!(c.find(1, &mark(2)).unwrap(), None);
    assert_eq!(c.version(2, 3).unwrap(), None);
    // Someone else who registers the same fingerprint is not mistaken for Ann.
    assert_eq!(c.registered(0, ANN, &mark(1)).unwrap(), Some(2));
    assert_eq!(c.registered(0, BOB, &mark(1)).unwrap(), Some(1));
    assert_eq!(c.registered(2, ANN, &mark(1)).unwrap(), None);
    assert_eq!(c.registered(0, ANN, &mark(2)).unwrap(), None);
}

#[test]
fn unusable_answers_are_errors() {
    struct Says(Value);
    impl Node for Says {
        fn ask(&self, _: &Ask) -> Result<Value> {
            Ok(self.0.clone())
        }
    }
    for bad in [
        json!(null),
        json!("0x"),
        json!("0x12"),
        json!("z".repeat(66)),
    ] {
        let node = Says(bad);
        let c = Contract {
            node: &node,
            address: AT.into(),
        };
        assert!(c.count().is_err());
    }
    let node = Says(json!(format!("0x{}", "f".repeat(64))));
    let c = Contract {
        node: &node,
        address: AT.into(),
    };
    assert!(c.count().is_err());
}

#[test]
fn notes_come_back() {
    let home = std::env::temp_dir().join(format!("registry-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    let mut n = Notes::load(&home).unwrap();
    assert_eq!(n, Notes::default());
    n.contract = Some(AT.into());
    n.workers.insert("dev".into(), 3);
    n.sent.insert("new".into(), (3, ANN.into()));
    n.save(&home).unwrap();
    assert_eq!(Notes::load(&home).unwrap(), n);
    fs::write(home.join("registry.json"), "{").unwrap();
    assert!(Notes::load(&home).is_err());
    fs::remove_dir_all(&home).unwrap();
}

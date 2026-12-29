//! Paired devices, for the window: make a code, answer the browsers that ask,
//! and take access away. Also decides what a paired device may ask for.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::Path;
use sync::{Devices, Need, Scope};

/// Only for the window on this computer. Must never be reached from a device:
/// [`may`] refuses every name used here.
pub fn command(home: &Path, name: &str, v: &Value, now: i64) -> Result<Value> {
    let text = |k: &str| v[k].as_str().with_context(|| format!("{k} is missing"));
    let devices = Devices::open(home)?;
    Ok(match name {
        "devices" => json!(devices.list(now)?),
        "devices-code" => json!(devices.start_code(now)?),
        "devices-code-now" => json!(devices.code(now)?),
        "devices-code-cancel" => {
            devices.cancel_code()?;
            json!({})
        }
        "devices-requests" => json!(devices.requests(now)?),
        "devices-approve" => {
            let scope = match text("scope")? {
                "look" => Scope::Look,
                "work" => Scope::Work,
                _ => bail!("choose what this browser may do: look, or work"),
            };
            json!(devices.approve(text("id")?, text("number")?, scope, now)?)
        }
        "devices-refuse" => {
            devices.refuse(text("id")?, now)?;
            json!({})
        }
        "devices-rename" => json!(devices.rename(text("id")?, text("name")?, now)?),
        "devices-revoke" => {
            devices.revoke(text("id")?, now)?;
            json!({})
        }
        "devices-revoke-all" => json!({"revoked": devices.revoke_all(now)?}),
        "devices-history" => json!(devices.history(200)?),
        _ => bail!("not found"),
    })
}

/// What a device may ask for. Whatever is not here works only on the computer:
/// a new command stays closed to devices until it is decided here.
const OPEN: [(&str, Need); 14] = [
    ("who", Need::Look),
    ("chats", Need::Look),
    ("open", Need::Look),
    ("notes", Need::Look),
    ("language", Need::Look),
    ("models", Need::Look),
    ("workers", Need::Look),
    ("corrections", Need::Look),
    ("changes", Need::Look),
    ("watch", Need::Look),
    ("watch-check", Need::Work),
    ("send", Need::Work),
    ("repair", Need::Work),
    ("stop", Need::Work),
];

/// Ask this before every command that comes from a paired device, with the id
/// from its session. `folders` are the projects already used on this computer:
/// a device can start work in those, but not point at other places.
pub fn may(
    home: &Path,
    device: &str,
    name: &str,
    body: &Value,
    folders: &[String],
    now: i64,
) -> Result<()> {
    let devices = Devices::open(home)?;
    let (what, mut need) = OPEN
        .into_iter()
        .find(|(n, _)| *n == name)
        .unwrap_or(("only on the computer", Need::Computer));
    // The same command also changes the language.
    if what == "language" && !body["choose"].is_null() {
        need = Need::Computer;
    }
    devices.allow(device, need, what, now)?;
    // It would bring the notes of any project into the answer.
    ensure!(
        what != "send" || body["project"].is_null(),
        "Start a chat in a project on the computer. Then it can go on from here."
    );
    if what == "repair" {
        let folder = body["workspace"].as_str().unwrap_or_default();
        ensure!(
            folders.iter().any(|f| f == folder),
            "Start work in this folder once on the computer. Then it can be used from here."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync::{Link, LinkClient, LinkStep, PairClient, PairStep, Paired, Pairing};

    const NOW: i64 = 1_800_000_000;

    struct Home(std::path::PathBuf);
    impl Home {
        fn new(name: &str) -> Self {
            let name = format!("langrad-window-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
        fn ask(&self, name: &str, body: Value) -> Result<Value> {
            command(&self.0, name, &body, NOW)
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn pair(home: &Home, scope: &str) -> (Value, Paired) {
        let code = home.ask("devices-code", json!({})).unwrap();
        assert_eq!(home.ask("devices-code-now", json!({})).unwrap(), code);
        let db = Devices::open(&home.0).unwrap();
        let mut host = Pairing::new(&db, code["room"].as_str().unwrap(), NOW).unwrap();
        let (mut browser, mut frame) =
            PairClient::start(code["code"].as_str().unwrap(), "Test browser").unwrap();
        let shown = loop {
            let back = host.receive(&db, &frame, NOW).unwrap().remove(0);
            match browser.receive(&back).unwrap() {
                PairStep::Send(f) => frame = f,
                PairStep::Compare(n) => break n,
                _ => panic!("not asked"),
            }
        };
        let waiting = home.ask("devices-requests", json!({})).unwrap();
        assert_eq!(waiting[0]["name"], "Test browser");
        assert_eq!(waiting[0]["number"], json!(shown));
        let yes = json!({"id": waiting[0]["id"], "number": shown, "scope": scope});
        let device = home.ask("devices-approve", yes).unwrap();
        let end = host.poll(&db, NOW).unwrap().remove(0);
        let PairStep::Paired(paired) = browser.receive(&end).unwrap() else {
            panic!("not paired")
        };
        (device, paired)
    }

    #[test]
    fn pair_use_and_revoke_from_the_window() {
        let home = Home::new("all");
        assert_eq!(home.ask("devices", json!({})).unwrap(), json!([]));
        let (device, paired) = pair(&home, "work");
        let id = device["id"].as_str().unwrap();
        let named = home
            .ask("devices-rename", json!({"id": id, "name": "Kitchen"}))
            .unwrap();
        assert_eq!(named["name"], "Kitchen");

        let db = Devices::open(&home.0).unwrap();
        let connect = || {
            let mut link = Link::new(&db, NOW).unwrap();
            let (mut browser, first) = LinkClient::start(&paired).unwrap();
            let back = link.receive(&db, &first, NOW).unwrap().send.remove(0);
            let LinkStep::Send(proof) = browser.receive(&back).unwrap() else {
                panic!("no proof")
            };
            let back = link.receive(&db, &proof, NOW).unwrap().send.remove(0);
            (link, browser.receive(&back).unwrap())
        };
        let (link, step) = connect();
        assert!(matches!(step, LinkStep::Ready { .. }));
        assert_eq!(link.device(), Some(id));
        may(&home.0, id, "chats", &json!({}), &[], NOW).unwrap();
        may(&home.0, id, "send", &json!({"question": "q"}), &[], NOW).unwrap();
        let inside = json!({"question": "q", "project": "p"});
        assert!(may(&home.0, id, "send", &inside, &[], NOW).is_err());
        for closed in [
            "project-list",
            "devices",
            "remote-on",
            "token-launch",
            "token-ask",
            "token-key",
            "share-ask",
            "share-start",
            "model-add",
            "market-get",
            "market-connect",
            "market-look",
            "market-publish",
        ] {
            assert!(may(&home.0, id, closed, &json!({}), &[], NOW).is_err());
        }

        home.ask("devices-revoke", json!({"id": id})).unwrap();
        assert!(may(&home.0, id, "chats", &json!({}), &[], NOW).is_err());
        assert!(matches!(connect().1, LinkStep::Closed(_)));
        assert_eq!(home.ask("devices", json!({})).unwrap(), json!([]));

        pair(&home, "look");
        let n = home.ask("devices-revoke-all", json!({})).unwrap();
        assert_eq!(n, json!({"revoked": 1}));
        let record = home.ask("devices-history", json!({})).unwrap();
        assert_eq!(record[0]["what"], "revoke all");
    }

    #[test]
    fn a_device_gets_only_what_was_chosen() {
        let home = Home::new("scope");
        let (look, _) = pair(&home, "look");
        let (work, _) = pair(&home, "work");
        let folders = ["/projects/a".to_string()];
        let ask = |d: &Value, name: &str, body: Value| {
            may(
                &home.0,
                d["id"].as_str().unwrap(),
                name,
                &body,
                &folders,
                NOW,
            )
            .is_ok()
        };
        for (name, need) in OPEN {
            let body = json!({"workspace": "/projects/a"});
            assert_eq!(ask(&look, name, body.clone()), need == Need::Look, "{name}");
            assert!(ask(&work, name, body), "{name}");
        }
        // All of these change something for good, or give more access.
        for name in [
            "apply",
            "undo",
            "reject",
            "learn",
            "forget",
            "note",
            "correct",
            "keep",
            "install",
            "folder",
            "worker-new",
            "watch-add",
            "devices",
            "devices-code",
            "devices-requests",
            "devices-approve",
            "devices-rename",
            "devices-revoke-all",
            "",
            "Who",
            "who ",
            "../who",
        ] {
            assert!(!ask(&work, name, json!({})), "{name}");
        }
        assert!(!ask(&work, "language", json!({"choose": "de"})));
        for folder in ["/", "/projects/a/../b", "/projects/a/", ""] {
            assert!(!ask(&work, "repair", json!({"workspace": folder})));
        }
        assert!(may(&home.0, "nobody", "who", &json!({}), &[], NOW).is_err());
    }

    #[test]
    fn unclear_requests_are_refused() {
        let home = Home::new("unclear");
        for (name, body) in [
            ("devices-approve", json!({"id": "x", "number": "1"})),
            (
                "devices-approve",
                json!({"id": "x", "number": "1", "scope": "all"}),
            ),
            (
                "devices-approve",
                json!({"id": "x", "number": "1", "scope": "work"}),
            ),
            ("devices-revoke", json!({})),
            ("devices-revoke", json!({"id": "x"})),
            ("devices-rename", json!({"id": 1, "name": "x"})),
            ("devices-other", json!({})),
            ("devices-code", Value::Null),
        ] {
            let ok = home.ask(name, body.clone()).is_ok();
            assert_eq!(ok, name == "devices-code", "{name} {body}");
        }
    }
}

//! The public registry of workers in the window. Signing happens in the
//! browser, with the wallet of the person; here is only its state.

use crate::registry::{Desk, STOPPED, Signing, choose, node};
use anyhow::{Context, Result, bail, ensure};
use learn::versions::Workers;
use registry::Notes;
use serde_json::{Value, json};
use std::{
    panic,
    path::Path,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

struct State {
    going: bool,
    error: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    going: false,
    error: None,
});
static STOP: AtomicBool = AtomicBool::new(false);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// `registry-sign` opens a page in the person's browser: never let a paired
/// browser or another program call it.
pub fn command(home: &Path, name: &str, v: &Value) -> Result<Value> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
    match name {
        // Asks nobody else.
        "registry-status" => {
            let s = state();
            Ok(json!({"contract": Notes::load(home)?.contract, "going": s.going, "error": s.error}))
        }
        "registry-use" => {
            let at = chain::value::address(&text("address"))?;
            choose(home, &node(home)?, &at)?;
            Ok(json!({}))
        }
        "registry-show" => {
            let node = node(home)?;
            let mut desk = Desk::open(home, &node)?;
            let mut all = Vec::new();
            for worker in Workers::open(home)?.names()? {
                // A page being signed keeps its own notes until it is done.
                if !state().going {
                    desk.settle(&worker)?;
                }
                let versions: Vec<_> = desk
                    .rows(&worker)?
                    .into_iter()
                    .map(|(n, _, there)| {
                        json!({"number": n, "registered": there.is_some(),
                               "revoked": there.is_some_and(|v| v.revoked)})
                    })
                    .collect();
                if !versions.is_empty() {
                    all.push(
                        json!({"worker": worker, "id": desk.notes.workers.get(&worker),
                                    "versions": versions}),
                    );
                }
            }
            Ok(json!(all))
        }
        "registry-sign" => {
            let worker = text("worker");
            let version = v["version"].as_i64().context("version is missing")?;
            let revoke = v["revoke"].as_bool().unwrap_or(false);
            let home = home.to_path_buf();
            {
                let mut s = state();
                ensure!(!s.going, "this is still running; wait for its end");
                *s = State {
                    going: true,
                    error: None,
                };
                STOP.store(false, Ordering::Relaxed);
            }
            std::thread::spawn(move || {
                let work = || -> Result<()> {
                    let how = Signing {
                        tell: false,
                        stop: || STOP.load(Ordering::Relaxed),
                    };
                    let node = node(&home)?;
                    let mut desk = Desk::open(&home, &node)?;
                    if revoke {
                        desk.revoke(&worker, version, how)
                    } else {
                        desk.add(&worker, Some(version), how).map(|_| ())
                    }
                };
                let done = panic::catch_unwind(panic::AssertUnwindSafe(work))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped unexpectedly")));
                *state() = State {
                    going: false,
                    error: done
                        .err()
                        .map(|e| format!("{e:#}"))
                        .filter(|e| e != STOPPED),
                };
            });
            Ok(json!({}))
        }
        "registry-stop" => {
            STOP.store(true, Ordering::Relaxed);
            Ok(json!({}))
        }
        _ => bail!("not found"),
    }
}

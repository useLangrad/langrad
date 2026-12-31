//! Looking into tokens and launching a coin from the window. Work that takes
//! long runs beside the page, which asks for its state.

use super::pictures;
use crate::coins::{self, BLOCKS_IN_AN_HOUR};
use anyhow::{Context, Result, bail, ensure};
use chain::{
    Watch,
    node::{Network, Service},
};
use policy::{Action, approval};
use serde_json::{Value, json};
use std::{
    panic,
    path::Path,
    sync::{Mutex, MutexGuard},
};
use tokens::{
    Rules, judge,
    launch::{self, KEYS, Plan},
    look, new_launches,
};

/// Work beside the page, and what came of it
enum Work {
    Going(String),
    Done(Value),
    Failed(String),
}

struct State {
    look: Option<Work>,
    /// The coin the user is looking at, waiting for a yes
    asked: Option<Plan>,
    launch: Option<Work>,
}

static STATE: Mutex<State> = Mutex::new(State {
    look: None,
    asked: None,
    launch: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn view(w: &Option<Work>) -> Value {
    match w {
        None => Value::Null,
        Some(Work::Going(step)) => json!({"going": step}),
        Some(Work::Done(v)) => json!({"done": v}),
        Some(Work::Failed(why)) => json!({"error": why}),
    }
}

type Place = fn(&mut State) -> &mut Option<Work>;

/// Run `work` beside the page, unless something is running there already.
fn beside(place: Place, work: impl FnOnce() -> Result<Value> + Send + 'static) -> Result<()> {
    let mut s = state();
    ensure!(
        !matches!(place(&mut s), Some(Work::Going(_))),
        "this is still running; wait for its end"
    );
    *place(&mut s) = Some(Work::Going(String::new()));
    std::thread::spawn(move || {
        let done = panic::catch_unwind(panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("it stopped unexpectedly")));
        *place(&mut state()) = Some(match done {
            Ok(v) => Work::Done(v),
            Err(e) => Work::Failed(format!("{e:#}")),
        });
    });
    Ok(())
}

fn node(home: &Path) -> Result<Service> {
    Service::new(&Watch::open(home)?.service(Network::Main)?)
}

/// `token-launch` and `token-key` are only for the person at this computer:
/// never let a paired browser or another program call them.
pub fn command(home: &Path, name: &str, v: &Value) -> Result<Value> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
    match name {
        "token-status" => {
            let s = state();
            Ok(
                json!({"key": coins::has_key(home), "keys": KEYS, "rules": Rules::load(home)?,
                     "look": view(&s.look), "launch": view(&s.launch),
                     "calls": judge::calls(home)?.len(), "undo": judge::can_undo(home)}),
            )
        }
        "token-check" => {
            let (home, address) = (home.to_path_buf(), text("address"));
            let address = chain::value::address(&address)?;
            beside(
                |s| &mut s.look,
                move || {
                    let r = look(&node(&home)?, &address, None)?;
                    judge::saw(&home, &r)?;
                    let checks = Rules::load(&home)?.check(&r);
                    Ok(json!({"report": r, "checks": checks}))
                },
            )?;
            Ok(json!({}))
        }
        "token-new" => {
            let mut all = new_launches(&node(home)?, BLOCKS_IN_AN_HOUR)?;
            let count = all.len();
            all.truncate(20);
            let all: Vec<_> = all.into_iter().map(|(token, _)| token).collect();
            Ok(json!({"count": count, "tokens": all}))
        }
        "token-rules" => {
            let mut rules = Rules::load(home)?;
            for (name, limit) in v["rules"].as_object().context("rules are missing")? {
                rules.set(&format!("{name}={limit}"))?;
            }
            rules.save(home)?;
            Ok(json!(rules))
        }
        "token-call" => {
            // Only the token that was looked into last: its numbers are known.
            let mut call = judge::last_seen(home, Some(&text("address")))
                .context("look into this token first")?;
            call.keep = v["keep"] == json!(true);
            judge::record(home, &call)?;
            Ok(json!({"calls": judge::calls(home)?.len()}))
        }
        "token-learn" => {
            let all = judge::calls(home)?;
            let Ok(lesson) = judge::learn(&Rules::load(home)?, &all) else {
                return Ok(json!({"few": all.len()}));
            };
            let kept = v["keep"] == json!(true);
            if kept {
                judge::keep(home, &lesson)?;
            }
            Ok(json!({"lesson": lesson, "kept": kept}))
        }
        "token-unlearn" => Ok(json!(judge::undo(home)?)),
        "token-key" => {
            match text("key") {
                k if k.is_empty() => coins::forget_key(home)?,
                k => coins::save_key(home, &k)?,
            }
            Ok(json!({}))
        }
        "token-ask" => {
            let link = |k: &str| Some(text(k)).filter(|t| !t.is_empty());
            let plan = Plan {
                name: text("name"),
                symbol: text("symbol").to_uppercase(),
                image: pictures::read(home, &text("picture")).context("choose a picture first")?,
                creator_tax: v["creator_tax"].as_f64().unwrap_or(0.0),
                website: link("website"),
                twitter: link("twitter"),
                telegram: link("telegram"),
            };
            plan.check()?;
            launch::rehearse(&coins::desk(home)?, &plan)?;
            let code = approval(Action::Publish, &coins::subject(&plan)?);
            let seen = json!({"plan": plan, "approval": code});
            state().asked = Some(plan);
            Ok(seen)
        }
        "token-launch" => {
            // Taken away here, so that one yes makes one coin at most. A typing
            // mistake leaves it there for another try.
            let plan = {
                let mut s = state();
                let symbol = &s.asked.as_ref().context("look at it again first")?.symbol;
                ensure!(text("typed") == *symbol, "nothing was launched");
                s.asked.take().expect("just seen")
            };
            let (home, code) = (home.to_path_buf(), text("approval"));
            let desk = coins::desk(&home)?;
            beside(
                |s| &mut s.launch,
                move || {
                    let done = coins::launch(&home, &desk, &plan, &code, |step| {
                        state().launch = Some(Work::Going(step.into()));
                    })?;
                    let page = format!("{}/token/{}", Network::Main.explorer(), done.token);
                    Ok(json!({"symbol": plan.symbol, "token": done.token, "page": page}))
                },
            )?;
            Ok(json!({}))
        }
        _ => bail!("not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_ticker_can_be_typed_again() {
        let home = std::env::temp_dir().join(format!("langrad-typed-{}", std::process::id()));
        let typed = |t: &str| {
            let body = json!({"typed": t, "approval": ""});
            let e = command(&home, "token-launch", &body).unwrap_err();
            e.to_string()
        };
        state().asked = Some(Plan {
            symbol: "NCAT".into(),
            ..Plan::default()
        });
        assert_eq!(typed("DOG"), "nothing was launched");
        // Without a key it goes no further, and the yes is used up.
        assert!(typed("NCAT").contains("make a key"));
        assert_eq!(typed("NCAT"), "look at it again first");
    }
}

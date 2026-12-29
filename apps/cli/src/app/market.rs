//! The market in the window. What money or a decision needs is done on its
//! website, which is opened in the browser.

use crate::market::{self, Link, Ready, Wanted};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Mutex, PoisonError},
};

/// Waits for a yes on the website
static LINK: Mutex<Option<Link>> = Mutex::new(None);
/// What the user is looking at, waiting for a yes here
static READY: Mutex<Option<Ready>> = Mutex::new(None);

fn put<T>(place: &Mutex<Option<T>>, value: Option<T>) -> Option<T> {
    let mut place = place.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::replace(&mut *place, value)
}

pub fn command(home: &Path, name: &str, v: &Value) -> Result<Value> {
    let text = |k: &str| v[k].as_str().unwrap_or_default();
    Ok(match name {
        "market-status" => {
            json!({"site": market::site(home)?, "connected": market::connected(home)?})
        }
        "market-use" => json!({"site": market::choose(home, text("site"))?}),
        "market-connect" => {
            let link = market::start_link(home)?;
            let shown = json!({"code": link.code, "page": link.page});
            let _ = super::open_page(home, &link.page);
            put(&LINK, Some(link));
            shown
        }
        // Asked again and again until the person has said yes
        "market-wait" => {
            let link = put(&LINK, None).context("start again")?;
            let done = market::finish_link(home, &link)?;
            if !done {
                put(&LINK, Some(link));
            }
            json!({ "connected": done })
        }
        "market-disconnect" => json!({"told": market::disconnect(home)?}),
        "market-search" => market::search(home, text("words"))?,
        "market-me" => {
            let mut me = market::me(home)?;
            let roles = me["roles"].as_array().cloned().unwrap_or_default();
            // Without it everything else still works: an older market does not
            // know it, and the chain may not answer.
            me["holder"] = market::holder(home).unwrap_or_default();
            me["queue"] = if roles.contains(&json!("reviewer")) {
                market::queue(home)?
            } else {
                json!([])
            };
            me
        }
        "market-needs" => {
            market::needs(home, v["version"].as_i64().context("version is missing")?)?
        }
        "market-open" => {
            let site = market::site(home)?;
            ensure!(!site.is_empty(), "no market is chosen yet");
            super::open_page(home, &site)?;
            json!({})
        }
        "market-publish" => {
            // Taken away here, so that one yes hands in once.
            let ready = put(&READY, None).context("look at it again first")?;
            market::publish(home, &ready, text("approval"))?
        }
        _ => bail!("not found"),
    })
}

/// Test a worker and show everything a yes would be about.
pub fn prepare(
    home: &Path,
    body: &str,
    device: engine::Device,
    say: crate::own::Say,
) -> Result<Value> {
    let v: Value = serde_json::from_str(body)?;
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let wanted = Wanted {
        worker: text("worker"),
        name: text("name"),
        about: text("about"),
        terms: text("terms"),
        price: market::price(&text("price"))?,
        days: v["days"].as_i64(),
        commercial: v["commercial"] == json!(true),
    };
    put(&READY, None);
    let ready = market::prepare(home, wanted, device, say)?;
    let approval = policy::approval(policy::Action::Publish, &ready.subject()?);
    let shown = json!({"done": true, "ready": ready, "approval": approval});
    put(&READY, Some(ready));
    Ok(shown)
}

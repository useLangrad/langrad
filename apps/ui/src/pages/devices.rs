//! Paired devices, what they and the workers may do, where data is, and
//! stopping everything.

mod data;

use crate::{
    api::{self, Problem},
    parts::*,
    words::{t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, PartialEq, Deserialize)]
struct Device {
    id: String,
    name: String,
    scope: String,
    added: i64,
    seen: Option<i64>,
    expires: i64,
    expired: bool,
}

#[derive(Clone, PartialEq, Deserialize)]
struct Code {
    code: String,
    expires: i64,
}

#[derive(Clone, PartialEq, Deserialize)]
struct Request {
    id: String,
    name: String,
    expires: i64,
    number: String,
}

fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

/// Seconds as `4:05`; nothing once they are over.
fn left(seconds: i64) -> Option<String> {
    (seconds > 0).then(|| format!("{}:{:02}", seconds / 60, seconds % 60))
}

fn scope_name(scope: &str) -> String {
    match scope {
        "look" => t("Can only look"),
        "work" => t("Can look, ask questions and start work"),
        other => other.into(),
    }
}

/// Run on a clock until the page is left.
fn every(seconds: u64, act: impl Fn() + 'static) {
    if let Ok(clock) = set_interval_with_handle(act, Duration::from_secs(seconds)) {
        on_cleanup(move || clock.clear());
    }
}

pub fn page() -> impl IntoView {
    let devices = load(|| api::call::<Vec<Device>>("devices", json!({})));
    view! {
        {intro(
            t("Devices and privacy"),
            t("See who has access and what was done, take your data with you, erase it, or stop everything."),
        )}
        {stop()}
        <h2>{t("Pair a browser")}</h2>
        {pair(devices)}
        <h2>{t("Paired devices")}</h2>
        {devices
            .show(move |all| {
                if all.is_empty() {
                    return empty(t("No device is paired. Only this computer has access."))
                        .into_any();
                }
                let several = all.len() > 1;
                view! {
                    {all.into_iter().map(|d| device(d, devices)).collect_view()}
                    {several
                        .then(|| {
                            acts(
                                action(
                                    t("Remove all devices"),
                                    String::new(),
                                    Look::Sure(t("Take away all access?")),
                                    move || async move {
                                        let r: Value = api::call("devices-revoke-all", json!({}))
                                            .await?;
                                        devices.again();
                                        say(&tf("Devices removed: {n}", &[("n", &r["revoked"])]));
                                        Ok(())
                                    },
                                ),
                            )
                        })}
                }
                    .into_any()
            })}
        <h2>{t("Permissions")}</h2>
        {permissions()}
        <h2>{t("What devices did")}</h2>
        {record(devices)}
        <h2>{t("Where your data is")}</h2>
        {data::places()}
        <h2>{t("Take your data with you")}</h2>
        {data::export()}
        <h2>{t("Erase data")}</h2>
        {data::erase(devices)}
    }
}

// ---- stop

fn stop() -> impl IntoView {
    let state = load(|| api::call::<Value>("system", json!({})));
    let gone = RwSignal::new(false);
    move || {
        if gone.get() {
            return look(t(
                "Everything is stopped, and Langrad has ended. Start it again to go on.",
            ))
            .into_any();
        }
        state
            .show(move |s| {
                let paused = s["state"] == json!("paused");
                let (about, name, path) = if paused {
                    (
                        t("Paused: no new work starts."),
                        t("Allow work again"),
                        "resume",
                    )
                } else {
                    (
                        t("Work is allowed. A pause stops running work and starts nothing new."),
                        t("Pause"),
                        "pause",
                    )
                };
                card(
                    t("Stop"),
                    view! {
                        <p>{about}</p>
                        {acts(view! {
                            {action(
                                name,
                                String::new(),
                                Look::Quiet,
                                move || async move {
                                    api::tell(path, json!({})).await?;
                                    state.again();
                                    Ok(())
                                },
                            )}
                            {action(
                                t("Stop everything now"),
                                String::new(),
                                Look::Sure(t("End all work and close Langrad?")),
                                move || async move {
                                    match api::tell("stop-all", json!({})).await {
                                        // The program can end before it answers.
                                        Err(p) if p.kind != api::Kind::Offline => Err(p),
                                        _ => {
                                            gone.set(true);
                                            Ok(())
                                        }
                                    }
                                },
                            )}
                        })}
                    },
                )
            })
            .into_any()
    }
}

// ---- pairing

/// Whether paired browsers can reach this computer.
#[derive(Clone, Deserialize)]
struct Way {
    on: bool,
    relay: String,
    connected: bool,
    /// The whole state in words
    text: String,
}

fn relay(w: Way, again: impl Fn() + Copy + Send + Sync + 'static) -> impl IntoView {
    let place = RwSignal::new(w.relay);
    let state = if w.connected {
        t("Can be reached from elsewhere")
    } else if w.on {
        t("Switched on, not connected")
    } else {
        t("Cannot be reached from elsewhere")
    };
    let turn_off = w.on.then(|| {
        action(
            t("Switch off"),
            String::new(),
            Look::Quiet,
            move || async move {
                api::tell("remote-off", json!({})).await?;
                again();
                Ok(())
            },
        )
    });
    view! {
        <p>
            <strong>{state}</strong>
        </p>
        {(!w.connected).then(|| told(crate::words::plain(&w.text)))}
        {acts(view! {
            {turn_off}
            {action(
                t("Look again"),
                String::new(),
                Look::Quiet,
                move || async move {
                    again();
                    Ok(())
                },
            )}
        })}
        <details>
            <summary>{t("Relay")}</summary>
            {form(
                t("Use this relay"),
                field("relay-place", t("Address of the relay"), place),
                move || async move {
                    let relay = place.get_untracked();
                    api::tell("remote-on", json!({"relay": relay})).await?;
                    again();
                    Ok(())
                },
            )}
        </details>
    }
}

fn pair(devices: Loaded<Vec<Device>>) -> impl IntoView {
    let code = RwSignal::new(None::<Code>);
    let waiting = RwSignal::new(Vec::<Request>::new());
    let time = RwSignal::new(now());
    let lost = RwSignal::new(None::<Problem>);
    let asking = StoredValue::new(false);
    let look_up = move || {
        if asking.try_get_value() != Some(false) {
            return;
        }
        asking.set_value(true);
        spawn_local(async move {
            let asked = api::call::<Vec<Request>>("devices-requests", json!({})).await;
            let shown = api::call::<Option<Code>>("devices-code-now", json!({})).await;
            asking.try_set_value(false);
            let Some(old) = waiting.try_get_untracked() else {
                return;
            };
            match (asked, shown) {
                (Ok(all), Ok(now)) => {
                    if all.iter().any(|r| !old.iter().any(|o| o.id == r.id)) {
                        say(&t("A browser asks for access."));
                    }
                    // Drawn again only after a change, so the focus stays.
                    if old != all {
                        waiting.set(all);
                    }
                    if code.get_untracked() != now {
                        code.set(now);
                    }
                    if lost.with_untracked(Option::is_some) {
                        lost.set(None);
                    }
                }
                (Err(p), _) | (_, Err(p)) => {
                    if lost.get_untracked().as_ref() != Some(&p) {
                        lost.set(Some(p));
                    }
                }
            }
        });
    };
    look_up();
    let way = load(|| api::call::<Way>("remote", json!({})));
    every(1, move || {
        time.set(now());
    });
    every(2, look_up);
    view! {
        <p>
            {t("On the other device, open Langrad's page, choose Use from elsewhere and type the code. Your work stays on this computer. A relay carries sealed messages that it cannot read.")}
        </p>
        {way.show(move |w| relay(w, move || way.again()).into_any())}
        {move || {
            code.get()
                .map(|c| {
                    let name = t("Code for the other device");
                    let label = name.clone();
                    view! {
                        <article class="card code" aria-label=label>
                            <h3>{name}</h3>
                            <p class="number" translate="no">
                                {c.code}
                            </p>
                            {move || match left(c.expires - time.get()) {
                                Some(rest) => {
                                    told(tf("Works once, for {time} more", &[("time", &rest)]))
                                        .into_any()
                                }
                                None => {
                                    look(t("The code has expired. Make a new one.")).into_any()
                                }
                            }}
                            {acts(
                                action(
                                    t("Cancel"),
                                    String::new(),
                                    Look::Quiet,
                                    move || async move {
                                        api::tell("devices-code-cancel", json!({})).await?;
                                        code.set(None);
                                        Ok(())
                                    },
                                ),
                            )}
                        </article>
                    }
                })
        }}
        {move || lost.get().map(|p| problem(p, None))}
        {acts(
            action(
                t("Make a code"),
                String::new(),
                Look::Main,
                move || async move {
                    let new: Code = api::call("devices-code", json!({})).await?;
                    say(&t("The code is on the screen."));
                    code.set(Some(new));
                    Ok(())
                },
            ),
        )}
        {move || {
            waiting
                .get()
                .into_iter()
                .map(|r| request(r, waiting, time, devices))
                .collect_view()
        }}
    }
}

fn request(
    r: Request,
    waiting: RwSignal<Vec<Request>>,
    time: RwSignal<i64>,
    devices: Loaded<Vec<Device>>,
) -> impl IntoView {
    let id = StoredValue::new(r.id.clone());
    let number = StoredValue::new(r.number.clone());
    let calls_itself = r.name.clone();
    let done = move || waiting.update(|all| all.retain(|x| x.id != id.get_value()));
    let approve = move |name: String, scope: &'static str| {
        action(
            name,
            r.name.clone(),
            Look::Sure(t("Is the number there the same?")),
            move || async move {
                let body = json!({"id": id.get_value(), "number": number.get_value(),
                                  "scope": scope});
                api::tell("devices-approve", body).await?;
                done();
                devices.again();
                say(&t("The device is paired."));
                Ok(())
            },
        )
    };
    view! {
        <article class="card" aria-label=t("A browser asks for access.")>
            <h3>{t("A browser asks for access.")}</h3>
            {facts(vec![(t("It calls itself"), calls_itself)])}
            <p class="number" translate="no">
                {r.number.clone()}
            </p>
            {look(t("Approve only if the browser shows the same number and you started this yourself."))}
            {move || {
                match left(r.expires - time.get()) {
                    Some(rest) => told(tf("Time left: {time}", &[("time", &rest)])).into_any(),
                    None => look(t("This request has expired. Start again with a new code.")).into_any(),
                }
            }}
            {acts(view! {
                {approve(t("Allow only looking"), "look")}
                {approve(t("Allow looking and working"), "work")}
                {action(
                    t("Refuse"),
                    String::new(),
                    Look::Quiet,
                    move || async move {
                        api::tell("devices-refuse", json!({"id": id.get_value()})).await?;
                        done();
                        say(&t("Refused"));
                        Ok(())
                    },
                )}
            })}
        </article>
    }
}

// ---- devices

fn device(d: Device, devices: Loaded<Vec<Device>>) -> impl IntoView {
    let id = StoredValue::new(d.id);
    let name = RwSignal::new(d.name.clone());
    let naming = RwSignal::new(false);
    let seen = match d.seen {
        Some(at) => when(at),
        None => t("Not used yet"),
    };
    let about = d.name.clone();
    card(
        d.name.clone(),
        view! {
            {d.expired
                .then(|| look(t("Expired, because it was not used. It has no access until it is paired again.")))}
            {facts(vec![
                (t("Allowed"), scope_name(&d.scope)),
                (t("Paired"), when(d.added)),
                (t("Last used"), seen),
                (t("Access ends, if not used"), when(d.expires)),
            ])}
            {acts(view! {
                <button
                    type="button"
                    class="quiet"
                    aria-label=format!("{}: {about}", t("Rename"))
                    on:click=move |_| naming.set(true)
                >
                    {t("Rename")}
                </button>
                {action(
                    t("Remove"),
                    d.name,
                    Look::Sure(t("Take away its access now?")),
                    move || async move {
                        api::tell("devices-revoke", json!({"id": id.get_value()})).await?;
                        devices.again();
                        say(&t("The device no longer has access."));
                        Ok(())
                    },
                )}
            })}
            {dialog(
                naming,
                t("Rename"),
                move || {
                    form(
                        t("Save"),
                        field("device-name", t("Name"), name),
                        move || async move {
                            let body = json!({"id": id.get_value(), "name": name.get_untracked()});
                            api::tell("devices-rename", body).await?;
                            naming.set(false);
                            devices.again();
                            Ok(())
                        },
                    )
                },
            )}
        },
    )
}

fn permissions() -> impl IntoView {
    facts(vec![
        (
            t("Workers, without asking"),
            t(
                "Work in closed copies, run tests there, ask the model on this computer, undo their own changes",
            ),
        ),
        (
            t("Workers, only after your yes"),
            t("Change your files, delete, send, publish, pay"),
        ),
        (
            t("Devices that only look"),
            t("Read chats, notes, workers, corrections, changes and watched addresses"),
        ),
        (
            t("Devices that may work"),
            t("Also ask questions, start and stop work in projects already used here"),
        ),
        (
            t("Only at this computer"),
            t("Use changes in your files, erase, settings, devices"),
        ),
    ])
}

fn record(devices: Loaded<Vec<Device>>) -> impl IntoView {
    #[derive(Clone, Deserialize)]
    struct Entry {
        time: i64,
        device: Option<String>,
        name: Option<String>,
        what: String,
        result: String,
    }
    let all = load(move || {
        // A device that was added or removed is in the record too.
        let _ = devices.get();
        api::call::<Vec<Entry>>("devices-history", json!({}))
    });
    all.show(|all| {
        if all.is_empty() {
            return empty(t("Nothing is recorded yet.")).into_any();
        }
        view! {
            <details>
                <summary>{tf("Entries: {n}", &[("n", &all.len())])}</summary>
                <ul class="steps">
                    {all
                        .into_iter()
                        .map(|e| {
                            let who = e.name.or(e.device).unwrap_or_default();
                            view! { <li dir="auto">{line(&[when(e.time), who, e.what, e.result])}</li> }
                        })
                        .collect_view()}
                </ul>
            </details>
        }
        .into_any()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_runs_out_and_not_below_zero() {
        assert_eq!(left(300).as_deref(), Some("5:00"));
        assert_eq!(left(65).as_deref(), Some("1:05"));
        assert_eq!(left(1).as_deref(), Some("0:01"));
        assert_eq!(left(0), None);
        assert_eq!(left(-5), None);
    }

    #[test]
    fn an_unknown_permission_is_never_shown_as_a_known_one() {
        assert_ne!(scope_name("look"), scope_name("work"));
        assert_eq!(scope_name("everything"), "everything");
    }
}

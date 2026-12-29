//! Limits for work, updates, and what to do when saved data is damaged.

use crate::{
    api::{self, Problem},
    parts::*,
    words::{repairs, size, t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Deserialize)]
struct Settings {
    keep_running: bool,
    notify_reports: bool,
    notify_approvals: bool,
    device: String,
    idle_minutes: u64,
    on_battery: bool,
    check_updates: bool,
    login: Login,
}

#[derive(Clone, Deserialize)]
struct Login {
    possible: bool,
    on: bool,
    why: Option<String>,
}

fn settings() -> Loaded<Settings> {
    load(|| api::call("settings", json!({})))
}

/// When training may use the computer. Also shown in the learning center.
pub fn limits() -> impl IntoView {
    settings().show(|s| {
        let idle = RwSignal::new(s.idle_minutes.to_string());
        let battery = RwSignal::new(s.on_battery);
        let save = move || async move {
            let minutes: u64 = idle
                .get_untracked()
                .trim()
                .parse()
                .ok()
                .filter(|m| *m <= 240)
                .ok_or_else(|| Problem {
                    text: t("Give a number of minutes from 0 to 240."),
                    ..Problem::failed("minutes")
                })?;
            let body = json!({"idle_minutes": minutes, "on_battery": battery.get_untracked()});
            api::tell("settings-save", body).await?;
            say(&t("Saved"));
            Ok(())
        };
        form(
            t("Save"),
            view! {
                {field("idle", t("Minutes without use before training starts"), idle)}
                {check(t("Also train without the charger"), battery)}
                {told(
                    t(
                        "Training always waits when the computer is too warm or less than 5 GB of disk space is free.",
                    ),
                )}
            },
            save,
        )
    })
}

fn general() -> impl IntoView {
    let settings = settings();
    settings.show(move |s| {
        let device = RwSignal::new(s.device.clone());
        let keep = RwSignal::new(s.keep_running);
        let reports = RwSignal::new(s.notify_reports);
        let approvals = RwSignal::new(s.notify_approvals);
        let updates = RwSignal::new(s.check_updates);
        let save = move || {
            let body = json!({"device": device.get_untracked(), "keep_running": keep.get_untracked(),
                "notify_reports": reports.get_untracked(), "notify_approvals": approvals.get_untracked(),
                "check_updates": updates.get_untracked()});
            async move {
                api::tell("settings-save", body).await?;
                say(&t("Saved"));
                Ok(())
            }
        };
        let devices = vec![
            ("auto".into(), t("The best one")),
            ("gpu".into(), t("Graphics card")),
            ("cpu".into(), t("Processor")),
        ];
        let login = s.login.clone();
        let (on, why) = (login.on, login.why);
        let switch = login.possible.then(|| {
            let name = if on {
                t("Do not open at login")
            } else {
                t("Open at login")
            };
            acts(action(name, String::new(), Look::Quiet, move || async move {
                api::tell("login-set", json!({ "on": !on })).await?;
                settings.again();
                Ok(())
            }))
        });
        view! {
            {form(
                t("Save"),
                view! {
                    {choice(
                        "device",
                        t("Run models on (from the next start)"),
                        devices,
                        device,
                    )}
                    {check(t("Stay in the menu bar when the window is closed"), keep)}
                    {check(t("Tell me about morning reports"), reports)}
                    {check(t("Tell me when something waits for my yes"), approvals)}
                    {check(t("Look for updates once a day. This uses the internet."), updates)}
                },
                save,
            )}
            {why.map(told)}
            {switch}
        }
    })
}

#[derive(Clone, Deserialize)]
struct Updates {
    set_up: bool,
    note: Option<String>,
    version: String,
    offer: Option<Offer>,
    job: Option<Job>,
    back: Option<Back>,
    last: Option<Last>,
}

#[derive(Clone, Deserialize)]
struct Offer {
    version: String,
    changes: String,
    bytes: u64,
    parts: Vec<String>,
    approval: String,
}

#[derive(Clone, Deserialize)]
struct Job {
    version: String,
    step: String,
    percent: f64,
    error: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Back {
    version: String,
    approval: String,
    note: String,
}

#[derive(Clone, Deserialize)]
struct Last {
    at: i64,
    note: String,
}

/// A button that sends one call and then reads the page's data again.
fn send<T: Clone + Send + Sync + 'static>(
    name: String,
    look: Look,
    path: &'static str,
    body: Value,
    all: Loaded<T>,
) -> impl IntoView {
    action(name, String::new(), look, move || {
        let body = body.clone();
        async move {
            api::tell(path, body).await?;
            all.again();
            Ok(())
        }
    })
}

fn updates() -> impl IntoView {
    let all = load(|| api::call::<Updates>("updates", json!({})));
    // Follow a running installation.
    Effect::new(move |_| {
        let running = all.get().and_then(|u| u.job);
        if running.is_some_and(|j| j.step == "downloading" || j.step == "checking") {
            set_timeout(move || all.again(), Duration::from_secs(1));
        }
    });
    all.show(move |u| {
        let job = u.job.map(|j| {
            let name = tf("Version {n}", &[("n", &j.version)]);
            match j.step.as_str() {
                "ready" => view! {
                    {told(tf("Version {n} is ready.", &[("n", &j.version)]))}
                    {acts(send(t("Start it now"), Look::Main, "update-restart", json!({}), all))}
                }
                .into_any(),
                "failed" => view! {
                    <p class="told wrong" role="alert">
                        {j.error.unwrap_or_else(|| t("The program gave no reason."))}
                    </p>
                }
                .into_any(),
                _ => progress(name, move || j.percent).into_any(),
            }
        });
        let idle = job.is_none();
        let offer = u.offer.filter(|_| idle).map(|o| {
            let approval = json!({ "approval": o.approval });
            card(
                tf("Version {n}", &[("n", &o.version)]),
                view! {
                    {told(size(o.bytes))}
                    {rich(&o.changes)}
                    {(!o.parts.is_empty()).then(|| told(o.parts.join(", ")))}
                    {acts(send(t("Install"), Look::Main, "update-install", approval, all))}
                },
            )
        });
        let back = u.back.map(|b| {
            let name = tf("Go back to version {n}", &[("n", &b.version)]);
            let approval = json!({ "approval": b.approval });
            view! {
                {told(b.note)}
                {acts(send(name.clone(), Look::Sure(format!("{name}?")), "update-back", approval, all))}
            }
        });
        view! {
            {told(tf("Version {n}", &[("n", &u.version)]))}
            {u.note.map(told)}
            {u.last.map(|l| told(line(&[when(l.at), l.note])))}
            {job}
            {offer}
            {(u.set_up && idle)
                .then(|| {
                    acts(send(t("Look for updates"), Look::Quiet, "update-check", json!({}), all))
                })}
            {back}
        }
    })
}

#[derive(Clone, Deserialize)]
struct Recovery {
    data: Data,
    copies: Vec<Copy>,
    damaged: Vec<Damaged>,
}

/// Whether the saved data can be used.
#[derive(Clone, Deserialize)]
pub struct Data {
    pub state: String,
    pub note: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Copy {
    id: Value,
    at: i64,
    why: String,
    bytes: u64,
    databases: Vec<String>,
    usable: bool,
    approval: String,
}

#[derive(Clone, Deserialize)]
struct Damaged {
    database: String,
    problem: String,
    what: String,
    copy: Option<Value>,
}

fn recovery() -> impl IntoView {
    let all = load(|| api::call::<Recovery>("recovery", json!({})));
    all.show(move |r| {
        let state = if r.data.state == "ready" {
            told(t("Your saved data is in order.")).into_any()
        } else {
            look(r.data.note.unwrap_or_else(|| t("The program gave no reason."))).into_any()
        };
        let copies = r.copies.clone();
        let damaged: Vec<_> = r
            .damaged
            .into_iter()
            .map(|d| {
                let copy = copies.iter().find(|c| Some(&c.id) == d.copy.as_ref());
                let back = copy.map(|c| {
                    let body =
                        json!({"copy": c.id, "approval": c.approval, "database": d.database});
                    let question = tf("Put back what was saved {time}?", &[("time", &when(c.at))]);
                    send(t("Put back"), Look::Sure(question), "recovery-restore", body, all)
                });
                let body = json!({"database": d.database, "approval": d.database});
                let question = t("Start empty? The damaged file is kept as a copy.");
                card(
                    d.what,
                    view! {
                        <p class="told wrong">{d.problem}</p>
                        {acts(
                            view! {
                                {back}
                                {send(
                                    t("Start empty"),
                                    Look::Sure(question),
                                    "recovery-fresh",
                                    body,
                                    all,
                                )}
                            },
                        )}
                    },
                )
            })
            .collect();
        let none = r.copies.is_empty();
        let list: Vec<_> = r
            .copies
            .into_iter()
            .map(|c| {
                let body = json!({"copy": c.id, "approval": c.approval, "database": null});
                let question = t("Replace all saved data? What is there now is kept as a copy.");
                let back = c.usable.then(|| {
                    send(t("Put back"), Look::Sure(question), "recovery-restore", body, all)
                });
                let forget = send(
                    t("Erase"),
                    Look::Sure(t("Erase for good?")),
                    "recovery-forget",
                    json!({ "copy": c.id }),
                    all,
                );
                card(
                    when(c.at),
                    view! {
                        {told(line(&[c.why, size(c.bytes), c.databases.join(", ")]))}
                        {acts(view! { {back} {forget} })}
                    },
                )
            })
            .collect();
        view! {
            {state}
            {damaged}
            {told(
                t(
                    "Something you erase in Langrad can still be in a copy, until that copy is erased.",
                ),
            )}
            {none.then(|| empty(t("There is no copy yet.")))}
            {list}
            {acts(send(t("Make a copy now"), Look::Quiet, "recovery-copy", json!({}), all))}
        }
    })
}

pub fn page() -> impl IntoView {
    view! {
        <h2>{t("This program")}</h2>
        {general()}
        {repairs()
            .then(|| {
                view! {
                    <h2>{t("Limits for training")}</h2>
                    {limits()}
                }
            })}
        <h2>{t("Updates")}</h2>
        {updates()}
        <h2>{t("Copies and recovery")}</h2>
        {recovery()}
    }
}

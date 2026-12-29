//! The learning center: what a worker may learn from, when it learns, what
//! the night brought, and which version is used.

use super::{room::saved_correction, settings::limits, workers};
use crate::{
    api::{self, Problem},
    parts::*,
    shell::{App, Page, app, go},
    words::{number, percent, plain, repairs, t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, Deserialize)]
struct Correction {
    id: i64,
    created: i64,
    status: String,
    may_train: bool,
    prompt: String,
    wrong: String,
    right: String,
}

impl Correction {
    fn state(&self) -> String {
        match (self.status.as_str(), self.may_train) {
            ("waiting", _) => t("Waiting for your review"),
            ("rejected", _) => t("Refused"),
            (_, true) => t("May be used for training"),
            _ => t("Approved, but not for training"),
        }
    }

    fn used(&self) -> bool {
        self.may_train && self.status != "waiting" && self.status != "rejected"
    }
}

/// `kept` turns true when a version had already learned from an erased one.
fn correction_card(
    c: Correction,
    all: Loaded<Vec<Correction>>,
    kept: RwSignal<bool>,
) -> impl IntoView {
    let id = c.id;
    let may = RwSignal::new(c.may_train);
    let right = RwSignal::new(c.right.clone());
    let editing = RwSignal::new(false);
    let title: String = c
        .prompt
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(90)
        .collect();
    let save = move || {
        let may_train = may.get_untracked();
        async move {
            api::tell(
                "correction-approve",
                json!({"id": id, "may_train": may_train}),
            )
            .await?;
            say(&saved_correction(&[id], may_train));
            all.again();
            Ok(())
        }
    };
    let simple = move |path: &'static str| {
        move || async move {
            api::tell(path, json!({ "id": id })).await?;
            all.again();
            Ok(())
        }
    };
    let forget = move || async move {
        #[derive(Deserialize)]
        struct Gone {
            runs: Vec<String>,
        }
        let gone: Gone = api::call("correction-forget", json!({ "id": id })).await?;
        if !gone.runs.is_empty() {
            kept.set(true);
        }
        all.again();
        Ok(())
    };
    let edit = move || async move {
        let body = json!({"id": id, "right": right.get_untracked()});
        api::tell("correction-edit", body).await?;
        say(&t("Waiting for your review"));
        all.again();
        Ok(())
    };
    let refuse = (c.status != "rejected").then(|| {
        action(
            t("Refuse"),
            title.clone(),
            Look::Quiet,
            simple("correction-reject"),
        )
    });
    let shown = c.right.clone();
    view! {
        <details class="card">
            <summary>
                <span dir="auto">{title.clone()}</span>
                <small>{c.state()}</small>
            </summary>
            {told(when(c.created))}
            <h4>{t("Question")}</h4>
            {rich(&c.prompt)}
            <h4>{t("Wrong answer")}</h4>
            {rich(&c.wrong)}
            <h4>{t("Right answer")}</h4>
            {move || match editing.get() {
                false => rich(&shown).into_any(),
                true => {
                    let id = format!("right-{id}");
                    view! {
                        <textarea
                            id=id
                            class="wide"
                            rows="6"
                            dir="auto"
                            aria-label=t("Right answer")
                            prop:value=right
                            on:input=move |e| right.set(event_target_value(&e))
                        ></textarea>
                        {acts(action(t("Save the answer"), String::new(), Look::Main, edit))}
                    }
                        .into_any()
                }
            }}
            {check(t("My worker may learn from this on this computer"), may)}
            {acts(
                view! {
                    {action(t("Save"), title.clone(), Look::Main, save)}
                    <button
                        type="button"
                        class="quiet"
                        on:click=move |_| editing.update(|e| *e = !*e)
                    >
                        {move || if editing.get() { t("Do not change") } else { t("Change the answer") }}
                    </button>
                    {refuse}
                    {action(
                        t("Erase"),
                        title.clone(),
                        Look::Sure(t("Erase for good?")),
                        forget,
                    )}
                },
            )}
        </details>
    }
}

fn data() -> impl IntoView {
    let all = load(|| api::call::<Vec<Correction>>("corrections", json!({})));
    let kept = RwSignal::new(false);
    let warning = move || {
        kept.get().then(|| {
            look(t(
                "A version already learned from what you erased. It keeps that until you undo or refuse it.",
            ))
        })
    };
    let list = all.show(move |list| {
        if list.is_empty() {
            return empty(t(
                "None yet. Use Correct under an answer, or change a repair in your editor.",
            ))
            .into_any();
        }
        let used = list.iter().filter(|c| c.used()).count();
        let count = tf(
            "{n} of {total} may be used for training. Nothing else is.",
            &[
                ("n", &number(used as f64, 0)),
                ("total", &number(list.len() as f64, 0)),
            ],
        );
        view! {
            {told(count)}
            {list.into_iter().map(|c| correction_card(c, all, kept)).collect_view()}
        }
        .into_any()
    });
    view! { {warning} {list} }
}

#[derive(Clone, Deserialize)]
struct Schedule {
    workers: Vec<Night>,
    running: Option<Running>,
    note: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Night {
    worker: String,
    on: bool,
    at: String,
    until: String,
    next: Option<i64>,
    last: Option<Last>,
    system_entry: bool,
}

#[derive(Clone, Deserialize)]
struct Last {
    at: i64,
    result: String,
    note: Option<String>,
}

#[derive(Clone, Deserialize)]
struct Running {
    worker: String,
    since: i64,
    why: Option<String>,
}

fn night_card(n: Night, idle: bool, all: Loaded<Schedule>) -> impl IntoView {
    let on = RwSignal::new(n.on);
    let (at, until) = (RwSignal::new(n.at.clone()), RwSignal::new(n.until.clone()));
    let worker = n.worker.clone();
    let save = move || {
        let body = json!({"worker": worker, "on": on.get_untracked(), "at": at.get_untracked(),
                          "until": until.get_untracked()});
        async move {
            api::tell("schedule-set", body).await?;
            say(&t("Saved"));
            all.again();
            Ok(())
        }
    };
    let last = n.last.map(|l| {
        let result = match l.result.as_str() {
            "done" => t("Done"),
            "failed" => t("That did not work"),
            _ => t("Started"),
        };
        told(line(&[
            tf("Last time: {time}", &[("time", &when(l.at))]),
            result,
            l.note.map(|n| plain(&n)).unwrap_or_default(),
        ]))
    });
    let next = n
        .next
        .map(|next| told(tf("Next time: {time}", &[("time", &when(next))])));
    let time = |label: String, value: RwSignal<String>| {
        view! {
            <label>
                {label}
                <input
                    type="time"
                    required
                    prop:value=value
                    on:input=move |e| value.set(event_target_value(&e))
                />
            </label>
        }
    };
    let worker = n.worker.clone();
    let now = idle.then(|| {
        action(t("Learn now"), n.worker.clone(), Look::Quiet, move || {
            let body = json!({ "worker": worker });
            async move {
                api::tell("schedule-now", body).await?;
                all.again();
                Ok(())
            }
        })
    });
    card(
        n.worker,
        view! {
            {next}
            {last}
            {n.system_entry.then(|| told(t("The system also starts this by itself.")))}
            {form(
                t("Save"),
                view! {
                    {check(t("Learn at night while Langrad is open"), on)}
                    <div class="line">{time(t("From"), at)} {time(t("Until"), until)}</div>
                },
                save,
            )}
            {acts(now)}
        },
    )
}

fn schedule() -> impl IntoView {
    let all = load(|| api::call::<Schedule>("schedule", json!({})));
    Effect::new(move |_| {
        if all.get().is_some_and(|s| s.running.is_some()) {
            set_timeout(
                move || {
                    if !reading_card() {
                        all.again()
                    }
                },
                Duration::from_secs(10),
            );
        }
    });
    all.show(move |s| {
        let idle = s.running.is_none();
        let running = s.running.map(|r| {
            let text = tf(
                "{name} is learning since {time}.",
                &[("name", &r.worker), ("time", &when(r.since))],
            );
            let cancel = action(t("Stop"), r.worker, Look::Quiet, move || async move {
                api::tell("schedule-cancel", json!({})).await?;
                all.again();
                Ok(())
            });
            view! {
                <div class="card">
                    <p class="live">{text}</p>
                    {r.why.map(|w| told(tf("It waits: {reason}", &[("reason", &w)])))}
                    {told(t("If you stop it, it goes on from its last saved point next time."))}
                    {acts(cancel)}
                </div>
            }
        });
        let none = s.workers.is_empty();
        view! {
            {s.note.map(look)}
            {running}
            {none.then(no_worker)}
            {s.workers.into_iter().map(|n| night_card(n, idle, all)).collect_view()}
        }
    })
}

fn no_worker() -> impl IntoView {
    view! {
        {empty(t("You have no worker yet. Give the first one a name."))}
        {acts(
            view! {
                <button type="button" on:click=move |_| go(Page::Workers, "")>
                    {t("New worker")}
                </button>
            },
        )}
    }
}

/// What a night brought. Older reports lack some fields.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Report {
    started: i64,
    ended: i64,
    learned_from: u64,
    corrections_not_allowed: u64,
    tasks_left_out: u64,
    pauses: Vec<String>,
    old_version: i64,
    new_version: i64,
    old_passed: u64,
    new_passed: u64,
    total: u64,
    newly_fixed: Vec<String>,
    newly_broken: Vec<String>,
    luck: f64,
    verdict: String,
    general: Option<General>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct General {
    old_right: u64,
    new_right: u64,
    total: u64,
    lost: Vec<String>,
    damaged: bool,
}

fn names(title: String, all: Vec<String>) -> Option<impl IntoView> {
    (!all.is_empty()).then(|| {
        view! {
            <h4>{title}</h4>
            <ul>
                {all
                    .into_iter()
                    .map(|n| {
                        let n = n.trim_end_matches(" Reply with only the answer.").to_string();
                        view! { <li dir="auto">{n}</li> }
                    })
                    .collect_view()}
            </ul>
        }
    })
}

fn report_view(r: Report, first: bool) -> impl IntoView {
    let count = |n: u64| number(n as f64, 0);
    let result = match r.verdict.as_str() {
        "better" => t("That is unlikely to be luck."),
        "worse" => t("That is worse, so it was refused."),
        _ => t("The difference could be luck."),
    };
    let tasks = tf(
        "Test tasks solved out of {total}: {before} before, {after} with version {n}.",
        &[
            ("total", &count(r.total)),
            ("before", &count(r.old_passed)),
            ("after", &count(r.new_passed)),
            ("n", &r.new_version),
        ],
    );
    let minutes = (r.ended - r.started).max(0).unsigned_abs().div_ceil(60);
    let mut numbers = vec![
        (t("Minutes"), count(minutes)),
        (t("Learned from"), count(r.learned_from)),
        (
            t("Corrections not allowed for training"),
            count(r.corrections_not_allowed),
        ),
        (
            t("Tasks left out, because a correction holds them"),
            count(r.tasks_left_out),
        ),
        (
            t("Chance that this is only luck"),
            percent(r.luck.clamp(0.0, 1.0)),
        ),
        (t("Compared with"), workers::version_name(r.old_version)),
    ];
    if !r.pauses.is_empty() {
        numbers.push((t("Pauses"), r.pauses.join("; ")));
    }
    let general = r.general.map(|g| {
        let text = tf(
            "General questions right out of {total}: {before} before, {after} now.",
            &[
                ("total", &count(g.total)),
                ("before", &count(g.old_right)),
                ("after", &count(g.new_right)),
            ],
        );
        let warn = g
            .damaged
            .then(|| look(t("This training made other answers worse.")));
        view! {
            {told(text)}
            {warn}
            {names(t("Questions it no longer answers right"), g.lost)}
        }
    });
    view! {
        <details class="card" open=first>
            <summary>
                <span>{when(r.ended)}</span>
                <small>{workers::version_name(r.new_version)}</small>
            </summary>
            <p>{tasks} " " {result}</p>
            {names(t("Failed now, solved before"), r.newly_broken)}
            {names(t("Solved now, failed before"), r.newly_fixed)}
            {general}
            {facts(numbers)}
        </details>
    }
}

/// Save a version for other programs, in a new folder.
fn export(worker: String, using: i64) -> impl IntoView {
    let path = RwSignal::new(String::new());
    let done = RwSignal::new(String::new());
    let save = move || {
        let body = json!({"worker": worker, "path": path.get_untracked().trim()});
        async move {
            #[derive(Deserialize)]
            struct Saved {
                path: String,
                bytes: u64,
            }
            done.set(t("Saving. This can take a minute."));
            let saved = api::call::<Saved>("version-export", body).await;
            done.set(String::new());
            let saved = saved?;
            let text = tf(
                "Saved in {path} ({size}).",
                &[
                    ("path", &saved.path),
                    ("size", &crate::words::size(saved.bytes)),
                ],
            );
            say(&text);
            done.set(text);
            Ok(())
        }
    };
    view! {
        <details>
            <summary>{tf("Export {name}", &[("name", &workers::version_name(using))])}</summary>
            {told(
                t(
                    "Saves the model with what it learned as a GGUF file for Ollama, llama.cpp and similar programs. The licence of the model still holds.",
                ),
            )}
            {form(
                t("Export"),
                view! {
                    <label>
                        {t("New folder, whole path")} <input
                            dir="ltr"
                            required
                            spellcheck="false"
                            prop:value=path
                            on:input=move |e| path.set(event_target_value(&e))
                        />
                    </label>
                },
                save,
            )}
            {move || Some(done.get()).filter(|d| !d.is_empty()).map(told)}
        </details>
    }
}

fn worker_part(app: App, w: workers::Worker, again: Callback<()>) -> impl IntoView {
    let name = w.name.clone();
    let reports = load(move || {
        let body = json!({ "worker": name });
        async move { api::call::<Vec<Report>>("reports", body).await }
    });
    let list = workers::versions(&w, again);
    let correct = {
        let name = w.name.clone();
        move |_| {
            app.who.set(format!("worker:{name}"));
            go(Page::Chat, "");
        }
    };
    view! {
        {card(
            w.name.clone(),
            view! {
                {list}
                {export(w.name.clone(), w.using)}
                {acts(
                    view! {
                        <button type="button" class="quiet" on:click=correct>
                            {t("Chat and correct")}
                        </button>
                    },
                )}
            },
        )}
        {reports
            .show(|all| {
                if all.is_empty() {
                    return empty(t("No morning report yet. It appears after the first night."))
                        .into_any();
                }
                all.into_iter()
                    .enumerate()
                    .map(|(i, r)| report_view(r, i == 0))
                    .collect_view()
                    .into_any()
            })}
    }
}

fn results() -> impl IntoView {
    let app = app();
    let all = workers::workers();
    let again = Callback::new(move |()| {
        all.again();
        spawn_local(async move {
            if let Err(Problem { text, .. }) = app.refresh().await {
                trouble(&text);
            }
        });
    });
    all.show(move |list| {
        if list.is_empty() {
            return no_worker().into_any();
        }
        list.into_iter()
            .map(|w| worker_part(app, w, again))
            .collect_view()
            .into_any()
    })
}

pub fn page() -> impl IntoView {
    view! {
        {intro(
            t("Learning center"),
            t(
                "A worker learns only from corrections you allow. You choose which version it uses, and can always go back.",
            ),
        )}
        <h2>{t("Morning reports and versions")}</h2>
        {results()}
        <h2>{t("Corrections")}</h2>
        {data()}
        {repairs()
            .then(|| {
                view! {
                    <h2>{t("Nights")}</h2>
                    {schedule()}
                    <h2>{t("Limits for training")}</h2>
                    {limits()}
                }
            })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_of_older_versions_are_read() {
        let r: Report = serde_json::from_value(json!({"learned_from": 3, "verdict": "worse",
            "new_version": 2, "total": 60, "luck": 0.4, "unknown": 1}))
        .unwrap();
        assert_eq!((r.learned_from, r.new_version), (3, 2));
        assert!(r.general.is_none() && r.newly_broken.is_empty());
    }

    #[test]
    fn only_allowed_corrections_count_as_training_data() {
        let c = |status: &str, may_train| Correction {
            id: 1,
            created: 0,
            status: status.into(),
            may_train,
            prompt: String::new(),
            wrong: String::new(),
            right: String::new(),
        };
        assert!(c("approved", true).used());
        assert!(!c("approved", false).used());
        assert!(!c("waiting", true).used());
        assert!(!c("rejected", true).used());
    }
}

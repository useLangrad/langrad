//! The worker room: give a job, see what the worker may do, watch it, decide
//! about the result, and correct it.

mod team;

use crate::{
    api,
    parts::*,
    shell::{App, app},
    words::{mark, plain, repairs, t, tf, worker_name},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, PartialEq, Deserialize)]
pub struct Change {
    pub id: i64,
    pub state: String,
    pub file: String,
    pub function: String,
    pub workspace: String,
    pub worker: String,
    /// Tests that pass now
    pub fixed: Vec<String>,
    pub remaining: Vec<String>,
    pub diff: String,
    /// Things to look at before saying yes
    pub doubts: Vec<String>,
    /// Approves exactly this change
    pub approval: String,
}

#[derive(Clone, PartialEq)]
enum End {
    Change(Box<Change>),
    /// Nothing went wrong, but there is nothing to decide
    Told(String),
    Failed(String),
}

/// The job in the room. It goes on while other pages are open.
#[derive(Clone, Copy)]
pub struct Room {
    folder: RwSignal<String>,
    goal: RwSignal<String>,
    working: RwSignal<bool>,
    steps: RwSignal<Vec<String>>,
    end: RwSignal<Option<End>>,
    team: team::Team,
}

/// The model is asked in English, whatever the page shows.
const USUAL: &str = "Fix the failing tests";

impl Room {
    pub fn new() -> Self {
        Self {
            folder: RwSignal::new(String::new()),
            goal: RwSignal::new(t(USUAL)),
            working: RwSignal::new(false),
            steps: RwSignal::new(Vec::new()),
            end: RwSignal::new(None),
            team: team::Team::new(),
        }
    }
}

fn goal(room: Room) -> String {
    let goal = room.goal.get_untracked();
    if goal == t(USUAL) { USUAL.into() } else { goal }
}

fn start(app: App) {
    let room = app.room;
    if app.busy.get_untracked() {
        let busy = t("Your worker is still busy with something else.");
        room.end.set(Some(End::Failed(busy)));
        return;
    }
    app.busy.set(true);
    room.working.set(true);
    room.steps.set(Vec::new());
    room.end.set(None);
    let body = json!({"who": app.who.get_untracked(), "workspace": room.folder.get_untracked(), "goal": goal(room)});
    spawn_local(async move {
        let end = api::stream("repair", body, move |line| {
            if line["loading"].as_bool() == Some(true) {
                room.steps.update(|s| s.push(t("Starting the model")));
            }
            if let Some(step) = line["step"].as_str() {
                room.steps.update(|s| s.push(plain(step.trim())));
            }
        })
        .await;
        let stopped = || End::Told(t("Stopped. Your project was not changed."));
        let end = match end {
            Ok(last) => match serde_json::from_value::<Change>(last["change"].clone()) {
                Ok(change) => End::Change(Box::new(change)),
                Err(_) if last["nothing_fails"].as_bool() == Some(true) => {
                    End::Told(t("All tests already pass, so there is nothing to repair."))
                }
                Err(_) => match last["gave_up"].as_str() {
                    Some("it was stopped") => stopped(),
                    why => End::Failed(tf(
                        "No repair found: {reason}. Your project was not changed.",
                        &[("reason", &plain(why.unwrap_or_default()))],
                    )),
                },
            },
            Err(p) if p.cause == "stopped" => stopped(),
            Err(p) if p.cause == "interrupted" => {
                End::Failed(t("The work was interrupted. Your project was not changed."))
            }
            Err(p) => End::Failed(p.text),
        };
        say(&match &end {
            End::Change(c) => format!("{}: {}", c.function, state_name(&c.state)),
            End::Told(text) | End::Failed(text) => text.clone(),
        });
        room.end.set(Some(end));
        room.working.set(false);
        app.busy.set(false);
    });
}

fn state_name(state: &str) -> String {
    t(match state {
        "proposed" => mark("Waiting for you"),
        "applying" => mark("Partly applied"),
        "applied" => mark("In use"),
        "undone" => mark("Undone"),
        "rejected" => mark("Refused"),
        other => return other.into(),
    })
}

fn tests(all: &[String]) -> String {
    let names: Vec<_> = all
        .iter()
        .map(|t| t.rsplit(' ').next().unwrap_or(t))
        .collect();
    names.join(", ")
}

/// A change with its buttons. It draws itself again after a decision.
pub fn change_card(first: Change) -> impl IntoView {
    let change = RwSignal::new(first);
    move || {
        let c = change.get();
        let decide = |name: String, path: &'static str, look: Look, approval: Option<String>| {
            let id = c.id;
            action(name, c.function.clone(), look, move || {
                let mut body = json!({ "change": id });
                if let Some(code) = &approval {
                    body["approval"] = json!(code);
                }
                async move {
                    let now: Change = api::call(path, body).await?;
                    say(&state_name(&now.state));
                    change.set(now);
                    focus(&format!("change-{id}"));
                    Ok(())
                }
            })
        };
        let yes = Some(c.approval.clone());
        let buttons = match c.state.as_str() {
            "proposed" => view! {
                {decide(t("Use this change"), "apply", Look::Main, yes)}
                {decide(t("Refuse"), "reject", Look::Quiet, None)}
            }
            .into_any(),
            "applying" => view! {
                {decide(t("Finish"), "apply", Look::Main, yes)}
                {decide(t("Undo"), "undo", Look::Quiet, None)}
            }
            .into_any(),
            "applied" => decide(t("Undo"), "undo", Look::Quiet, None).into_any(),
            _ => ().into_any(),
        };
        let remaining = (!c.remaining.is_empty()).then(|| {
            let text = tf("Still fails: {tests}", &[("tests", &tests(&c.remaining))]);
            view! { <p class="told wrong">{text}</p> }
        });
        let doubts: Vec<_> = c
            .doubts
            .iter()
            .map(|d| {
                let text = plain(d).replace('`', "");
                look(tf("Look at this: {text}", &[("text", &text)]))
            })
            .collect();
        view! {
            <article
                class="card"
                id=format!("change-{}", c.id)
                tabindex="-1"
                aria-label=c.function.clone()
            >
                <h3>
                    <code>{c.function.clone()}</code>
                    " · "
                    <bdi>{c.file.clone()}</bdi>
                </h3>
                {told(line(&[state_name(&c.state), worker_name(&c.worker), c.workspace.clone()]))}
                {diff(c.file.clone(), &c.diff)}
                {told(
                    tf("Now passes in the closed copy: {tests}", &[("tests", &tests(&c.fixed))]),
                )}
                {remaining}
                {doubts}
                {acts(buttons)}
                {(c.state == "applied").then(|| better(c.id))}
            </article>
        }
    }
}

/// After the user wrote a better version by hand.
fn better(id: i64) -> impl IntoView {
    let may = RwSignal::new(false);
    let done = RwSignal::new(String::new());
    let save = move || {
        let body = json!({"change": id, "may_train": may.get_untracked()});
        async move {
            #[derive(Deserialize)]
            struct Saved {
                ids: Vec<i64>,
            }
            let saved: Saved = api::call("learn", body).await?;
            let text = match saved.ids.is_empty() {
                true => t(
                    "Your project still has the worker's version, so there is nothing to correct.",
                ),
                false => saved_correction(&saved.ids, may.get_untracked()),
            };
            say(&text);
            done.set(text);
            Ok(())
        }
    };
    view! {
        <details>
            <summary>{t("I wrote a better version")}</summary>
            {told(
                t(
                    "Change the function in your editor first. Langrad then compares it with the worker's version.",
                ),
            )}
            {check(t("My worker may learn from this on this computer"), may)}
            {action(t("Save my version as a correction"), String::new(), Look::Main, save)}
            {move || Some(done.get()).filter(|d| !d.is_empty()).map(told)}
        </details>
    }
}

/// What is said after corrections were saved.
pub fn saved_correction(ids: &[i64], may_train: bool) -> String {
    let numbers: Vec<_> = ids.iter().map(|n| n.to_string()).collect();
    let next = if may_train {
        t("Your worker may use it the next time it trains.")
    } else {
        t("It will not be used for training.")
    };
    let saved = tf("Correction {n} is saved.", &[("n", &numbers.join(", "))]);
    format!("{saved} {next}")
}

/// What a worker does by itself, and what waits for a yes.
fn tools() -> impl IntoView {
    facts(vec![
        (
            t("By itself"),
            t(
                "Copy the project without secrets, run its tests in the closed copy, ask the model on this computer",
            ),
        ),
        (t("Only after your yes"), t("Change files of your project")),
        (
            t("Never"),
            t("Use the internet, read other folders, send, publish or pay"),
        ),
    ])
}

fn job() -> impl IntoView {
    let app = app();
    let room = app.room;
    let choose = move || async move {
        let r: serde_json::Value = api::call("folder", json!({})).await?;
        if let Some(path) = r["path"].as_str() {
            room.folder.set(path.into());
            focus("folder");
        }
        Ok(())
    };
    let submit = move |e: web_sys::SubmitEvent| {
        e.prevent_default();
        if room.folder.get_untracked().trim().is_empty() {
            focus("folder");
        } else if !room.working.get_untracked() {
            start(app);
        }
    };
    view! {
        <form class="job" on:submit=submit>
            <label for="folder">{t("Folder of the Rust project")}</label>
            <div class="line">
                <input
                    id="folder"
                    dir="ltr"
                    spellcheck="false"
                    placeholder="/Users/you/my-project"
                    prop:value=room.folder
                    on:input=move |e| room.folder.set(event_target_value(&e))
                />
                {action(t("Choose"), t("Folder of the Rust project"), Look::Quiet, choose)}
            </div>
            {field(
                "goal",
                t("What should be done? Functions you name are tried first"),
                room.goal,
            )}
            <button disabled=move || app.busy.get()>
                {move || {
                    if room.end.get().is_some() { t("Try again") } else { t("Start") }
                }}
            </button>
        </form>
        {move || {
            room.working
                .get()
                .then(|| {
                    acts(
                        action(t("Stop"), String::new(), Look::Quiet, || async {
                            api::stop().await;
                            Ok(())
                        }),
                    )
                })
        }}
        <ol class="steps" aria-live="polite">
            {move || {
                let steps = room.steps.get();
                let last = steps.len();
                let working = room.working.get();
                steps
                    .into_iter()
                    .enumerate()
                    .map(|(i, step)| {
                        view! { <li class:live=working && i + 1 == last>{step}</li> }
                    })
                    .collect_view()
            }}
        </ol>
        {move || {
            room.end
                .get()
                .map(|end| match end {
                    End::Change(c) => change_card(*c).into_any(),
                    End::Told(text) => told(text).into_any(),
                    End::Failed(text) => {
                        view! {
                            <p class="told wrong" role="alert">
                                {text}
                            </p>
                        }
                            .into_any()
                    }
                })
        }}
    }
}

pub fn page() -> impl IntoView {
    if !repairs() {
        return empty(t("Repairing code does not work on this computer.")).into_any();
    }
    let room = app().room;
    // Read again after each job, so that its change moves into the list later.
    let changes = load(move || {
        room.working.track();
        api::call::<Vec<Change>>("changes", json!({}))
    });
    view! {
        {intro(
            t("Repair a project"),
            t(
                "Your worker works in a closed copy, without internet. Your project changes only when you say yes.",
            ),
        )}
        {tools()}
        {job()}
        {team::view()}
        <h2>{t("Earlier changes")}</h2>
        {changes
            .show(move |all| {
                let shown = match room.end.get() {
                    Some(End::Change(c)) => Some(c.id),
                    _ => None,
                };
                let all: Vec<_> = all.into_iter().filter(|c| Some(c.id) != shown).collect();
                if all.is_empty() {
                    return empty(t("No changes yet. A repair will be listed here.")).into_any();
                }
                all.into_iter().map(change_card).collect_view().into_any()
            })}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_from_the_server_is_read() {
        let sent = json!({"id": 3, "state": "proposed", "file": "src/lib.rs", "function": "f", "workspace": "/p",
            "worker": "w (version 2)", "fixed": ["test a::b"], "remaining": [], "diff": "", "doubts": [], "approval": "x"});
        let c: Change = serde_json::from_value(sent).unwrap();
        assert_eq!(tests(&c.fixed), "a::b");
        assert_eq!(state_name("proposed"), "Waiting for you");
        assert_eq!(state_name("other"), "other");
        assert!(saved_correction(&[1, 2], false).contains("1, 2"));
    }
}

//! Several workers on one job: who takes part, the plan, how far each step
//! is, and what waits for a yes.

use super::{Change, change_card};
use crate::{
    api::{self, Problem},
    pages::workers::{Worker, workers},
    parts::*,
    shell::{App, app},
    words::{mark, number, plain, t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, PartialEq, Deserialize)]
struct Run {
    id: String,
    goal: String,
    workspace: String,
    allowed: Vec<String>,
    budget: Budget,
    state: String,
    paused: bool,
    created: i64,
}

#[derive(Clone, PartialEq, Deserialize)]
struct Budget {
    seconds: u64,
    tokens: u64,
    tool_calls: u32,
}

#[derive(Clone, PartialEq, Deserialize)]
struct Step {
    id: String,
    role: String,
    worker: String,
    goal: String,
    allowed: Vec<String>,
    most_attempts: u32,
    state: String,
    attempt: u32,
    complaint: Option<String>,
    output: Option<String>,
}

#[derive(Clone, PartialEq, Deserialize)]
struct Approval {
    id: String,
    action: String,
    /// All that the answer is about
    subject: String,
    expires: i64,
    state: String,
    /// Approves exactly this action
    code: String,
}

#[derive(Clone, PartialEq, Deserialize)]
struct Whole {
    run: Run,
    steps: Vec<Step>,
    used: Budget,
    #[serde(default)]
    approvals: Vec<Approval>,
    /// What the run proposed, if it did
    #[serde(default)]
    change: Option<Change>,
}

fn over(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "cancelled" | "timed_out")
}

fn state_name(state: &str, paused: bool) -> String {
    if paused && !over(state) {
        return t("Paused");
    }
    t(match state {
        "queued" => mark("Not started"),
        "leased" | "executing" => mark("Working"),
        "verifying" => mark("Being checked"),
        "waiting_for_approval" => mark("Waiting for you"),
        "completed" => mark("Done"),
        "failed" => mark("That did not work"),
        "cancelled" => mark("Ended"),
        "timed_out" => mark("Out of time"),
        other => return other.replace('_', " "),
    })
}

fn role_name(role: &str) -> String {
    t(match role {
        "research" => mark("Finds the place"),
        "developer" => mark("Repairs"),
        "security" => mark("Checks safety"),
        "execution" => mark("Carries out"),
        other => return other.into(),
    })
}

fn action_name(action: &str) -> String {
    t(match action {
        "copy project" => mark("Copy the project"),
        "run tests" => mark("Run the tests"),
        "ask model" => mark("Ask the model"),
        "undo" => mark("Undo"),
        "change project" => mark("Change the project"),
        "delete" => mark("Delete"),
        "send" => mark("Send"),
        "publish" => mark("Publish"),
        "pay" => mark("Pay"),
        other => return other.into(),
    })
}

fn actions(all: &[String]) -> String {
    let all: Vec<_> = all.iter().map(|a| action_name(a)).collect();
    all.join(", ")
}

/// What the team form holds. It stays while other pages are open.
#[derive(Clone, Copy)]
pub struct Team {
    with: RwSignal<Vec<String>>,
    research: RwSignal<String>,
    security: RwSignal<String>,
    mode: RwSignal<String>,
    minutes: RwSignal<String>,
    /// The run on screen
    shown: RwSignal<String>,
    failed: RwSignal<Option<Problem>>,
    told: RwSignal<String>,
    /// Counts up when a run ended or said something
    news: RwSignal<u32>,
}

impl Team {
    pub fn new() -> Self {
        Self {
            with: RwSignal::new(Vec::new()),
            research: RwSignal::new(String::new()),
            security: RwSignal::new(String::new()),
            mode: RwSignal::new("auto".into()),
            minutes: RwSignal::new("20".into()),
            shown: RwSignal::new(String::new()),
            failed: RwSignal::new(None),
            told: RwSignal::new(String::new()),
            news: RwSignal::new(0),
        }
    }
}

/// `team-start` or `team-resume`. Both go on while other pages are open.
fn work(app: App, path: &'static str, body: Value) {
    let team = app.room.team;
    if app.busy.get_untracked() {
        team.failed
            .set(Some(Problem::failed("Your worker is still busy")));
        return;
    }
    app.busy.set(true);
    team.failed.set(None);
    team.told.set(t("Starting the model"));
    spawn_local(async move {
        let end = api::stream(path, body, move |line| {
            if let Some(run) = line["run"].as_str() {
                team.shown.set(run.into());
            }
            if let Some(step) = line["step"].as_str() {
                team.told.set(plain(step));
            }
            team.news.update(|n| *n += 1);
        })
        .await;
        team.told.set(match &end {
            Ok(last) => match last["result"].as_str().unwrap_or_default() {
                "proposed" => t("A repair is ready. Look at it, then decide."),
                "partly" => t("A repair is ready, but some tests still fail."),
                "nothing_fails" => t("All tests already pass, so there is nothing to repair."),
                "stopped" => t("Paused. You can continue within a week."),
                "ended" => t("Stopped. Your project was not changed."),
                _ => tf(
                    "No repair found: {reason}. Your project was not changed.",
                    &[("reason", &plain(last["why"].as_str().unwrap_or_default()))],
                ),
            },
            Err(_) => String::new(),
        });
        say(&team.told.get_untracked());
        team.failed.set(end.err());
        app.busy.set(false);
        team.news.update(|n| *n += 1);
    });
}

fn members(app: App, all: Vec<Worker>) -> impl IntoView {
    let team = app.room.team;
    move || {
        let who = app.who.get();
        let lead = who.strip_prefix("worker:").unwrap_or_default();
        let Some(model) = all.iter().find(|w| w.name == lead).map(|w| w.model.clone()) else {
            return empty(t(
                "Choose one of your workers above. It leads the team; a model alone cannot.",
            ))
            .into_any();
        };
        // A team shares one model in memory.
        let others: Vec<_> = all
            .iter()
            .filter(|w| w.name != lead && w.model == model)
            .map(|w| w.name.clone())
            .collect();
        if others.is_empty() {
            return empty(tf(
                "A team needs another worker that starts from {model}.",
                &[("model", &model)],
            ))
            .into_any();
        }
        let mut one = vec![(String::new(), t("Nobody"))];
        one.extend(others.iter().map(|n| (n.clone(), n.clone())));
        let boxes: Vec<_> = others
            .into_iter()
            .map(|name| {
                let on = RwSignal::new(team.with.get_untracked().contains(&name));
                let label = name.clone();
                Effect::new(move |_| {
                    let on = on.get();
                    team.with.update(|all| {
                        all.retain(|n| *n != name);
                        if on {
                            all.push(name.clone());
                        }
                    });
                });
                check(label, on)
            })
            .collect();
        view! {
            <fieldset>
                <legend>{t("Also proposes repairs")}</legend>
                {boxes}
            </fieldset>
            {choice("team-research", t("Finds the place"), one.clone(), team.research)}
            {choice("team-security", t("Checks safety"), one, team.security)}
        }
        .into_any()
    }
}

fn begin() -> impl IntoView {
    let app = app();
    let room = app.room;
    let team = room.team;
    let modes = vec![
        (
            "auto".into(),
            t("The team only where it has proven better than one worker"),
        ),
        ("team".into(), t("Always the team")),
        ("alone".into(), t("One worker")),
    ];
    let start = move || async move {
        if room.folder.get_untracked().trim().is_empty() {
            focus("folder");
            return Ok(());
        }
        let who = app.who.get_untracked();
        let Some(worker) = who.strip_prefix("worker:") else {
            return Err(Problem::failed("choose a worker or a model"));
        };
        let minutes: u64 = team
            .minutes
            .get_untracked()
            .trim()
            .parse()
            .ok()
            .filter(|m| (1..=1440).contains(m))
            .ok_or_else(|| Problem {
                text: t("Give a number of minutes from 1 to 1440."),
                ..Problem::failed("minutes")
            })?;
        // A worker can have changed since it was chosen here.
        let other = |name: String| Some(name).filter(|n| !n.is_empty() && n != worker);
        let with: Vec<_> = team
            .with
            .get_untracked()
            .into_iter()
            .filter_map(other)
            .collect();
        let body = json!({"worker": worker, "with": with,
            "research": other(team.research.get_untracked()), "security": other(team.security.get_untracked()),
            "workspace": room.folder.get_untracked().trim(), "goal": super::goal(room),
            "mode": team.mode.get_untracked(), "minutes": minutes});
        work(app, "team-start", body);
        Ok(())
    };
    let all = workers();
    view! {
        {told(
            t(
                "One worker leads, others propose repairs, and every repair is tested before you see it. The folder and the goal are those above.",
            ),
        )}
        {form(
            t("Start the team"),
            view! {
                {all.show(move |all| members(app, all))}
                {choice("team-mode", t("Who works"), modes, team.mode)}
                {field("team-minutes", t("Most minutes"), team.minutes)}
            },
            start,
        )}
    }
}

fn step_view(s: Step) -> impl IntoView {
    let now = matches!(s.state.as_str(), "leased" | "executing" | "verifying");
    let tries = (s.attempt > 0).then(|| {
        tf(
            "try {n} of {total}",
            &[("n", &s.attempt), ("total", &s.most_attempts)],
        )
    });
    let about = line(&[
        role_name(&s.role),
        s.worker,
        state_name(&s.state, false),
        tries.unwrap_or_default(),
    ]);
    let wrong = s
        .complaint
        .map(|c| look(tf("The check found: {text}", &[("text", &c)])));
    let output = s.output.map(|o| {
        view! {
            <details>
                <summary>{t("What it wrote")}</summary>
                {rich(&o)}
            </details>
        }
    });
    view! {
        <li class="step">
            <span class:live=now dir="auto">
                {s.goal}
            </span>
            {told(about)}
            {told(tf("May: {actions}", &[("actions", &actions(&s.allowed))]))}
            {wrong}
            {output}
        </li>
    }
}

fn approval_card(a: Approval, again: Callback<()>) -> impl IntoView {
    let decide = |name: String, path: &'static str, look: Look| {
        let body = json!({"approval": a.id, "code": a.code});
        action(name, a.subject.clone(), look, move || {
            let body = body.clone();
            async move {
                api::tell(path, body).await?;
                again.run(());
                Ok(())
            }
        })
    };
    let buttons = view! {
        {decide(t("Allow"), "team-approve", Look::Main)}
        {decide(t("Refuse"), "team-deny", Look::Quiet)}
    };
    card(
        tf(
            "{name} waits for your yes",
            &[("name", &action_name(&a.action))],
        ),
        view! {
            <p dir="auto">{a.subject.clone()}</p>
            {told(tf("Answer before {time}. After that it counts as no.", &[("time", &when(a.expires))]))}
            {acts(buttons)}
        },
    )
}

fn whole(app: App, w: Whole, again: Callback<()>) -> impl IntoView {
    let (room, team) = (app.room, app.room.team);
    let id = w.run.id.clone();
    let done = over(&w.run.state);
    let stop = |name: String, look: Look, end: bool| {
        let body = json!({"run": id, "end": end});
        action(name, String::new(), look, move || {
            let body = body.clone();
            async move {
                api::tell("team-stop", body).await?;
                say(&t("It stops after the present step."));
                again.run(());
                Ok(())
            }
        })
    };
    let end = || stop(t("End"), Look::Sure(t("End this run for good?")), true);
    let resume = {
        let id = id.clone();
        action(t("Continue"), String::new(), Look::Main, move || {
            work(app, "team-resume", json!({ "run": id }));
            async { Ok(()) }
        })
    };
    let edit = {
        let run = w.run.clone();
        action(
            t("Change the job and start again"),
            String::new(),
            Look::Quiet,
            move || {
                room.folder.set(run.workspace.clone());
                room.goal.set(run.goal.clone());
                team.shown.set(String::new());
                focus("goal");
                async { Ok(()) }
            },
        )
    };
    let buttons = if done {
        edit.into_any()
    } else if w.run.paused || !app.busy.get_untracked() {
        view! { {resume} {end()} {edit} }.into_any()
    } else {
        view! { {stop(t("Pause"), Look::Main, false)} {end()} }.into_any()
    };
    let count = |n: u64| number(n as f64, 0);
    let used = vec![
        (t("State"), state_name(&w.run.state, w.run.paused)),
        (t("Project"), w.run.workspace.clone()),
        (t("Started"), when(w.run.created)),
        (t("May do"), actions(&w.run.allowed)),
        (
            t("Minutes used"),
            tf(
                "{n} of {total}",
                &[
                    ("n", &count(w.used.seconds.div_ceil(60))),
                    ("total", &count(w.run.budget.seconds / 60)),
                ],
            ),
        ),
        (
            t("Tokens used"),
            tf(
                "{n} of {total}",
                &[
                    ("n", &count(w.used.tokens)),
                    ("total", &count(w.run.budget.tokens)),
                ],
            ),
        ),
        (
            t("Tests and questions used"),
            tf(
                "{n} of {total}",
                &[
                    ("n", &count(w.used.tool_calls.into())),
                    ("total", &count(w.run.budget.tool_calls.into())),
                ],
            ),
        ),
    ];
    let plan = if w.steps.is_empty() {
        told(t("There is no plan yet.")).into_any()
    } else {
        view! { <ol class="plan">{w.steps.into_iter().map(step_view).collect_view()}</ol> }
            .into_any()
    };
    let asks: Vec<_> = w
        .approvals
        .into_iter()
        .filter(|a| a.state == "waiting")
        .map(|a| approval_card(a, again))
        .collect();
    view! {
        {asks}
        {card(
            w.run.goal,
            view! {
                {facts(used)}
                <h4>{t("Plan")}</h4>
                {plan}
                {acts(buttons)}
            },
        )}
        {w.change.map(change_card)}
    }
}

pub fn view() -> impl IntoView {
    let app = app();
    let team = app.room.team;
    let runs = load(move || {
        team.news.track();
        api::call::<Vec<Run>>("team-runs", json!({}))
    });
    let one = load(move || {
        team.news.track();
        let id = team.shown.get();
        async move {
            match id.is_empty() {
                true => Ok(None),
                false => api::call::<Option<Whole>>("team-run", json!({ "run": id })).await,
            }
        }
    });
    // Steps end without a message of their own.
    if let Ok(timer) = set_interval_with_handle(
        move || {
            if app.busy.get_untracked() && !reading_card() {
                one.again()
            }
        },
        Duration::from_secs(3),
    ) {
        on_cleanup(move || timer.clear());
    }
    let again = Callback::new(move |()| {
        one.again();
        runs.again();
    });
    view! {
        <details>
            <summary>{t("Work with a team")}</summary>
            {begin()}
        </details>
        <p class="told" role="status">
            {team.told}
        </p>
        {move || {
            team.failed
                .get()
                .map(|p| {
                    view! {
                        <p class="told wrong" role="alert">
                            {p.text}
                        </p>
                    }
                })
        }}
        {one.show(move |w| w.map(|w| whole(app, w, again)))}
        {runs
            .show(move |all| {
                (!all.is_empty())
                    .then(|| {
                        let rows: Vec<_> = all
                            .into_iter()
                            .map(|r| {
                                let about = line(
                                    &[state_name(&r.state, r.paused), when(r.created), r.workspace],
                                );
                                view! {
                                    <li>
                                        <button
                                            type="button"
                                            class="idea"
                                            on:click=move |_| team.shown.set(r.id.clone())
                                        >
                                            {r.goal}
                                            <small>{about}</small>
                                        </button>
                                    </li>
                                }
                            })
                            .collect();
                        view! {
                            <h2>{t("Earlier team runs")}</h2>
                            <ul class="runs">{rows}</ul>
                        }
                    })
            })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_run_that_ended_is_not_paused() {
        assert_eq!(state_name("executing", true), "Paused");
        assert_eq!(state_name("completed", true), "Done");
        assert_eq!(state_name("something_new", false), "something new");
        assert!(over("timed_out") && !over("waiting_for_approval"));
    }
}

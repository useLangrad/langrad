//! Using the own computer from a browser on another device. All work stays on
//! that computer; this page asks and shows.

#[path = "../remote.rs"]
mod way;

use super::chat::{Live, Turn, mine, writing};
use crate::{
    api::{self, Problem},
    parts::*,
    shell::{Place, Who, app},
    words::{t, tf, when, worker_name},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use wasm_bindgen_futures::spawn_local;
use way::{State, Trouble};

/// What is on screen while connected.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Chat,
    Work,
    Status,
}

#[derive(Clone, Copy)]
struct Far {
    state: RwSignal<State>,
    /// What the user calls the computer
    computer: RwSignal<String>,
    relay: RwSignal<String>,
    /// Whether an earlier pairing is kept in this browser
    known: RwSignal<bool>,
    all: RwSignal<Vec<Who>>,
    who: RwSignal<String>,
    /// The computer works for this page
    busy: RwSignal<bool>,
}

pub fn page() -> impl IntoView {
    if api::connected() {
        return at_the_computer().into_any();
    }
    let app = app();
    let far = Far {
        state: RwSignal::new(State::Loading),
        computer: RwSignal::new(String::new()),
        relay: RwSignal::new(way::built_in_relay().unwrap_or_default()),
        known: RwSignal::new(false),
        all: RwSignal::new(Vec::new()),
        who: RwSignal::new(String::new()),
        busy: RwSignal::new(false),
    };
    // The line above the page always says where work is done.
    Effect::new(move |_| {
        app.place.set(match far.state.get() {
            State::Open { .. } => Place::Paired(far.computer.get()),
            _ => Place::Nowhere,
        });
    });
    on_cleanup(way::leave);
    spawn_local(reconnect(far));
    let shown = Memo::new(move |_| far.state.get());
    view! { {move || draw(far, shown.get())} }.into_any()
}

fn at_the_computer() -> impl IntoView {
    view! {
        {intro(
            t("Use this computer from elsewhere"),
            t("Open Langrad's page in the browser of your phone or another computer. It shows and starts work, and everything still runs here."),
        )}
        <p>
            <a class="link" href="#/devices">
                {t("Pair a browser")}
            </a>
        </p>
    }
}

fn draw(far: Far, state: State) -> AnyView {
    match state {
        State::Loading => loading().into_any(),
        State::Start(why) => start(far, why).into_any(),
        State::Connecting => view! {
            <p class="told live" role="status">
                {t("Connecting to your computer…")}
            </p>
            {acts(stop_trying(far))}
        }
        .into_any(),
        State::Compare(number) => compare(far, number).into_any(),
        State::Open { work, kept } => connected(far, work, kept).into_any(),
        State::Waiting(why, until) => waiting(far, why, until).into_any(),
    }
}

/// What happened, and what helps.
fn words(why: Trouble) -> (String, String) {
    match why {
        Trouble::Code => (
            t("This code does not work"),
            t(
                "It is wrong, was already used, or is older than five minutes. Make a new one on the computer.",
            ),
        ),
        Trouble::Refused => (
            t("Refused at the computer"),
            t(
                "Nobody has access through this browser. If that was a mistake, start again with a new code.",
            ),
        ),
        Trouble::Revoked => (
            t("This browser no longer has access"),
            t("It was removed at the computer. To use it again, pair it with a new code."),
        ),
        Trouble::Expired => (
            t("The access has expired"),
            t("This browser was not used for 30 days. Pair it again with a new code."),
        ),
        Trouble::ComputerOff => (
            t("Your computer cannot be reached"),
            t(
                "It is off, asleep or offline, or Langrad is not open there. Work that was saved is not lost.",
            ),
        ),
        Trouble::Relay => (
            t("The relay cannot be reached"),
            t("Check the internet connection of this device. Your computer goes on working."),
        ),
        Trouble::Origin => (
            t("The relay does not accept this page"),
            t("Open the page from the address that belongs to this relay."),
        ),
        Trouble::Throttled => (t("Too many at once"), t("Wait a moment, then try again.")),
        Trouble::Broken => (
            t("The connection was ended for safety"),
            t(
                "Something arrived that your computer did not send in this form. If it happens again, do not use this relay.",
            ),
        ),
        Trouble::Lost | Trouble::Renew => (
            t("The connection was lost"),
            t("Your work is kept. Try again when it is back."),
        ),
    }
}

fn trouble_box(why: Trouble) -> impl IntoView {
    let (title, text) = words(why);
    view! {
        <div class="problem" role="alert">
            <strong>{title}</strong>
            <p>{text}</p>
        </div>
    }
}

fn show(far: Far) -> impl Fn(State) + 'static {
    move |state| {
        if matches!(state, State::Open { .. }) {
            far.known.try_set(true);
            say(&t("Connected to your computer."));
        }
        if matches!(
            state,
            State::Start(Some(Trouble::Revoked | Trouble::Expired))
        ) {
            far.known.try_set(false);
        }
        far.state.try_set(state);
    }
}

/// Use what an earlier visit paired.
async fn reconnect(far: Far) {
    match way::kept().await {
        Some(kept) => {
            far.known.try_set(true);
            far.computer.try_set(kept.computer.clone());
            far.relay.try_set(kept.relay.clone());
            // The page may have been left while the browser read it.
            if far.state.try_get_untracked().is_some() {
                way::connect(kept, show(far));
            }
        }
        None => {
            far.state.try_set(State::Start(None));
        }
    }
}

fn stop_trying(far: Far) -> impl IntoView {
    view! {
        <button
            type="button"
            class="quiet"
            on:click=move |_| {
                way::leave();
                far.state.set(State::Start(None));
            }
        >
            {t("Cancel")}
        </button>
    }
}

/// How this browser names itself on the computer, such as `Firefox, Linux`.
/// The user can change it there.
fn browser_name(agent: &str) -> String {
    let first = |all: &[(&str, &str)]| {
        all.iter()
            .find(|(sign, _)| agent.contains(sign))
            .map(|(_, name)| name.to_string())
    };
    // Most browsers also name the ones they want to be taken for, so the order
    // matters.
    let browser = first(&[
        ("Edg", "Edge"),
        ("Firefox", "Firefox"),
        ("FxiOS", "Firefox"),
        ("Chrome", "Chrome"),
        ("CriOS", "Chrome"),
        ("Safari", "Safari"),
    ]);
    let device = first(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Mac", "Mac"),
        ("Linux", "Linux"),
    ]);
    let all: Vec<_> = [browser, device].into_iter().flatten().collect();
    if all.is_empty() {
        "Browser".into()
    } else {
        all.join(", ")
    }
}

fn start(far: Far, why: Option<Trouble>) -> impl IntoView {
    let code = RwSignal::new(String::new());
    let own_relay = way::built_in_relay().is_none();
    let agent = window().navigator().user_agent().unwrap_or_default();
    let name = RwSignal::new(browser_name(&agent));
    let call = RwSignal::new(match far.computer.get_untracked() {
        old if old.is_empty() => t("My computer"),
        old => old,
    });
    view! {
        {intro(
            t("Use your computer from here"),
            t("All work is done on your own computer. This page only shows it, and what goes between them is sealed."),
        )}
        {why.map(trouble_box)}
        {move || {
            far.known
                .get()
                .then(|| {
                    acts(view! {
                        <button
                            type="button"
                            on:click=move |_| {
                                far.state.set(State::Connecting);
                                spawn_local(reconnect(far));
                            }
                        >
                            {t("Connect again")}
                        </button>
                        {forget(far)}
                    })
                })
        }}
        <h2>{t("Pair this browser")}</h2>
        <p>
            {t("On the computer, open Devices and privacy and make a code. It works once, for five minutes.")}
        </p>
        {own_relay
            .then(|| {
                look(
                    t("This page has no relay of its own. Give the address of the relay that your computer uses."),
                )
            })}
        {form(
            t("Pair"),
            view! {
                <label for="pair-code">{t("Code from the computer")}</label>
                <input
                    id="pair-code"
                    dir="ltr"
                    autocomplete="off"
                    autocapitalize="characters"
                    spellcheck="false"
                    maxlength="20"
                    prop:value=code
                    on:input=move |e| code.set(event_target_value(&e))
                />
                {field("pair-computer", t("What you call the computer"), call)}
                {field("pair-name", t("Name of this browser, shown on the computer"), name)}
                {own_relay
                    .then(|| field("pair-relay", t("Address of the relay"), far.relay))}
            },
            move || async move {
                let own = |text: String| Problem {
                    text,
                    ..Problem::failed("not complete")
                };
                if sync::room(&code.get_untracked()).is_err() {
                    return Err(own(t("Type the 10 letters and digits shown on the computer.")));
                }
                let relay = way::relay_address(&far.relay.get_untracked())
                    .ok_or_else(|| {
                        own(t("Give the address of the relay, such as https://relay.example"))
                    })?;
                let computer = match call.get_untracked().trim() {
                    "" => t("My computer"),
                    name => name.to_string(),
                };
                far.computer.set(computer.clone());
                way::pair(
                    relay,
                    code.get_untracked(),
                    name.get_untracked(),
                    computer,
                    show(far),
                );
                Ok(())
            },
        )}
        {risks()}
    }
}

fn risks() -> impl IntoView {
    view! {
        <details>
            <summary>{t("What is safe, and what is not")}</summary>
            <ul>
                <li>{t("The relay cannot read or change anything. It sees when messages pass, how long they are, and internet addresses.")}</li>
                <li>{t("The key of this browser is stored encrypted, with a key that the browser does not give out.")}</li>
                <li>{t("Whoever can use this unlocked device, or a harmful browser extension, can still use the access. Do not pair a device that others use.")}</li>
                <li>{t("This page comes from a web server. A changed page could misuse the access, so open it only from an address you trust.")}</li>
                <li>{t("If this device is lost, remove it at the computer. That works at once.")}</li>
            </ul>
        </details>
    }
}

fn forget(far: Far) -> impl IntoView {
    action(
        t("Forget this computer"),
        String::new(),
        Look::Sure(t("Forget it? You then need a new code.")),
        move || async move {
            way::forget().await;
            far.known.set(false);
            far.state.set(State::Start(None));
            Ok(())
        },
    )
}

fn compare(far: Far, number: String) -> impl IntoView {
    say(&tf("The number is {number}", &[("number", &number)]));
    let name = t("Compare the number");
    let label = name.clone();
    view! {
        <article class="card code" aria-label=label>
            <h3>{name}</h3>
            <p class="number" translate="no">
                {number}
            </p>
            {look(
                t("The computer now shows a number too. Approve there only if both are the same. If they differ, refuse: somebody may be in between."),
            )}
            <p class="told live" role="status">
                {t("Waiting for your answer at the computer")}
            </p>
            {acts(stop_trying(far))}
        </article>
    }
}

fn waiting(far: Far, why: Trouble, until: i64) -> impl IntoView {
    let time = RwSignal::new(way::now());
    if let Ok(clock) = set_interval_with_handle(
        move || {
            time.try_set(way::now());
        },
        std::time::Duration::from_secs(1),
    ) {
        on_cleanup(move || clock.clear());
    }
    view! {
        {trouble_box(why)}
        <p class="told">
            {move || {
                let n = (until - time.get()).max(0);
                tf("Next try in {n} seconds", &[("n", &n)])
            }}
        </p>
        {acts(view! {
            <button type="button" on:click=move |_| way::hurry()>
                {t("Try now")}
            </button>
            {forget(far)}
        })}
    }
}

// ---- connected

fn connected(far: Far, work: bool, kept: bool) -> impl IntoView {
    far.busy.set(false);
    let part = RwSignal::new(Part::Chat);
    spawn_local(async move {
        match way::call::<Vec<Who>>("who", json!({})).await {
            Ok(all) => {
                let old = far.who.try_get_untracked().unwrap_or_default();
                if !all.iter().any(|w| w.id == old) {
                    far.who
                        .try_set(all.first().map(|w| w.id.clone()).unwrap_or_default());
                }
                far.all.try_set(all);
            }
            Err(p) => trouble(&p.text),
        }
    });
    let tab = move |to: Part, name: String| {
        view! {
            <button
                type="button"
                class="quiet"
                aria-pressed=move || (part.get() == to).to_string()
                on:click=move |_| part.set(to)
            >
                {name}
            </button>
        }
    };
    view! {
        <p class="told look">
            {move || {
                tf(
                    "Everything runs on your computer {name}, not on this device.",
                    &[("name", &far.computer.get())],
                )
            }}
        </p>
        {(!work).then(|| look(t("This browser may only look. To ask or start work here, pair it again and allow working.")))}
        {(!kept)
            .then(|| look(t("This browser did not save the access. After closing this page you need a new code.")))}
        <div class="acts" role="group" aria-label=t("Parts of this page")>
            {tab(Part::Chat, t("Chat"))}
            {tab(Part::Work, t("Work"))}
            {tab(Part::Status, t("State"))}
        </div>
        {move || match part.get() {
            Part::Chat => chat(far, work).into_any(),
            Part::Work => work_part(far, work).into_any(),
            Part::Status => status(far, work).into_any(),
        }}
    }
}

fn who_choice(far: Far) -> impl IntoView {
    move || {
        let all: Vec<_> = far
            .all
            .get()
            .iter()
            .map(|w| (w.id.clone(), w.shown()))
            .collect();
        if all.is_empty() {
            return told(t("There is no worker or model on the computer yet.")).into_any();
        }
        choice("far-who", t("Answer with"), all, far.who).into_any()
    }
}

/// Stops whatever this browser started.
fn stop_button(far: Far) -> impl IntoView {
    move || {
        far.busy.get().then(|| {
            action(t("Stop"), String::new(), Look::Main, || async {
                way::call::<Value>("stop", json!({})).await.map(|_| ())
            })
        })
    }
}

#[derive(Clone, Deserialize)]
struct Saved {
    id: i64,
    created: i64,
    title: String,
}

fn chat(far: Far, work: bool) -> impl IntoView {
    let chat = RwSignal::new(None::<i64>);
    let worker = RwSignal::new(String::new());
    let turns = RwSignal::new(Vec::<Turn>::new());
    let live = RwSignal::new(None::<Live>);
    let failed = RwSignal::new(None::<Problem>);
    let text = RwSignal::new(String::new());
    let list = load(|| way::call::<Vec<Saved>>("chats", json!({"words": ""})));

    let ask = move || async move {
        let question = text.get_untracked().trim().to_string();
        if question.is_empty() || far.busy.get_untracked() {
            return Ok(());
        }
        failed.set(None);
        text.set(String::new());
        far.busy.set(true);
        live.set(Some(Live {
            question: question.clone(),
            ..Live::default()
        }));
        let own = format!("worker:{}", worker.get_untracked());
        let who = if far
            .all
            .with_untracked(|all| all.iter().any(|w| w.id == own))
        {
            own
        } else {
            far.who.get_untracked()
        };
        let body = json!({"chat": chat.get_untracked(), "temporary": false, "project": null,
                          "who": who, "question": question, "again": false, "turns": []});
        let done = way::stream("send", body, |line| {
            live.try_update(|l| {
                if let Some(l) = l {
                    l.loading |= line["loading"] == json!(true);
                    l.text += line["text"].as_str().unwrap_or_default();
                }
            });
        })
        .await;
        far.busy.try_set(false);
        let answer = live
            .try_get_untracked()
            .flatten()
            .map(|l| l.text)
            .unwrap_or_default();
        live.try_set(None);
        match done {
            Ok(last) => {
                chat.try_set(last["chat"].as_i64());
                turns.try_update(|all| all.push(Turn { question, answer }));
                say(&t("The answer is ready."));
                list.again();
            }
            Err(p) => {
                text.try_set(question);
                failed.try_set(Some(p));
            }
        }
        Ok(())
    };
    view! {
        <details>
            <summary>{t("Saved chats")}</summary>
            {list
                .show(move |all| {
                    if all.is_empty() {
                        return empty(t("Your chats will be listed here")).into_any();
                    }
                    all.into_iter()
                        .map(|c| {
                            let id = c.id;
                            view! {
                                <div class="line">
                                    {action(
                                        c.title,
                                        String::new(),
                                        Look::Quiet,
                                        move || async move {
                                            if far.busy.get_untracked() {
                                                return Ok(());
                                            }
                                            let r: Value = way::call("open", json!({"chat": id}))
                                                .await?;
                                            let all = serde_json::from_value(r["exchanges"].clone())
                                                .map_err(|e| Problem::failed(&e.to_string()))?;
                                            worker
                                                .set(
                                                    r["worker"].as_str().unwrap_or_default().to_string(),
                                                );
                                            failed.set(None);
                                            chat.set(Some(id));
                                            turns.set(all);
                                            Ok(())
                                        },
                                    )}
                                    {told(when(c.created))}
                                </div>
                            }
                        })
                        .collect_view()
                        .into_any()
                })}
        </details>
        {move || {
            chat.get()
                .is_some()
                .then(|| {
                    view! {
                        <button
                            type="button"
                            class="quiet"
                            aria-disabled=move || far.busy.get().then_some("true")
                            on:click=move |_| {
                                if !far.busy.get_untracked() {
                                    chat.set(None);
                                    worker.set(String::new());
                                    turns.set(Vec::new());
                                    failed.set(None);
                                }
                            }
                        >
                            {t("New chat")}
                        </button>
                    }
                })
        }}
        {move || {
            turns
                .get()
                .into_iter()
                .map(|e| {
                    view! {
                        {mine(e.question)}
                        <article class="reply" aria-label="Langrad">
                            {rich(&e.answer)}
                        </article>
                    }
                })
                .collect_view()
        }}
        {move || live.get().map(writing)}
        {move || failed.get().map(|p| problem(p, None))}
        {work
            .then(|| {
                view! {
                    {move || worker.with(String::is_empty).then(|| who_choice(far))}
                    {form(t("Send"), area("far-text", t("Your message"), text), ask)}
                    {stop_button(far)}
                }
            })}
    }
}

/// Folders in which work was done before: a browser cannot name others.
fn folders(changes: &[Value]) -> Vec<String> {
    let mut all: Vec<_> = changes
        .iter()
        .filter_map(|c| c["workspace"].as_str().map(String::from))
        .collect();
    all.sort();
    all.dedup();
    all
}

fn state_words(state: &str) -> String {
    match state {
        "proposed" => t("Waiting for you"),
        "applying" => t("Partly applied"),
        "applied" => t("In use"),
        "undone" => t("Undone"),
        "rejected" => t("Refused"),
        other => other.into(),
    }
}

fn work_part(far: Far, work: bool) -> impl IntoView {
    let changes = load(|| way::call::<Vec<Value>>("changes", json!({})));
    let folder = RwSignal::new(String::new());
    let goal = RwSignal::new(String::new());
    let steps = RwSignal::new(Vec::<String>::new());
    let result = RwSignal::new(String::new());
    let begin = move || async move {
        if far.busy.get_untracked() {
            return Err(Problem::failed(
                "Your worker is still busy with something else.",
            ));
        }
        if folder.with_untracked(String::is_empty) {
            return Err(Problem {
                text: t("Choose something first."),
                ..Problem::failed("no folder")
            });
        }
        steps.set(Vec::new());
        result.set(String::new());
        far.busy.set(true);
        let body = json!({"who": far.who.get_untracked(), "workspace": folder.get_untracked(),
                          "goal": goal.get_untracked()});
        let done = way::stream("repair", body, |line| {
            if let Some(step) = line["step"].as_str() {
                steps.try_update(|all| all.push(crate::words::plain(step)));
            }
        })
        .await;
        far.busy.try_set(false);
        let last = done?;
        let over = if last["nothing_fails"] == json!(true) {
            t("All tests pass already. Nothing was changed.")
        } else if let Some(why) = last["gave_up"].as_str() {
            tf(
                "No repair was found: {why}",
                &[("why", &crate::words::plain(why))],
            )
        } else {
            t("A change is ready. Look at it here and use it at the computer.")
        };
        say(&over);
        result.try_set(over);
        changes.again();
        Ok(())
    };
    view! {
        {work
            .then(|| {
                view! {
                    <h2>{t("Start work")}</h2>
                    {told(t("A worker repairs failing tests in a closed copy. Only projects already used at the computer can be chosen."))}
                    {changes
                        .show(move |all| {
                            let all = folders(&all);
                            if all.is_empty() {
                                return empty(
                                        t("No project was used yet. Start the first work at the computer."),
                                    )
                                    .into_any();
                            }
                            let all = std::iter::once((String::new(), t("Choose")))
                                .chain(all.into_iter().map(|f| (f.clone(), f)))
                                .collect();
                            choice("far-folder", t("Project"), all, folder).into_any()
                        })}
                    {who_choice(far)}
                    {form(t("Start"), area("far-goal", t("What should be done?"), goal), begin)}
                    {stop_button(far)}
                }
            })}
        <ol class="steps" role="log" aria-label=t("Progress")>
            {move || {
                steps.get().into_iter().map(|s| view! { <li dir="auto">{s}</li> }).collect_view()
            }}
        </ol>
        {move || {
            let text = result.get();
            (!text.is_empty()).then(|| look(text))
        }}
        <h2>{t("Changes")}</h2>
        {told(t("Using, refusing and undoing a change is possible only at the computer."))}
        {changes
            .show(|all| {
                if all.is_empty() {
                    return empty(t("No changes yet.")).into_any();
                }
                all.into_iter().take(20).map(change).collect_view().into_any()
            })}
    }
}

fn change(c: Value) -> impl IntoView {
    let text = |k: &str| c[k].as_str().unwrap_or_default().to_string();
    let about = line(&[
        state_words(&text("state")),
        worker_name(&text("worker")),
        text("workspace"),
    ]);
    let file = text("file");
    card(
        file.clone(),
        view! {
            {told(about)}
            <details>
                <summary>{t("Show the change")}</summary>
                {diff(file, &text("diff"))}
            </details>
        },
    )
}

/// Work that was started through a paired browser, as the computer lists it
#[derive(Clone, PartialEq, Deserialize)]
struct Job {
    job: u64,
    kind: String,
    folder: Option<String>,
    began: i64,
    done: bool,
}

#[derive(Clone, Deserialize)]
struct Now {
    version: String,
    jobs: Vec<Job>,
}

#[derive(Deserialize)]
struct Progress {
    lines: Vec<String>,
    next: u64,
    missing: bool,
    done: bool,
}

/// One line of progress in words. Answers come in small parts, which are put
/// together.
fn add_line(shown: &mut Vec<String>, text: &mut String, line: &str) {
    let v: Value = serde_json::from_str(line).unwrap_or_default();
    if let Some(part) = v["text"].as_str() {
        *text += part;
    } else if let Some(step) = v["step"].as_str() {
        shown.push(crate::words::plain(step));
    } else if let Some(why) = v["error"].as_str() {
        shown.push(crate::words::plain(why));
    }
}

fn job(j: Job, work: bool) -> impl IntoView {
    let number = j.job;
    let shown = RwSignal::new(Vec::<String>::new());
    let text = RwSignal::new(String::new());
    let missing = RwSignal::new(false);
    let failed = RwSignal::new(None::<Problem>);
    let from = StoredValue::new(None::<u64>);
    let done = RwSignal::new(j.done);
    // Asks again every two seconds, until the work is done or the page left.
    let follow = move || async move {
        if from.get_value().is_some() {
            return Ok(());
        }
        from.set_value(Some(0));
        loop {
            let Some(Some(start)) = from.try_get_value() else {
                return Ok(());
            };
            let p: Progress =
                match way::call("progress", json!({"job": number, "from": start})).await {
                    Ok(p) => p,
                    Err(p) => {
                        from.try_set_value(None);
                        shown.try_set(Vec::new());
                        text.try_set(String::new());
                        failed.try_set(Some(p));
                        return Ok(());
                    }
                };
            failed.try_set(None);
            missing.try_update(|m| *m |= p.missing);
            shown.try_update(|all| {
                text.try_update(|t| p.lines.iter().for_each(|l| add_line(all, t, l)));
            });
            from.try_set_value(Some(p.next));
            if p.done {
                done.try_set(true);
                return Ok(());
            }
            way::sleep(2000).await;
        }
    };
    let name = if j.kind == "repair" {
        t("Repair")
    } else {
        t("Answer in a chat")
    };
    let folder = j.folder.unwrap_or_default();
    let about = move || {
        let state = if done.get() {
            t("Finished")
        } else {
            t("Running on your computer")
        };
        told(line(&[state, when(j.began), folder.clone()]))
    };
    card(
        name,
        view! {
            {about}
            {move || missing.get().then(|| told(t("Older lines are no longer kept.")))}
            <ol class="steps" role="log" aria-label=t("Progress")>
                {move || {
                    shown.get().into_iter().map(|s| view! { <li dir="auto">{s}</li> }).collect_view()
                }}
            </ol>
            {move || {
                let text = text.get();
                (!text.is_empty()).then(|| rich(&text))
            }}
            {move || failed.get().map(|p| problem(p, None))}
            {acts(view! {
                {action(t("Show progress"), String::new(), Look::Quiet, follow)}
                {move || {
                    (work && !done.get())
                        .then(|| {
                            action(
                                t("Stop"),
                                String::new(),
                                Look::Main,
                                || async { way::call::<Value>("stop", json!({})).await.map(|_| ()) },
                            )
                        })
                }}
            })}
        },
    )
}

fn status(far: Far, work: bool) -> impl IntoView {
    let now = load(|| way::call::<Now>("state", json!({})));
    let workers = load(|| way::call::<Vec<Value>>("workers", json!({})));
    view! {
        {facts(vec![
            (t("Computer"), far.computer.get_untracked()),
            (t("Relay"), far.relay.get_untracked()),
            (t("Connection"), t("Sealed from this browser to the computer")),
        ])}
        <h2>{t("Work from elsewhere")}</h2>
        {now
            .show(move |n| {
                let none = n.jobs.is_empty();
                view! {
                    {told(tf("Langrad {version} on your computer", &[("version", &n.version)]))}
                    {none.then(|| empty(t("Nothing was started from another device.")))}
                    {n
                        .jobs
                        .into_iter()
                        .rev()
                        .map(|j| job(j, work))
                        .collect_view()}
                }
                    .into_any()
            })}
        {acts(view! {
            <button type="button" class="quiet" on:click=move |_| now.again()>
                {t("Look again")}
            </button>
        })}
        {work
            .then(|| {
                action(
                    t("Stop everything"),
                    String::new(),
                    Look::Sure(
                        t("Stop everything? Langrad on the computer closes too. Work can be allowed again only there."),
                    ),
                    || async {
                        let v: Value = way::call("stop-everything", json!({})).await?;
                        say(&crate::words::plain(v["stopped"].as_str().unwrap_or_default()));
                        Ok(())
                    },
                )
            })}
        <h2>{t("Workers")}</h2>
        {workers
            .show(|all| {
                if all.is_empty() {
                    return empty(t("There is no worker on the computer yet.")).into_any();
                }
                all.into_iter()
                    .map(|w| {
                        let text = |k: &str| w[k].as_str().unwrap_or_default().to_string();
                        let using = match w["using"].as_i64() {
                            Some(n) if n > 0 => tf("Version {n}", &[("n", &n)]),
                            _ => t("Untrained model"),
                        };
                        card(text("name"), told(line(&[text("model"), using])))
                    })
                    .collect_view()
                    .into_any()
            })}
        {acts(view! {
            <button
                type="button"
                class="quiet"
                on:click=move |_| {
                    way::leave();
                    far.state.set(State::Start(None));
                }
            >
                {t("Disconnect")}
            </button>
            {forget(far)}
        })}
        {risks()}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_is_named_for_what_it_is() {
        let chrome = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
        assert_eq!(browser_name(chrome), "Chrome, Mac");
        assert_eq!(browser_name(&format!("{chrome} Edg/140.0")), "Edge, Mac");
        let phone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile/15E148 Safari/604.1";
        assert_eq!(browser_name(phone), "Safari, iPhone");
        let android = "Mozilla/5.0 (Android 15; Mobile; rv:140.0) Gecko/140.0 Firefox/140.0";
        assert_eq!(browser_name(android), "Firefox, Android");
        assert_eq!(browser_name(""), "Browser");
    }

    #[test]
    fn progress_is_put_together() {
        let (mut shown, mut text) = (Vec::new(), String::new());
        for l in [
            r#"{"loading":true}"#,
            r#"{"text":"a "}"#,
            r#"{"text":"b"}"#,
            r#"{"step":"one"}"#,
            "not json",
            r#"{"error":"stopped"}"#,
            r#"{"done":true}"#,
        ] {
            add_line(&mut shown, &mut text, l);
        }
        assert_eq!((shown.len(), text.as_str()), (2, "a b"));
    }

    #[test]
    fn only_folders_used_before_are_offered_once() {
        let all = [
            json!({"workspace": "/b"}),
            json!({"workspace": "/a"}),
            json!({"workspace": "/b"}),
            json!({"workspace": 3}),
            json!({}),
        ];
        assert_eq!(folders(&all), ["/a", "/b"]);
    }

    #[test]
    fn every_trouble_says_what_helps() {
        let all = [
            Trouble::Code,
            Trouble::Refused,
            Trouble::Revoked,
            Trouble::Expired,
            Trouble::ComputerOff,
            Trouble::Relay,
            Trouble::Origin,
            Trouble::Throttled,
            Trouble::Broken,
            Trouble::Lost,
        ];
        let mut titles: Vec<_> = all.iter().map(|w| words(*w).0).collect();
        assert!(all.iter().all(|w| !words(*w).1.is_empty()));
        titles.sort();
        titles.dedup();
        assert_eq!(titles.len(), all.len());
    }
}

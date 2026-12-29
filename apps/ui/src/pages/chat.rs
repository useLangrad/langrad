//! Conversations with a worker or a model on this computer.

use crate::{
    api::{self, Problem},
    parts::*,
    shell::{Page, Route, app, go},
    words::{number, t, tf, when},
};
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::{JsFuture, spawn_local};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Turn {
    pub(super) question: String,
    pub(super) answer: String,
}

#[derive(Clone, Deserialize)]
struct Saved {
    id: i64,
    created: i64,
    worker: String,
    title: String,
    exchanges: i64,
}

#[derive(Clone, Deserialize)]
struct Opened {
    worker: String,
    exchanges: Vec<Turn>,
    #[serde(default)]
    project: Option<String>,
}

/// What the address after `#/chat/` asks for.
#[derive(Clone, Debug, PartialEq)]
enum Spot {
    New,
    Temporary,
    /// A new chat in a project
    In(String),
    Saved(i64),
}

impl Spot {
    fn read(rest: &str) -> Self {
        match rest.split_once('/') {
            Some(("in", project)) if !project.is_empty() => Self::In(project.into()),
            None if rest == "temporary" => Self::Temporary,
            None => rest.parse().map_or(Self::New, Self::Saved),
            _ => Self::New,
        }
    }
}

/// An answer that is being written.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Live {
    pub(super) question: String,
    pub(super) text: String,
    pub(super) loading: bool,
}

/// The conversation on screen.
#[derive(Clone, Copy)]
struct Talk {
    chat: RwSignal<Option<i64>>,
    temporary: RwSignal<bool>,
    project: RwSignal<Option<String>>,
    /// Whom a saved chat is with; empty for a model without training
    worker: RwSignal<String>,
    turns: RwSignal<Vec<Turn>>,
    live: RwSignal<Option<Live>>,
    /// About the newest answer
    info: RwSignal<String>,
    warning: RwSignal<String>,
    /// A question without an answer, whether it was asked again, and why
    failed: RwSignal<Option<(String, bool, Problem)>>,
    opening: RwSignal<Option<Result<(), Problem>>>,
    text: RwSignal<String>,
    /// Which answer is being corrected
    fixing: RwSignal<Option<usize>>,
    /// Counts the conversations shown, so that a late answer does not get into
    /// another one
    round: RwSignal<u32>,
}

impl Talk {
    fn new() -> Self {
        Self {
            chat: RwSignal::new(None),
            temporary: RwSignal::new(false),
            project: RwSignal::new(None),
            worker: RwSignal::new(String::new()),
            turns: RwSignal::new(Vec::new()),
            live: RwSignal::new(None),
            info: RwSignal::new(String::new()),
            warning: RwSignal::new(String::new()),
            failed: RwSignal::new(None),
            opening: RwSignal::new(None),
            text: RwSignal::new(String::new()),
            fixing: RwSignal::new(None),
            round: RwSignal::new(0),
        }
    }

    fn start(self, spot: &Spot) {
        self.round.update(|n| *n += 1);
        self.chat.set(None);
        self.temporary.set(*spot == Spot::Temporary);
        self.project.set(match spot {
            Spot::In(p) => Some(p.clone()),
            _ => None,
        });
        self.worker.set(String::new());
        self.turns.set(Vec::new());
        self.live.set(None);
        self.info.set(String::new());
        self.warning.set(String::new());
        self.failed.set(None);
        self.fixing.set(None);
        self.opening.set(None);
        if let Spot::Saved(id) = spot {
            self.open(*id);
        }
    }

    fn open(self, id: i64) {
        self.chat.set(Some(id));
        let mine = self.round.get_untracked();
        spawn_local(async move {
            let done = api::call::<Opened>("open", json!({"chat": id})).await;
            if self.round.try_get_untracked() != Some(mine) {
                return;
            }
            self.opening.set(Some(done.map(|o| {
                self.worker.set(o.worker);
                self.project.set(o.project);
                self.turns.set(o.exchanges);
                to_end(true);
            })));
        });
    }

    /// Nothing can be asked while a saved chat is not here yet.
    fn ready(self) -> bool {
        self.chat.get().is_none() || matches!(self.opening.get(), Some(Ok(())))
    }
}

/// The body of a question. `turns` are all exchanges on screen.
fn question(
    (chat, temporary, project): (Option<i64>, bool, Option<String>),
    who: &str,
    text: &str,
    again: bool,
    turns: &[Turn],
) -> Value {
    // Only the page knows a temporary chat; a saved one is read by the program.
    let sent = match (temporary, again) {
        (false, _) => &[],
        (true, false) => turns,
        (true, true) => &turns[..turns.len().saturating_sub(1)],
    };
    json!({"chat": chat, "temporary": temporary, "project": project, "who": who,
           "question": text, "again": again, "turns": sent})
}

/// A chat stays with its worker, whoever is chosen for new ones.
fn who_answers(worker: &str, all: &[String], chosen: &str) -> String {
    let own = format!("worker:{worker}");
    if !worker.is_empty() && all.contains(&own) {
        own
    } else {
        chosen.into()
    }
}

/// A file name from the first question.
fn file_name(title: &str) -> String {
    let words: Vec<_> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let name: String = words.join("-").chars().take(40).collect();
    if name.is_empty() {
        "chat.md".into()
    } else {
        format!("{name}.md")
    }
}

fn exported(turns: &[Turn]) -> String {
    let one = |e: &Turn| format!("## You\n\n{}\n\n## Langrad\n\n{}\n", e.question, e.answer);
    turns.iter().map(one).collect::<Vec<_>>().join("\n")
}

/// Keep the newest text in view, unless the reader went back up.
fn to_end(always: bool) {
    let Some(page) = document().get_element_by_id("page") else {
        return;
    };
    let near = page.scroll_height() - page.scroll_top() - page.client_height() < 120;
    if always || near {
        request_animation_frame(move || page.set_scroll_top(page.scroll_height()));
    }
}

/// Show the number of a chat in the address without loading it again.
fn name_address(id: i64) {
    let app = app_route();
    let rest = id.to_string();
    if app.get_untracked().page != Page::Chat {
        return;
    }
    if let Ok(history) = window().history() {
        let place = format!("#/chat/{rest}");
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&place));
    }
    app.set(Route {
        page: Page::Chat,
        rest,
    });
}

thread_local! {
    static ROUTE: std::cell::Cell<Option<RwSignal<Route>>> = const { std::cell::Cell::new(None) };
}

/// The route, also in tasks that run outside of the page.
fn app_route() -> RwSignal<Route> {
    ROUTE.get().expect("set when the page is drawn")
}

fn send(talk: Talk, app: crate::shell::App, text: String, again: bool) {
    let text = text.trim().to_string();
    if text.is_empty() || app.busy.get_untracked() || !untrack(|| talk.ready()) {
        return;
    }
    let mine = talk.round.get_untracked();
    let here = move || talk.round.try_get_untracked() == Some(mine);
    let turns = talk.turns.get_untracked();
    let project = talk.project.get_untracked();
    let temporary = talk.temporary.get_untracked();
    let all: Vec<_> = app.all.get_untracked().into_iter().map(|w| w.id).collect();
    let who = who_answers(&talk.worker.get_untracked(), &all, &app.who.get_untracked());
    let about = (talk.chat.get_untracked(), temporary, project.clone());
    let body = question(about, &who, &text, again, &turns);
    talk.failed.set(None);
    talk.fixing.set(None);
    talk.info.set(String::new());
    talk.warning.set(String::new());
    let before = turns.clone();
    if again {
        talk.turns.update(|all| {
            all.pop();
        });
    }
    talk.live.set(Some(Live {
        question: text.clone(),
        ..Live::default()
    }));
    app.busy.set(true);
    to_end(true);
    spawn_local(async move {
        let done = api::stream("send", body, move |line| {
            if !here() {
                return;
            }
            if line["loading"] == json!(true) {
                say(&t(
                    "Starting the model. This takes a few seconds the first time.",
                ));
            }
            talk.live.try_update(|live| {
                if let Some(live) = live {
                    live.loading |= line["loading"] == json!(true);
                    live.text += line["text"].as_str().unwrap_or_default();
                }
            });
            to_end(false);
        })
        .await;
        app.busy.try_set(false);
        if !here() {
            return;
        }
        let live = talk.live.get_untracked().unwrap_or_default();
        talk.live.set(None);
        match done {
            Err(p) => {
                talk.turns.set(before);
                if talk.text.get_untracked().is_empty() && !again {
                    talk.text.set(text.clone());
                }
                talk.failed.set(Some((text, again, p)));
            }
            Ok(last) => {
                let over = finished(&last);
                talk.info.set(line(&over));
                // Only now, not word by word. A long answer is for the reader
                // to open.
                let ready = t("The answer is ready.");
                say(&if live.text.chars().count() < 400 {
                    format!("{ready} {}", live.text)
                } else {
                    ready
                });
                if project.is_some() && last["project"].as_str() != project.as_deref() {
                    talk.warning.set(t(
                        "This answer was made without the memory of the project, and the chat is not in the project.",
                    ));
                }
                talk.turns.update(|all| {
                    all.push(Turn {
                        question: text,
                        answer: live.text,
                    });
                });
                if let (false, Some(id)) = (temporary, last["chat"].as_i64()) {
                    talk.opening.set(Some(Ok(())));
                    if talk.chat.get_untracked().is_none() {
                        if let Some(w) = who.strip_prefix("worker:") {
                            talk.worker.set(w.into());
                        }
                        talk.chat.set(Some(id));
                        name_address(id);
                    }
                }
            }
        }
        to_end(false);
    });
}

/// What is worth knowing about a finished answer.
fn finished(last: &Value) -> Vec<String> {
    let speed = last["tokens_per_second"].as_f64().unwrap_or_default();
    let mut all = vec![tf(
        "{n} tokens a second, on this computer",
        &[("n", &number(speed, 0))],
    )];
    match last["finish"].as_str() {
        Some("length") => all.push(t("Cut off at the length limit")),
        Some("cancelled") => all.push(t("Stopped")),
        _ => {}
    }
    match last["left_out"].as_u64() {
        None | Some(0) => {}
        Some(n) => all.push(tf("Oldest messages that no longer fit: {n}", &[("n", &n)])),
    }
    all
}

pub fn page() -> impl IntoView {
    let app = app();
    ROUTE.set(Some(app.route));
    let talk = Talk::new();
    let spot = Memo::new(move |old: Option<&Spot>| {
        let route = app.route.get();
        match old {
            // Another page is about to be drawn.
            Some(old) if route.page != Page::Chat => old.clone(),
            _ => Spot::read(&route.rest),
        }
    });
    Effect::new(move |_| {
        let spot = spot.get();
        let shown = talk.chat.get_untracked();
        if shown.is_none() || spot != Spot::Saved(shown.unwrap_or_default()) {
            talk.start(&spot);
        }
    });
    let (history, memory) = (RwSignal::new(false), RwSignal::new(false));
    let fresh = move |spot: Spot, rest: &'static str| {
        talk.start(&spot);
        go(Page::Chat, rest);
        focus("chat-text");
    };
    view! {
        <div class="acts">
            <button type="button" class="quiet" on:click=move |_| fresh(Spot::New, "")>
                {t("New chat")}
            </button>
            <button
                type="button"
                class="quiet"
                on:click=move |_| fresh(Spot::Temporary, "temporary")
            >
                {t("Temporary chat")}
            </button>
            <button type="button" class="quiet" on:click=move |_| history.set(true)>
                {t("Saved chats")}
            </button>
            <button type="button" class="quiet" on:click=move |_| memory.set(true)>
                {t("Memory")}
            </button>
            {move || {
                (!talk.turns.with(Vec::is_empty))
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="quiet"
                                on:click=move |_| {
                                    let turns = talk.turns.get_untracked();
                                    let name = file_name(&turns[0].question);
                                    save(&name, "text/markdown", &exported(&turns));
                                }
                            >
                                {t("Export")}
                            </button>
                        }
                    })
            }}
        </div>
        {move || talk.project.get().map(in_project)}
        {move || {
            let name = talk.worker.get();
            (!name.is_empty()).then(|| told(tf("This chat is with {name}.", &[("name", &name)])))
        }}
        {move || match talk.opening.get() {
            Some(Err(p)) => {
                let again = Callback::new(move |()| talk.start(&spot.get_untracked()));
                problem(p, Some(again)).into_any()
            }
            None if talk.chat.get().is_some() => loading().into_any(),
            _ => ().into_any(),
        }}
        {move || {
            (talk.chat.get().is_none() && talk.live.with(Option::is_none)
                && talk.turns.with(Vec::is_empty))
                .then(|| hello(talk, app))
        }}
        {move || {
            let all = talk.turns.get();
            let last = all.len();
            all.into_iter()
                .enumerate()
                .map(|(i, e)| exchange(talk, app, e, i, i + 1 == last))
                .collect_view()
        }}
        {move || talk.live.get().map(writing)}
        {move || {
            talk.failed
                .get()
                .map(|(question, again, p)| {
                    let retry = Callback::new(move |()| {
                        talk.text.set(String::new());
                        send(talk, app, question.clone(), again);
                    });
                    problem(p, Some(retry))
                })
        }}
        {move || {
            let text = talk.warning.get();
            (!text.is_empty()).then(|| look(text))
        }}
        {ask(talk, app)}
        {dialog(history, t("Saved chats"), move || saved(talk, history))}
        {dialog(memory, t("Memory"), move || remembered(talk))}
    }
}

fn in_project(id: String) -> impl IntoView {
    let href = format!("#/projects/{id}/chats");
    let shown = load(move || {
        let body = json!({"project": id});
        async move { api::call::<Value>("project-show", body).await }
    });
    view! {
        <p class="told look">
            {t("This chat is in a project and uses the memory of that project:")} " "
            <a class="link" href=href dir="auto">
                {move || {
                    shown
                        .get()
                        .and_then(|s| s["project"]["name"].as_str().map(String::from))
                        .unwrap_or_else(|| t("Project"))
                }}
            </a>
        </p>
    }
}

fn hello(talk: Talk, app: crate::shell::App) -> impl IntoView {
    if talk.temporary.get() {
        return intro(
            t("This chat leaves no trace"),
            t("Messages, corrections and notes are not saved, and your memory is not used."),
        )
        .into_any();
    }
    let ideas = [
        t("Explain Rust ownership with a small example"),
        t("Write a short email asking to move a meeting to Friday"),
        t("What is the difference between a stack and a queue?"),
    ];
    view! {
        {intro(
            t("What do you need?"),
            t("The model runs on this computer, even without internet. If an answer is wrong, correct it, and choose whether your worker may learn from it."),
        )}
        {ideas
            .into_iter()
            .map(|idea| {
                let text = idea.clone();
                view! {
                    <button
                        type="button"
                        class="idea"
                        on:click=move |_| send(talk, app, text.clone(), false)
                    >
                        {idea}
                    </button>
                }
            })
            .collect_view()}
    }
    .into_any()
}

pub(super) fn mine(text: String) -> impl IntoView {
    view! {
        <article class="me" aria-label=t("Your message")>
            <div dir="auto">{text}</div>
        </article>
    }
}

pub(super) fn writing(live: Live) -> impl IntoView {
    let begun = !live.text.is_empty();
    let why = match live.loading {
        true => t("Starting the model. This takes a few seconds the first time."),
        false => String::new(),
    };
    view! {
        {mine(live.question)}
        <article class="reply" aria-label="Langrad" aria-busy="true">
            {rich(&live.text)}
            {match begun {
                true => view! { <span class="live"></span> }.into_any(),
                false => waiting(why).into_any(),
            }}
        </article>
    }
}

fn exchange(talk: Talk, app: crate::shell::App, e: Turn, at: usize, last: bool) -> impl IntoView {
    let copied = RwSignal::new(false);
    let answer = e.answer.clone();
    let again = e.question.clone();
    let copy = move || {
        let written = window().navigator().clipboard().write_text(&answer);
        async move {
            JsFuture::from(written).await.map_err(|_| Problem {
                text: t("The browser did not allow copying."),
                ..Problem::failed("not copied")
            })?;
            say(&t("Copied"));
            copied.set(true);
            set_timeout(
                move || {
                    copied.try_set(false);
                },
                Duration::from_millis(1500),
            );
            Ok(())
        }
    };
    let turn = e.clone();
    view! {
        {mine(e.question)}
        <article class="reply" aria-label="Langrad">
            {rich(&e.answer)}
            <div class="acts tools">
                {action(t("Copy"), String::new(), Look::Quiet, copy)}
                {move || copied.get().then(|| told(t("Copied")))}
                {last
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="quiet"
                                aria-disabled=move || app.busy.get().then_some("true")
                                on:click=move |_| send(talk, app, again.clone(), true)
                            >
                                {t("Try again")}
                            </button>
                        }
                    })}
                {(!talk.temporary.get_untracked())
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="quiet"
                                aria-expanded=move || (talk.fixing.get() == Some(at)).to_string()
                                on:click=move |_| {
                                    talk.fixing
                                        .update(|f| *f = if *f == Some(at) { None } else { Some(at) });
                                    if talk.fixing.get_untracked().is_some() {
                                        request_animation_frame(|| focus("right-answer"));
                                    }
                                }
                            >
                                {t("Correct")}
                            </button>
                        }
                    })}
                {last.then(|| view! { <span class="told">{move || talk.info.get()}</span> })}
            </div>
            {move || (talk.fixing.get() == Some(at)).then(|| fix(talk, app, turn.clone()))}
        </article>
    }
}

fn fix(talk: Talk, app: crate::shell::App, e: Turn) -> impl IntoView {
    let right = RwSignal::new(e.answer.clone());
    // Learning is a second decision and never the usual one.
    let may = RwSignal::new(false);
    let done = RwSignal::new(String::new());
    let e = StoredValue::new(e);
    move || {
        let text = done.get();
        if !text.is_empty() {
            return told(text).into_any();
        }
        form(
            t("Save correction"),
            view! {
                {area("right-answer", t("What should the answer have been?"), right)}
                {check(t("My worker may learn from this on this computer"), may)}
            },
            move || async move {
                let Turn { question, answer } = e.get_value();
                let all: Vec<_> = app.all.get_untracked().into_iter().map(|w| w.id).collect();
                let who = who_answers(&talk.worker.get_untracked(), &all, &app.who.get_untracked());
                let learn = may.get_untracked();
                let body = json!({"who": who, "question": question, "wrong": answer,
                                  "right": right.get_untracked(), "may_train": learn});
                let r: Value = api::call("correct", body).await?;
                let saved = tf("Correction {n} is saved.", &[("n", &r["id"])]);
                let use_of_it = if learn {
                    t("Your worker may use it the next time it trains.")
                } else {
                    t("It will not be used for training.")
                };
                let text = format!("{saved} {use_of_it}");
                say(&text);
                done.set(text);
                Ok(())
            },
        )
        .into_any()
    }
}

fn ask(talk: Talk, app: crate::shell::App) -> impl IntoView {
    let submit = move || {
        let text = talk.text.get_untracked();
        if app.busy.get_untracked() || text.trim().is_empty() || !untrack(|| talk.ready()) {
            return;
        }
        talk.text.set(String::new());
        send(talk, app, text, false);
    };
    let elsewhere = move || app.busy.get() && talk.live.with(Option::is_none);
    view! {
        <form
            class="job ask"
            on:submit=move |e| {
                e.prevent_default();
                submit();
            }
        >
            <label for="chat-text" class="sr">
                {t("Your message")}
            </label>
            <textarea
                id="chat-text"
                rows="3"
                dir="auto"
                placeholder=t("Ask anything")
                prop:value=talk.text
                on:input=move |e| talk.text.set(event_target_value(&e))
                on:keydown=move |e| {
                    if e.key() == "Enter" && !e.shift_key() && !e.is_composing() {
                        e.prevent_default();
                        submit();
                    }
                }
            ></textarea>
            {move || {
                elsewhere()
                    .then(|| told(t("Your worker is still busy with something else.")))
            }}
            <div class="acts">
                {move || {
                    if app.busy.get() {
                        view! {
                            <button type="button" on:click=move |_| spawn_local(api::stop())>
                                {t("Stop")}
                            </button>
                        }
                            .into_any()
                    } else {
                        view! { <button type="submit">{t("Send")}</button> }.into_any()
                    }
                }}
                <span class="told">
                    {move || {
                        if talk.temporary.get() {
                            t("Temporary: nothing from this chat is saved.")
                        } else {
                            t("Runs on this computer. Answers can be wrong.")
                        }
                    }}
                </span>
            </div>
        </form>
    }
}

fn saved(talk: Talk, open: RwSignal<bool>) -> impl IntoView {
    let words = RwSignal::new(String::new());
    let all = load(move || {
        let body = json!({"words": words.get()});
        async move { api::call::<Vec<Saved>>("chats", body).await }
    });
    view! {
        <label for="chat-search">{t("Search chats")}</label>
        <input
            id="chat-search"
            type="search"
            dir="auto"
            prop:value=words
            on:input=move |e| words.set(event_target_value(&e))
        />
        {all
            .show(move |list| {
                if list.is_empty() {
                    let none = if words.get_untracked().is_empty() {
                        t("Your chats will be listed here")
                    } else {
                        t("Nothing found")
                    };
                    return empty(none).into_any();
                }
                list.into_iter()
                    .map(|c| {
                        let id = c.id;
                        let href = format!("#/chat/{id}");
                        let label = c.title.clone();
                        let about = line(&[
                            when(c.created),
                            c.worker,
                            tf("Messages: {n}", &[("n", &c.exchanges)]),
                        ]);
                        view! {
                            <article class="card" aria-label=label>
                                <h3 dir="auto">
                                    <a
                                        class="link"
                                        href=href
                                        aria-current=(talk.chat.get_untracked() == Some(id))
                                            .then_some("page")
                                        on:click=move |_| open.set(false)
                                    >
                                        {c.title.clone()}
                                    </a>
                                </h3>
                                {told(about)}
                                {acts(
                                    action(
                                        t("Erase"),
                                        c.title,
                                        Look::Sure(t("Erase for good?")),
                                        move || async move {
                                            api::tell("forget", json!({"chat": id})).await?;
                                            all.again();
                                            if talk.chat.get_untracked() == Some(id) {
                                                go(Page::Chat, "");
                                            }
                                            Ok(())
                                        },
                                    ),
                                )}
                            </article>
                        }
                    })
                    .collect_view()
                    .into_any()
            })}
    }
}

/// Exactly what the model is told about the user in this chat.
fn remembered(talk: Talk) -> impl IntoView {
    #[derive(Clone, Deserialize)]
    struct Told {
        text: String,
        project: Option<String>,
    }
    if talk.temporary.get_untracked() {
        return told(t("A temporary chat does not use your memory.")).into_any();
    }
    let app = app_who(talk);
    let project = talk.project.get_untracked();
    let text = RwSignal::new(String::new());
    let within = project.clone();
    let all = load(move || {
        let mut body = json!({});
        if let Some(p) = &within {
            body["project"] = json!(p);
        }
        if let Some(w) = &app {
            body["worker"] = json!(w);
        }
        async move { api::call::<Vec<Told>>("project-memory", body).await }
    });
    let own = project.is_some();
    let project = StoredValue::new(project);
    view! {
        {told(t("This chat is told these notes, and nothing else about you."))}
        {all
            .show(|all| {
                if all.is_empty() {
                    return empty(t("No notes yet.")).into_any();
                }
                view! {
                    <ul>
                        {all
                            .into_iter()
                            .map(|n| {
                                let scope = n.project.map(|_| t("Only in this project"));
                                view! {
                                    <li>
                                        <span dir="auto">{n.text}</span>
                                        {scope.map(told)}
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                }
                    .into_any()
            })}
        {form(
            t("Remember"),
            field(
                "memory-text",
                if own { t("New note, only for this project") } else { t("New note") },
                text,
            ),
            move || async move {
                let note = text.get_untracked();
                match project.get_value() {
                    Some(p) => {
                        api::tell("project-note", json!({"project": p, "text": note})).await?;
                    }
                    None => api::tell("note", json!({"text": note})).await?,
                }
                text.set(String::new());
                all.again();
                say(&t("The note is saved."));
                Ok(())
            },
        )}
        <p>
            <a class="link" href="#/memory">
                {t("All notes")}
            </a>
        </p>
    }
    .into_any()
}

/// The worker whose notes this chat uses, if there is one.
fn app_who(talk: Talk) -> Option<String> {
    let app = app();
    let all: Vec<_> = app.all.get_untracked().into_iter().map(|w| w.id).collect();
    let who = who_answers(&talk.worker.get_untracked(), &all, &app.who.get_untracked());
    who.strip_prefix("worker:").map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(n: u32) -> Turn {
        Turn {
            question: format!("q{n}"),
            answer: format!("a{n}"),
        }
    }

    #[test]
    fn an_address_leads_to_one_chat() {
        assert_eq!(Spot::read(""), Spot::New);
        assert_eq!(Spot::read("12"), Spot::Saved(12));
        assert_eq!(Spot::read("temporary"), Spot::Temporary);
        assert_eq!(Spot::read("in/ab12"), Spot::In("ab12".into()));
        for odd in ["in/", "in", "12/3", "x"] {
            assert_eq!(Spot::read(odd), Spot::New, "{odd}");
        }
    }

    #[test]
    fn only_a_temporary_chat_sends_what_was_said() {
        let turns = [turn(1), turn(2)];
        let ask = |temporary, again| {
            let about = (None, temporary, None);
            question(about, "model:m", "q", again, &turns)["turns"].clone()
        };
        assert_eq!(ask(false, false), json!([]));
        assert_eq!(ask(false, true), json!([]));
        assert_eq!(ask(true, false), json!([turn(1), turn(2)]));
        // The answer that is replaced must not be read again.
        assert_eq!(ask(true, true), json!([turn(1)]));
        let none = question((None, true, None), "model:m", "q", true, &[]);
        assert_eq!(none["turns"], json!([]));
    }

    #[test]
    fn a_chat_keeps_its_project_and_its_worker() {
        let about = (Some(3), false, Some("ab".to_string()));
        let sent = question(about, "worker:dev", "q", false, &[]);
        assert_eq!((&sent["project"], &sent["chat"]), (&json!("ab"), &json!(3)));
        let all = ["worker:dev".to_string(), "model:m".to_string()];
        assert_eq!(who_answers("dev", &all, "model:m"), "worker:dev");
        assert_eq!(who_answers("", &all, "model:m"), "model:m");
        assert_eq!(who_answers("gone", &all, "model:m"), "model:m");
    }

    #[test]
    fn an_export_holds_everything_under_a_safe_name() {
        let text = exported(&[turn(1), turn(2)]);
        assert_eq!(text.matches("## You").count(), 2);
        assert!(text.contains("q2") && text.contains("a1"));
        assert_eq!(file_name("../../etc: a/b?"), "etc-a-b.md");
        assert_eq!(file_name("?!"), "chat.md");
        assert!(file_name(&"x".repeat(500)).len() < 50);
    }
}

//! Pieces that every page uses. Texts given to them are already translated.

use crate::{
    api::{Kind, Problem},
    words::{apart, t, tf},
};
use leptos::{html, prelude::*};
use std::{future::Future, time::Duration};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

// ---- screen readers and focus

fn by_id(id: &str) -> Option<web_sys::HtmlElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id(id)?
        .dyn_into()
        .ok()
}

/// Read out once, without moving the focus.
pub fn say(text: &str) {
    let text = text.to_string();
    if let Some(e) = by_id("say") {
        e.set_text_content(None);
        set_timeout(
            move || e.set_text_content(Some(&text)),
            Duration::from_millis(50),
        );
    }
}

/// A problem that belongs to no part of the page. Empty text removes it.
pub fn trouble(text: &str) {
    if let Some(e) = by_id("trouble") {
        e.set_text_content(Some(text));
    }
}

pub fn focus(id: &str) {
    if let Some(e) = by_id(id) {
        let _ = e.focus();
    }
}

/// Focus the first thing in the element that can be used.
pub fn focus_in(id: &str) {
    let first = by_id(id).and_then(|e| {
        e.query_selector("a, button:not(:disabled), input")
            .ok()
            .flatten()
    });
    if let Some(e) = first.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        // The menu becomes visible only after this event.
        request_animation_frame(move || {
            let _ = e.focus();
        });
    }
}

pub fn narrow() -> bool {
    window()
        .match_media("(max-width: 47.5em)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}

/// Number of the card that has the focus, to return there after it is drawn
/// again.
fn focused_card() -> Option<u32> {
    let card = document().active_element()?.closest(".card").ok()??;
    let all = document().query_selector_all("#page .card").ok()?;
    (0..all.length()).find(|i| all.get(*i).is_some_and(|c| c.is_same_node(Some(&card))))
}

/// Whether the user is at a card, which should then not change by itself.
pub fn reading_card() -> bool {
    focused_card().is_some()
}

/// Bring the card with this name into view and focus it.
pub fn to_card(name: &str) {
    let name = name.to_string();
    request_animation_frame(move || {
        let Ok(all) = document().query_selector_all("#page .card") else {
            return;
        };
        let card = (0..all.length())
            .filter_map(|i| all.get(i)?.dyn_into::<web_sys::HtmlElement>().ok())
            .find(|c| c.get_attribute("aria-label").as_ref() == Some(&name));
        if let Some(card) = card {
            let _ = card.set_attribute("tabindex", "-1");
            let _ = card.focus();
            card.scroll_into_view();
        }
    });
}

fn return_to(card: u32) {
    request_animation_frame(move || {
        let lost = document()
            .active_element()
            .is_none_or(|e| e.tag_name() == "BODY");
        let Ok(all) = document().query_selector_all("#page .card") else {
            return;
        };
        if !lost {
            return;
        }
        let near = all.get(card.min(all.length().saturating_sub(1)));
        match near.and_then(|c| c.dyn_into::<web_sys::HtmlElement>().ok()) {
            Some(e) => {
                let _ = e.set_attribute("tabindex", "-1");
                let _ = e.focus();
            }
            None => focus("title"),
        }
    });
}

// ---- states

pub fn loading() -> impl IntoView {
    view! {
        <div class="glass" role="status">
            <span>{t("Loading…")}</span>
        </div>
    }
}

/// Stands in an answer until its first word comes.
pub fn waiting(text: String) -> impl IntoView {
    view! {
        <div class="glass small" role="status">
            <span>{text}</span>
        </div>
    }
}

/// Nothing is here yet, and what to do about it.
pub fn empty(text: String) -> impl IntoView {
    view! { <p class="told none">{text}</p> }
}

/// A short remark.
pub fn told(text: String) -> impl IntoView {
    view! { <p class="told">{text}</p> }
}

/// A remark that asks for attention.
pub fn look(text: String) -> impl IntoView {
    view! { <p class="told look">{text}</p> }
}

/// Any failure: what happened, what to do next, and a button for it. The kinds
/// look and read differently.
pub fn problem(p: Problem, again: Option<Callback<()>>) -> impl IntoView {
    let (title, next) = match p.kind {
        Kind::Denied => (
            t("Not allowed"),
            t("Change what is allowed, or do it another way."),
        ),
        Kind::Offline => (
            t("No connection"),
            t("Your work is kept. Try again when it is back."),
        ),
        Kind::Expired => (
            t("This page is too old"),
            t("Open Langrad again. Your work is kept."),
        ),
        Kind::Throttled => (
            t("Too many at once"),
            match p.wait {
                Some(n) => tf("Try again in {n} seconds.", &[("n", &n)]),
                None => t("Wait a moment, then try again."),
            },
        ),
        Kind::Failed => (t("That did not work"), String::new()),
    };
    // A page that is too old cannot get in again by itself.
    let again = again.filter(|_| p.kind != Kind::Expired);
    let wait = RwSignal::new(p.wait.filter(|_| p.kind == Kind::Throttled).is_some());
    if let Some(n) = p.wait {
        set_timeout(
            move || {
                wait.try_set(false);
            },
            Duration::from_secs(n.into()),
        );
    }
    view! {
        <div class="problem" role="alert">
            <strong>{title}</strong>
            <p class="wrong">{p.text}</p>
            {(!next.is_empty()).then(|| told(next))}
            {again
                .map(|again| {
                    view! {
                        <button
                            type="button"
                            class="quiet"
                            disabled=wait
                            on:click=move |_| again.run(())
                        >
                            {t("Try again")}
                        </button>
                    }
                })}
        </div>
    }
}

/// Data for a page that is asked for now, and again after a change.
pub struct Loaded<T: Send + Sync + 'static> {
    state: RwSignal<Option<Result<T, Problem>>>,
    round: RwSignal<u32>,
}

impl<T: Send + Sync + 'static> Clone for Loaded<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for Loaded<T> {}

/// Ask for data. `get` runs again when a signal it reads changes.
///
/// `let notes = load(|| api::call::<Vec<Note>>("notes", json!({})));`
pub fn load<T, F>(get: impl Fn() -> F + 'static) -> Loaded<T>
where
    T: Send + Sync + 'static,
    F: Future<Output = Result<T, Problem>> + 'static,
{
    let all = Loaded {
        state: RwSignal::new(None),
        round: RwSignal::new(0),
    };
    let asked = StoredValue::new(0u32);
    Effect::new(move |_| {
        all.round.track();
        let job = get();
        let mine = asked.get_value() + 1;
        asked.set_value(mine);
        spawn_local(async move {
            let done = job.await;
            // The page is gone, or a later question is on its way.
            if asked.try_get_value() != Some(mine) {
                return;
            }
            let card = focused_card();
            all.state.try_set(Some(done));
            if let Some(card) = card {
                return_to(card);
            }
        });
    });
    all
}

impl<T: Clone + Send + Sync + 'static> Loaded<T> {
    /// Ask again. What is on screen stays until the answer is here.
    pub fn again(self) {
        self.round.try_update(|n| *n += 1);
    }

    /// The data, once it is here.
    pub fn get(self) -> Option<T> {
        self.state.get()?.ok()
    }

    /// Draw the data, or the state it is in.
    pub fn show<V: IntoView + 'static>(
        self,
        draw: impl Fn(T) -> V + Send + 'static,
    ) -> impl IntoView {
        move || match self.state.get() {
            None => loading().into_any(),
            Some(Ok(data)) => draw(data).into_any(),
            Some(Err(p)) => problem(p, Some(Callback::new(move |()| self.again()))).into_any(),
        }
    }
}

// ---- buttons, forms, lists, dialogs

#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    Main,
    Quiet,
    /// Cannot be taken back: the first press only asks this question
    Sure(String),
}

/// A button that does something slow and shows its own problem. `about` tells
/// buttons with the same name apart for screen readers; it may be empty.
pub fn action<F>(
    name: String,
    about: String,
    look: Look,
    act: impl Fn() -> F + 'static,
) -> impl IntoView
where
    F: Future<Output = Result<(), Problem>> + 'static,
{
    let (working, asking) = (RwSignal::new(false), RwSignal::new(false));
    let failed = RwSignal::new(None::<Problem>);
    let question = match &look {
        Look::Sure(q) => Some(q.clone()),
        _ => None,
    };
    let quiet = look != Look::Main;
    let shown = {
        let question = question.clone();
        move || match &question {
            Some(q) if asking.get() => q.clone(),
            _ => name.clone(),
        }
    };
    let label = {
        let shown = shown.clone();
        move || (!about.is_empty()).then(|| format!("{}: {about}", shown()))
    };
    let press = move |_| {
        if let (Some(q), false) = (&question, asking.get_untracked()) {
            asking.set(true);
            say(q);
            set_timeout(
                move || {
                    asking.try_set(false);
                },
                Duration::from_secs(10),
            );
            return;
        }
        asking.set(false);
        failed.set(None);
        working.set(true);
        let job = act();
        spawn_local(async move {
            let done = job.await;
            working.try_set(false);
            if let Err(p) = done {
                failed.try_set(Some(p));
            }
        });
    };
    view! {
        <button
            type="button"
            class:quiet=quiet
            class:sure=asking
            // Stays focusable, so that the keyboard keeps its place.
            aria-disabled=move || working.get().then_some("true")
            aria-label=label
            on:blur=move |_| asking.set(false)
            on:click=move |e| {
                if !working.get_untracked() {
                    press(e)
                }
            }
        >
            {shown}
        </button>
        {move || failed.get().map(|p| small_problem(&p))}
    }
}

/// One line for a problem next to the thing that caused it.
pub fn small_problem(p: &Problem) -> impl IntoView + use<> {
    view! { <p class="told wrong" role="alert">{p.text.clone()}</p> }
}

/// A row of buttons.
pub fn acts(buttons: impl IntoView) -> impl IntoView {
    view! { <div class="acts">{buttons}</div> }
}

/// A text input with its label. `id` must be the only one on the page.
pub fn field(id: &'static str, label: String, value: RwSignal<String>) -> impl IntoView {
    view! {
        <label for=id>{label}</label>
        <input id=id dir="auto" prop:value=value on:input=move |e| value.set(event_target_value(&e))/>
    }
}

/// An input for several lines, with its label.
pub fn area(id: &'static str, label: String, value: RwSignal<String>) -> impl IntoView {
    view! {
        <label for=id>{label}</label>
        <textarea
            id=id
            dir="auto"
            rows="4"
            prop:value=value
            on:input=move |e| value.set(event_target_value(&e))
        ></textarea>
    }
}

pub fn check(label: String, value: RwSignal<bool>) -> impl IntoView {
    view! {
        <label class="check">
            <input
                type="checkbox"
                prop:checked=value
                on:change=move |e| value.set(event_target_checked(&e))
            />
            {label}
        </label>
    }
}

/// A choice from a list of values and names.
pub fn choice(
    id: &'static str,
    label: String,
    all: Vec<(String, String)>,
    value: RwSignal<String>,
) -> impl IntoView {
    view! {
        <label for=id>{label}</label>
        <select id=id on:change=move |e| value.set(event_target_value(&e))>
            {all
                .into_iter()
                .map(|(v, name)| {
                    let chosen = v == value.get_untracked();
                    view! {
                        <option value=v selected=chosen>
                            {name}
                        </option>
                    }
                })
                .collect_view()}
        </select>
    }
}

/// A form that sends with Enter or its button and shows its own problem.
pub fn form<F>(send: String, fields: impl IntoView, act: impl Fn() -> F + 'static) -> impl IntoView
where
    F: Future<Output = Result<(), Problem>> + 'static,
{
    let working = RwSignal::new(false);
    let failed = RwSignal::new(None::<Problem>);
    let submit = move |e: web_sys::SubmitEvent| {
        e.prevent_default();
        if working.get_untracked() {
            return;
        }
        failed.set(None);
        working.set(true);
        let job = act();
        spawn_local(async move {
            let done = job.await;
            working.try_set(false);
            if let Err(p) = done {
                failed.try_set(Some(p));
            }
        });
    };
    view! {
        <form class="job" on:submit=submit>
            {fields}
            <button aria-disabled=move || working.get().then_some("true")>{send}</button>
            {move || failed.get().map(|p| small_problem(&p))}
        </form>
    }
}

/// A titled box. `name` is also read out by screen readers.
pub fn card(name: String, inside: impl IntoView) -> impl IntoView {
    let label = name.clone();
    view! {
        <article class="card" aria-label=label>
            <h3 dir="auto">{name}</h3>
            {inside}
        </article>
    }
}

/// The first lines of a page.
pub fn intro(title: String, text: String) -> impl IntoView {
    view! {
        <div class="intro">
            <h2>{title}</h2>
            <p>{text}</p>
        </div>
    }
}

/// Names and values under each other.
pub fn facts(all: Vec<(String, String)>) -> impl IntoView {
    view! {
        <dl class="facts">
            {all
                .into_iter()
                .map(|(name, value)| {
                    view! {
                        <div>
                            <dt>{name}</dt>
                            <dd dir="auto">{value}</dd>
                        </div>
                    }
                })
                .collect_view()}
        </dl>
    }
}

pub fn progress(label: String, percent: impl Fn() -> f64 + Send + 'static) -> impl IntoView {
    view! { <progress max="100" aria-label=label prop:value=percent></progress> }
}

/// A window over the page. Escape and the button close it, and the focus
/// returns to where it was.
pub fn dialog<V: IntoView + 'static>(
    open: RwSignal<bool>,
    title: String,
    inside: impl Fn() -> V + Send + 'static,
) -> impl IntoView {
    let node = NodeRef::<html::Dialog>::new();
    Effect::new(move |_| {
        if let Some(d) = node.get() {
            match open.get() {
                true if !d.open() => {
                    let _ = d.show_modal();
                }
                false => d.close(),
                _ => {}
            }
        }
    });
    let label = title.clone();
    view! {
        <dialog node_ref=node aria-label=label on:close=move |_| open.set(false)>
            <h2>{title}</h2>
            {move || open.get().then(&inside)}
            <button type="button" class="quiet" on:click=move |_| open.set(false)>
                {t("Close")}
            </button>
        </dialog>
    }
}

// ---- text with code blocks, lists and emphasis; never as HTML

#[derive(Debug, PartialEq)]
enum Block {
    Code(String),
    Head(String),
    Text(String),
    List(Option<u32>, Vec<String>),
}

/// Number and text of a list line; no number for a line with a dash.
fn item(line: &str) -> Option<(Option<u32>, &str)> {
    let line = line.trim_start();
    if let Some(rest) = line.strip_prefix(['-', '*']) {
        return rest
            .starts_with(char::is_whitespace)
            .then(|| (None, rest.trim_start()));
    }
    let (n, rest) = line.split_once('.')?;
    let n = n.parse().ok()?;
    rest.starts_with(char::is_whitespace)
        .then(|| (Some(n), rest.trim_start()))
}

fn head(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    let marks = line.len() - rest.len();
    ((1..=6).contains(&marks) && rest.starts_with(' ')).then(|| rest.trim_start())
}

fn blocks(text: &str) -> Vec<Block> {
    let mut all: Vec<Block> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let mut open = false; // whether the last block goes on
    for line in text.lines() {
        if line.starts_with("```") {
            match code.take() {
                Some(lines) => all.push(Block::Code(lines.join("\n"))),
                None => code = Some(Vec::new()),
            }
            open = false;
        } else if let Some(lines) = &mut code {
            lines.push(line);
        } else if let Some((n, words)) = item(line) {
            match all.last_mut() {
                Some(Block::List(first, items)) if first.is_some() == n.is_some() => {
                    items.push(words.into());
                }
                _ => all.push(Block::List(n, vec![words.into()])),
            }
            open = false;
        } else if line.trim().is_empty() {
            open = false;
        } else if let Some(words) = head(line) {
            all.push(Block::Head(words.into()));
            open = false;
        } else {
            match all.last_mut() {
                Some(Block::Text(words)) if open => {
                    words.push('\n');
                    words.push_str(line);
                }
                _ => all.push(Block::Text(line.into())),
            }
            open = true;
        }
    }
    // An answer that is still being written can end inside code.
    all.extend(code.map(|lines| Block::Code(lines.join("\n"))));
    all
}

fn inline(text: &str) -> Vec<AnyView> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['`', '*']) {
        let mark = if rest[at..].starts_with('`') {
            "`"
        } else if rest[at..].starts_with("**") {
            "**"
        } else {
            out.push(rest[..=at].to_string().into_any());
            rest = &rest[at + 1..];
            continue;
        };
        let after = &rest[at + mark.len()..];
        match after.split_once(mark) {
            Some((inside, next)) if !inside.is_empty() => {
                out.push(rest[..at].to_string().into_any());
                let inside = inside.to_string();
                out.push(if mark == "`" {
                    view! { <code>{inside}</code> }.into_any()
                } else {
                    view! { <strong>{inside}</strong> }.into_any()
                });
                rest = next;
            }
            _ => {
                let end = at + mark.len();
                out.push(rest[..end].to_string().into_any());
                rest = &rest[end..];
            }
        }
    }
    out.push(rest.to_string().into_any());
    out
}

/// Text from a model or a person, drawn with its lists and code.
pub fn rich(text: &str) -> impl IntoView + use<> {
    let all: Vec<_> = blocks(text)
        .into_iter()
        .map(|b| match b {
            Block::Code(c) => view! {
                <pre tabindex="0">
                    <code>{c}</code>
                </pre>
            }
            .into_any(),
            Block::Head(h) => view! { <h4>{inline(&h)}</h4> }.into_any(),
            Block::Text(p) => view! { <p>{inline(&p)}</p> }.into_any(),
            Block::List(first, items) => {
                let items: Vec<_> = items
                    .iter()
                    .map(|i| view! { <li>{inline(i)}</li> })
                    .collect();
                match first {
                    Some(n) => view! { <ol start=n.to_string()>{items}</ol> }.into_any(),
                    None => view! { <ul>{items}</ul> }.into_any(),
                }
            }
        })
        .collect();
    view! {
        <div class="rich" dir="auto">
            {all}
        </div>
    }
}

/// The lines of a change. A file starts with two header lines before an @@
/// line; every other line is shown, whatever it looks like.
fn diff_lines(diff: &str) -> Vec<(&'static str, &str)> {
    let lines: Vec<&str> = diff.trim_end().split('\n').collect();
    let starts = |i: usize| {
        let at = |i: usize, with| lines.get(i).is_some_and(|l: &&str| l.starts_with(with));
        at(i, "--- ") && at(i + 1, "+++ ") && at(i + 2, "@@ ")
    };
    (0..lines.len())
        .filter(|i| !starts(*i))
        .map(|i| match lines[i] {
            l if i > 0 && starts(i - 1) => ("file", &l[4..]),
            l if l.starts_with('+') => ("add", l),
            l if l.starts_with('-') => ("cut", l),
            l => ("", l),
        })
        .collect()
}

/// What a change adds and removes. `name` is read out by screen readers.
pub fn diff(name: String, text: &str) -> impl IntoView + use<> {
    let lines: Vec<_> = diff_lines(text)
        .into_iter()
        .map(|(kind, line)| view! { <span class=kind>{format!("{line}\n")}</span> })
        .collect();
    view! {
        <pre class="diff" tabindex="0" role="group" aria-label=name>
            {lines}
        </pre>
    }
}

/// Several short facts in one line.
pub fn line(all: &[String]) -> String {
    let all: Vec<_> = all
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| apart(s))
        .collect();
    all.join(" · ")
}

/// Save text or data as a file through the browser's own download.
pub fn save(name: &str, kind: &str, text: &str) {
    let make = || {
        let parts = js_sys::Array::of1(&text.into());
        let options = web_sys::BlobPropertyBag::new();
        options.set_type(kind);
        let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).ok()?;
        let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
        let link: web_sys::HtmlAnchorElement =
            document().create_element("a").ok()?.dyn_into().ok()?;
        link.set_href(&url);
        link.set_download(name);
        link.click();
        set_timeout(
            move || {
                let _ = web_sys::Url::revoke_object_url(&url);
            },
            Duration::from_secs(10),
        );
        Some(())
    };
    if make().is_none() {
        trouble(&t("The browser did not save the file."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_cut_into_blocks() {
        let text =
            "# Title\none\ntwo\n\n- a\n* b\n1. c\n2. d\n```rust\n- code\n```\nend\n```\nopen";
        let s = |t: &str| t.to_string();
        assert_eq!(
            blocks(text),
            [
                Block::Head(s("Title")),
                Block::Text(s("one\ntwo")),
                Block::List(None, vec![s("a"), s("b")]),
                Block::List(Some(1), vec![s("c"), s("d")]),
                Block::Code(s("- code")),
                Block::Text(s("end")),
                Block::Code(s("open")),
            ]
        );
        assert!(blocks("").is_empty());
        for odd in ["*", "**", "`", "1.", "-", "#", "#x", "1.5 is", "é**", "`é"] {
            assert_eq!(blocks(odd), [Block::Text(s(odd))], "{odd}");
        }
    }

    #[test]
    fn a_change_shows_every_line_that_only_looks_like_a_header() {
        let diff = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n--- old\n+++ new\n same\n--- a/y\n+++ b/y\n@@ -1 +1 @@\n-z\n";
        let kinds: Vec<_> = diff_lines(diff);
        assert_eq!(
            kinds,
            [
                ("file", "b/x"),
                ("", "@@ -1 +1 @@"),
                ("cut", "--- old"),
                ("add", "+++ new"),
                ("", " same"),
                ("file", "b/y"),
                ("", "@@ -1 +1 @@"),
                ("cut", "-z"),
            ]
        );
    }
}

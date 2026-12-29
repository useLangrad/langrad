//! Search in one project or in all of them.

use super::{Section, address, kind_name};
use crate::{
    api::{self, Problem},
    parts::*,
    words::{t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Deserialize)]
struct Hit {
    project: String,
    project_name: String,
    archived: bool,
    kind: String,
    title: String,
    part: String,
    added: i64,
}

#[derive(Clone, Default, Deserialize)]
struct Found {
    hits: Vec<Hit>,
    total: u64,
    partial: bool,
    suggestions: Vec<String>,
}

const KINDS: [&str; 9] = [
    "project",
    "chat",
    "note",
    "file",
    "task",
    "worker",
    "version",
    "correction",
    "change",
];

/// Year, month from 1 and day of `2027-03-09`, as a date field gives it.
fn day(text: &str) -> Option<(u32, i32, i32)> {
    let mut parts = text.split('-');
    let mut next = || parts.next()?.parse::<u32>().ok();
    let (y, m, d) = (next()?, next()?, next()?);
    let good = (1970..10_000).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d);
    (good && parts.next().is_none()).then_some((y, m as i32, d as i32))
}

/// Start of a day where the reader is, in seconds since 1970.
fn start_of(text: &str, later: i32) -> Option<i64> {
    let (y, m, d) = day(text)?;
    let date = js_sys::Date::new_with_year_month_day(y, m - 1, d + later);
    Some((date.get_time() / 1000.0) as i64)
}

#[derive(Clone, Copy)]
struct Filters {
    words: RwSignal<String>,
    kind: RwSignal<String>,
    archived: RwSignal<bool>,
    since: RwSignal<String>,
    until: RwSignal<String>,
}

impl Filters {
    fn body(self, project: &Option<String>, skip: usize) -> Value {
        let mut body = json!({
            "words": self.words.get_untracked().trim(),
            "archived": self.archived.get_untracked(),
            "limit": 20,
            "skip": skip,
        });
        if let Some(p) = project {
            body["project"] = json!(p);
        }
        let kind = self.kind.get_untracked();
        if !kind.is_empty() {
            body["kind"] = json!(kind);
        }
        if let Some(at) = start_of(&self.since.get_untracked(), 0) {
            body["since"] = json!(at);
        }
        if let Some(at) = start_of(&self.until.get_untracked(), 1) {
            body["until"] = json!(at - 1);
        }
        body
    }
}

pub fn search(project: Option<String>) -> impl IntoView {
    let f = Filters {
        words: RwSignal::new(String::new()),
        kind: RwSignal::new(String::new()),
        archived: RwSignal::new(project.is_some()),
        since: RwSignal::new(String::new()),
        until: RwSignal::new(String::new()),
    };
    let found = RwSignal::new(None::<Found>);
    let suggested = RwSignal::new(Vec::<String>::new());
    let typed = StoredValue::new(0u32);
    let one = project.is_some();
    let within = StoredValue::new(project);

    let look_up = move || async move {
        if f.words.get_untracked().trim().is_empty() {
            return Err(Problem {
                text: t("Write what to look for first."),
                ..Problem::failed("no words")
            });
        }
        let body = f.body(&within.get_value(), 0);
        let new: Found = api::call("project-search", body).await?;
        say(&tf("Found: {n}", &[("n", &new.total)]));
        found.try_set(Some(new));
        Ok(())
    };
    // Asked only after a pause in typing.
    let suggest = move || {
        typed.update_value(|n| *n += 1);
        let mine = typed.get_value();
        set_timeout(
            move || {
                if typed.try_get_value() != Some(mine) {
                    return;
                }
                let start = f.words.get_untracked();
                if start.trim().chars().count() < 2 {
                    suggested.set(Vec::new());
                    return;
                }
                leptos::task::spawn_local(async move {
                    // Without suggestions the search itself still works.
                    let all = api::call("project-suggest", json!({"start": start})).await;
                    if typed.try_get_value() == Some(mine) {
                        suggested.try_set(all.unwrap_or_default());
                    }
                });
            },
            Duration::from_millis(400),
        );
    };
    let kinds = std::iter::once((String::new(), t("Everything")))
        .chain(KINDS.iter().map(|k| (k.to_string(), kind_name(k))))
        .collect();
    let fields = view! {
        <label for="find-words">{t("Words")}</label>
        <input
            id="find-words"
            type="search"
            dir="auto"
            list="find-list"
            autocomplete="off"
            prop:value=f.words
            on:input=move |e| {
                f.words.set(event_target_value(&e));
                suggest();
            }
        />
        <datalist id="find-list">
            {move || {
                suggested.get().into_iter().map(|s| view! { <option value=s></option> }).collect_view()
            }}
        </datalist>
        {choice("find-kind", t("Kind"), kinds, f.kind)}
        <label for="find-since">{t("Added from")}</label>
        <input
            id="find-since"
            type="date"
            on:input=move |e| f.since.set(event_target_value(&e))
        />
        <label for="find-until">{t("Added until")}</label>
        <input
            id="find-until"
            type="date"
            on:input=move |e| f.until.set(event_target_value(&e))
        />
        {(!one).then(|| check(t("Also in archived projects"), f.archived))}
    };
    view! {
        {form(t("Search"), fields, look_up)}
        {move || {
            found
                .get()
                .map(|now| {
                    let more = now.hits.len();
                    let left = (now.total as usize).saturating_sub(more);
                    view! {
                        {told(tf("Found: {n}", &[("n", &now.total)]))}
                        {now
                            .partial
                            .then(|| look(
                                t("There is too much text to search all of it. Use more filters."),
                            ))}
                        {now
                            .suggestions
                            .into_iter()
                            .map(|word| {
                                let shown = tf("Search for {word}", &[("word", &word)]);
                                action(
                                    shown,
                                    String::new(),
                                    Look::Quiet,
                                    move || {
                                        f.words.set(word.clone());
                                        look_up()
                                    },
                                )
                            })
                            .collect_view()}
                        {now.hits.into_iter().map(|h| hit(h, one)).collect_view()}
                        {(left > 0 && more > 0)
                            .then(|| {
                                action(
                                    t("Show more"),
                                    String::new(),
                                    Look::Quiet,
                                    move || async move {
                                        let body = f.body(&within.get_value(), more);
                                        let next: Found = api::call("project-search", body).await?;
                                        found
                                            .try_update(|all| {
                                                if let Some(all) = all {
                                                    // An empty page ends it, even if things
                                                    // were erased meanwhile.
                                                    if next.hits.is_empty() {
                                                        all.total = all.hits.len() as u64;
                                                    }
                                                    all.hits.extend(next.hits);
                                                }
                                            });
                                        Ok(())
                                    },
                                )
                            })}
                    }
                })
        }}
    }
}

fn hit(h: Hit, one: bool) -> impl IntoView {
    let href = format!("#/projects/{}", address(&h.project, Section::of(&h.kind)));
    let about = line(&[
        kind_name(&h.kind),
        if one { String::new() } else { h.project_name },
        if h.archived {
            t("Archived")
        } else {
            String::new()
        },
        when(h.added),
    ]);
    let label = h.title.clone();
    view! {
        <article class="card" aria-label=label>
            <h3 dir="auto">
                <a class="link" href=href>
                    {h.title}
                </a>
            </h3>
            {(!h.part.is_empty()).then(|| view! { <p dir="auto">{h.part}</p> })}
            {told(about)}
        </article>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_date_becomes_a_filter() {
        assert_eq!(day("2027-03-09"), Some((2027, 3, 9)));
        for odd in [
            "",
            "2027",
            "2027-13-01",
            "2027-00-10",
            "2027-1-32",
            "1-1-1",
            "2027-01-01-01",
            "x-y-z",
        ] {
            assert_eq!(day(odd), None, "{odd}");
        }
    }
}

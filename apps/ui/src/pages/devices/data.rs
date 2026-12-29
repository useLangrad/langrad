//! Where data is, a copy of it for the user, and erasing it.

use super::Device;
use crate::{
    api::{self, Problem},
    parts::*,
    words::{size, t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Clone, Deserialize)]
struct Copy {
    id: String,
    at: i64,
    why: String,
    bytes: u64,
}

#[derive(Clone, Deserialize)]
struct Copies {
    copies: Vec<Copy>,
}

pub fn places() -> impl IntoView {
    let settings = load(|| api::call::<Value>("settings", json!({})));
    let copies = load(|| api::call::<Copies>("recovery", json!({})));
    let watched = load(|| api::call::<Value>("watch", json!({})));
    let none = || t("Not set up. Nothing is sent.");
    view! {
        {facts(vec![
            (t("Answers and training"), t("On this computer")),
            (
                t("Chats, notes, corrections, projects and versions"),
                t("On this computer, in the folder .langrad of your user. Only your user can open it. It is not encrypted by Langrad."),
            ),
            (t("Connected apps"), none()),
            (t("Backup at another place"), none()),
        ])}
        {move || {
            let looks = settings.get().is_some_and(|s| s["check_updates"] == json!(true));
            let addresses = watched
                .get()
                .and_then(|w| w["watched"].as_array().map(Vec::len))
                .unwrap_or_default();
            view! {
                <h3>{t("What leaves this computer")}</h3>
                <ul>
                    <li>{t("When you download a model: its name and your internet address, to the site that has it.")}</li>
                    {(addresses > 0)
                        .then(|| {
                            view! {
                                <li>
                                    {tf(
                                        "Watched addresses, to the chain service: {n}",
                                        &[("n", &addresses)],
                                    )}
                                </li>
                            }
                        })}
                    {looks.then(|| view! { <li>{t("Once a day a question for updates.")}</li> })}
                    <li>{t("When a paired device is used: sealed messages, through a relay that sees only times, sizes and internet addresses.")}</li>
                </ul>
            }
        }}
        <h3>{t("Safety copies on this computer")}</h3>
        {told(t("What you erase can still be in a copy until that copy is erased."))}
        {copies
            .show(move |all| {
                if all.copies.is_empty() {
                    return empty(t("There are no copies.")).into_any();
                }
                all.copies
                    .into_iter()
                    .map(|c| {
                        let id = c.id;
                        card(
                            when(c.at),
                            view! {
                                {told(line(&[c.why, size(c.bytes)]))}
                                {acts(
                                    action(
                                        t("Erase"),
                                        when(c.at),
                                        Look::Sure(t("Erase for good?")),
                                        move || {
                                            let body = json!({"copy": id});
                                            async move {
                                                api::tell("recovery-forget", body).await?;
                                                copies.again();
                                                Ok(())
                                            }
                                        },
                                    ),
                                )}
                            },
                        )
                    })
                    .collect_view()
                    .into_any()
            })}
    }
}

// ---- export

/// Lists that are exported as they come.
const LISTS: [(&str, &str); 7] = [
    ("notes", "project-notes"),
    ("corrections", "corrections"),
    ("workers", "workers"),
    ("changes", "changes"),
    ("devices", "devices"),
    ("device_record", "devices-history"),
    ("settings", "settings"),
];

fn text_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().into()
}

/// Everything that can be read as text. What could not be read is named in the
/// file and on the page.
async fn collect(working: RwSignal<String>) -> (Value, Vec<String>) {
    let mut all = Map::new();
    let mut missing = Vec::new();
    let mut put = |name: &str, got: Result<Value, Problem>| match got {
        Ok(v) => {
            all.insert(name.into(), v);
        }
        Err(p) => missing.push(format!("{name}: {}", p.text)),
    };
    for (name, path) in LISTS {
        working.try_set(name.into());
        put(name, api::call(path, json!({})).await);
    }
    put("watch", api::call("watch", json!({"all": true})).await);
    match api::call::<Vec<Value>>("chats", json!({"words": ""})).await {
        Err(p) => put("chats", Err(p)),
        Ok(list) => {
            let mut chats = Vec::new();
            for c in list {
                working.try_set(tf("Chats: {n}", &[("n", &(chats.len() + 1))]));
                match api::call::<Value>("open", json!({"chat": c["id"]})).await {
                    Ok(mut whole) => {
                        whole["id"] = c["id"].clone();
                        whole["created"] = c["created"].clone();
                        chats.push(whole);
                    }
                    Err(p) => put(&format!("chat {}", c["id"]), Err(p)),
                }
            }
            put("chats", Ok(json!(chats)));
        }
    }
    match api::call::<Vec<Value>>("project-list", json!({})).await {
        Err(p) => put("projects", Err(p)),
        Ok(list) => {
            let mut projects = Vec::new();
            for p in list {
                working.try_set(text_of(&p["name"]));
                match api::call::<Value>("project-show", json!({"project": p["id"]})).await {
                    Ok(whole) => projects.push(whole),
                    Err(e) => put(&format!("project {}", text_of(&p["name"])), Err(e)),
                }
            }
            put("projects", Ok(json!(projects)));
        }
    }
    let data = json!({"program": "Langrad", "format": 1, "data": all, "missing": missing});
    (data, missing)
}

pub fn export() -> impl IntoView {
    let working = RwSignal::new(String::new());
    let done = RwSignal::new(None::<Vec<String>>);
    view! {
        <p>
            {t("One readable file with chats, notes, corrections, workers, code changes, watched addresses, devices and lists of your projects. It is not encrypted.")}
        </p>
        {told(t("Not in it: models, trained versions and files inside projects. Export each project on its own page."))}
        {acts(
            action(
                t("Save my data"),
                String::new(),
                Look::Main,
                move || async move {
                    done.set(None);
                    let (data, missing) = collect(working).await;
                    working.try_set(String::new());
                    if data["data"].as_object().is_none_or(Map::is_empty) {
                        return Err(Problem {
                            text: t("Nothing could be read, so no file was made."),
                            ..Problem::failed("nothing read")
                        });
                    }
                    let text = serde_json::to_string_pretty(&data)
                        .map_err(|e| Problem::failed(&e.to_string()))?;
                    save("langrad-data.json", "application/json", &text);
                    done.try_set(Some(missing));
                    Ok(())
                },
            ),
        )}
        <div role="status">
            {move || {
                let now = working.get();
                (!now.is_empty())
                    .then(|| told(tf("Reading: {what}", &[("what", &now)])))
            }}
            {move || {
                done.get()
                    .map(|missing| {
                        if missing.is_empty() {
                            return told(t("The file was given to your browser to save.")).into_any();
                        }
                        view! {
                            {look(t("The file was saved, but these parts could not be read:"))}
                            <ul>
                                {missing.into_iter().map(|m| view! { <li>{m}</li> }).collect_view()}
                            </ul>
                        }
                            .into_any()
                    })
            }}
        </div>
    }
}

// ---- erase

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Chats,
    Notes,
    Corrections,
    Projects,
    Watched,
    Devices,
    Copies,
}

impl What {
    /// Copies are last, because they can hold all the others.
    const ALL: [Self; 7] = [
        Self::Chats,
        Self::Notes,
        Self::Corrections,
        Self::Projects,
        Self::Watched,
        Self::Devices,
        Self::Copies,
    ];

    fn name(self) -> String {
        match self {
            Self::Chats => t("Chats"),
            Self::Notes => t("Notes"),
            Self::Corrections => t("Corrections"),
            Self::Projects => t("Projects you own, with the files stored in them"),
            Self::Watched => t("Watched addresses"),
            Self::Devices => t("Access of paired devices"),
            Self::Copies => t("Safety copies on this computer"),
        }
    }

    /// Erases all of it, one by one, and counts. An error stops it; what was
    /// erased before stays erased, and pressing again goes on.
    async fn erase(self, gone: &mut u64) -> Result<(), Problem> {
        let list = |path: &'static str, body: Value| api::call::<Vec<Value>>(path, body);
        match self {
            Self::Chats => {
                for c in list("chats", json!({"words": ""})).await? {
                    api::tell("forget", json!({"chat": c["id"]})).await?;
                    *gone += 1;
                }
            }
            Self::Notes => {
                for n in list("notes", json!({})).await? {
                    api::tell("note-forget", json!({"note": n["id"]})).await?;
                    *gone += 1;
                }
            }
            Self::Corrections => {
                for c in list("corrections", json!({})).await? {
                    api::tell("correction-forget", json!({"id": c["id"]})).await?;
                    *gone += 1;
                }
            }
            Self::Projects => {
                for p in list("project-list", json!({})).await? {
                    if p["role"] != json!("owner") {
                        continue;
                    }
                    let body = json!({"project": p["id"]});
                    let r: Value = api::call("project-delete-ask", body).await?;
                    let body = json!({"project": p["id"], "approval": r["approval"]});
                    api::tell("project-delete", body).await?;
                    *gone += 1;
                }
            }
            Self::Watched => {
                let all: Value = api::call("watch", json!({})).await?;
                for w in all["watched"].as_array().into_iter().flatten() {
                    api::tell("watch-remove", json!({"id": w["id"]})).await?;
                    *gone += 1;
                }
            }
            Self::Devices => {
                let r: Value = api::call("devices-revoke-all", json!({})).await?;
                *gone += r["revoked"].as_u64().unwrap_or_default();
            }
            Self::Copies => {
                let all: Copies = api::call("recovery", json!({})).await?;
                for c in all.copies {
                    api::tell("recovery-forget", json!({"copy": c.id})).await?;
                    *gone += 1;
                }
            }
        }
        Ok(())
    }
}

type Done = Vec<(What, u64, Option<Problem>)>;

pub fn erase(devices: Loaded<Vec<Device>>) -> impl IntoView {
    let chosen = What::ALL.map(|w| (w, RwSignal::new(false)));
    let done = RwSignal::new(Done::new());
    view! {
        <fieldset class="job">
            <legend>{t("What to erase")}</legend>
            {chosen.into_iter().map(|(w, on)| check(w.name(), on)).collect_view()}
        </fieldset>
        {told(t("Erased data cannot be brought back. Versions that already learned from a correction keep what they learned until you undo them."))}
        {acts(
            action(
                t("Erase the chosen data"),
                String::new(),
                Look::Sure(t("Erase for good?")),
                move || async move {
                    done.set(Done::new());
                    let all: Vec<_> = chosen
                        .iter()
                        .filter(|(_, on)| on.get_untracked())
                        .map(|(w, _)| *w)
                        .collect();
                    if all.is_empty() {
                        return Err(Problem {
                            text: t("Choose something first."),
                            ..Problem::failed("nothing chosen")
                        });
                    }
                    for what in all {
                        let mut gone = 0;
                        let failed = what.erase(&mut gone).await.err();
                        done.try_update(|d| d.push((what, gone, failed)));
                    }
                    devices.again();
                    Ok(())
                },
            ),
        )}
        <div role="status">
            {move || {
                done.get()
                    .into_iter()
                    .map(|(what, n, failed)| {
                        let text = format!("{}: {}", what.name(), tf("{n} erased", &[("n", &n)]));
                        view! {
                            {told(text)}
                            {failed
                                .map(|p| {
                                    view! {
                                        {look(t("Not everything was erased. Press the button again to go on."))}
                                        {small_problem(&p)}
                                    }
                                })}
                        }
                    })
                    .collect_view()
            }}
        </div>
        <details>
            <summary>{t("Erase everything, also workers, versions, models and the record")}</summary>
            <p>
                {t("Close Langrad and delete the folder .langrad in the folder of your user. Switch off nightly learning first. Files you exported and backups of your computer are not in that folder.")}
            </p>
        </details>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_erased_after_everything_that_is_in_them() {
        assert_eq!(What::ALL.last(), Some(&What::Copies));
        for (i, what) in What::ALL.iter().enumerate() {
            assert!(!What::ALL[i + 1..].contains(what));
        }
    }

    #[test]
    fn every_exported_part_has_its_own_name() {
        let mut names: Vec<_> = LISTS.iter().map(|(n, _)| *n).collect();
        names.extend(["watch", "chats", "projects"]);
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}

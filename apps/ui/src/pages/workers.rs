//! Workers, their versions, and the models they start from.

use crate::{
    api::{self, Problem},
    parts::*,
    shell::{App, Page, app, go},
    words::{mark, size, t, tf},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, Deserialize)]
pub struct Worker {
    pub name: String,
    pub model: String,
    /// Version in use; 0 is the untrained model
    pub using: i64,
    pub versions: Vec<Version>,
}

#[derive(Clone, Deserialize)]
pub struct Version {
    pub number: i64,
    pub note: String,
    pub active: bool,
    pub rejected: bool,
}

#[derive(Clone, Deserialize)]
pub struct Model {
    pub name: String,
    pub license: String,
    /// Who published it
    pub by: Option<String>,
    pub installed: bool,
    pub bytes: u64,
    /// False for models that hear, speak or draw
    #[serde(default = "yes")]
    pub chats: bool,
    /// The best one for this computer
    #[serde(default)]
    pub suggested: bool,
}

fn yes() -> bool {
    true
}

pub fn version_name(n: i64) -> String {
    match n {
        0 => t("Untrained model"),
        n => tf("Version {n}", &[("n", &n)]),
    }
}

pub fn workers() -> Loaded<Vec<Worker>> {
    load(|| api::call("workers", json!({})))
}

pub fn models() -> Loaded<Vec<Model>> {
    load(|| api::call("models", json!({})))
}

/// Refuse while a model works: the server would refuse as well, but later.
fn free(app: App) -> Result<(), Problem> {
    if app.busy.get_untracked() {
        return Err(Problem::failed("Your worker is still busy"));
    }
    Ok(())
}

/// The download that is going on. It continues while other pages are open.
#[derive(Clone, Copy)]
pub struct Download {
    model: RwSignal<Option<String>>,
    percent: RwSignal<f64>,
    failed: RwSignal<Option<(String, String)>>,
}

impl Download {
    pub fn new() -> Self {
        Self {
            model: RwSignal::new(None),
            percent: RwSignal::new(0.0),
            failed: RwSignal::new(None),
        }
    }
}

fn download(app: App, model: String, done: impl Fn() + 'static) {
    let d = app.download;
    if app.busy.get_untracked() {
        d.failed.set(Some((
            model,
            t("Your worker is still busy with something else."),
        )));
        return;
    }
    app.busy.set(true);
    d.failed.set(None);
    d.percent.set(0.0);
    d.model.set(Some(model.clone()));
    spawn_local(async move {
        let body = json!({ "model": model });
        let end = api::stream("install", body, move |line| {
            if let Some(p) = line["percent"].as_f64() {
                d.percent.set(p);
            }
        })
        .await;
        app.busy.set(false);
        d.model.set(None);
        match end {
            Ok(_) => {
                say(&format!("{model}: {}", t("Installed")));
                if let Err(p) = app.refresh().await {
                    trouble(&p.text);
                }
                done();
            }
            Err(p) => {
                let text = match p.cause.contains("stopped") {
                    true => t("Stopped. Nothing was installed."),
                    false => p.text,
                };
                say(&text);
                d.failed.set(Some((model, text)));
            }
        }
    });
}

/// What an offered model is good for.
fn purpose(name: &str) -> Option<String> {
    Some(t(match name {
        "qwen3-1.7b" => {
            mark("The best answers of these models. Needs a computer with 16 GB of memory.")
        }
        "qwen3-0.6b" => mark("Smaller and faster, with simpler answers."),
        "qwen2.5-coder-0.5b" => mark("Made for questions about programming."),
        "smollm2-360m" => mark("Small: for short and simple questions, best in English."),
        "smollm2-135m" => {
            mark("The smallest and fastest. Often wrong, so only for a first try. Best in English.")
        }
        "langrad-tiny" => mark(
            "Langrad's own model, inside the app: no download. Very small and fast, for simple facts, sums and short Rust fixes. Best in English.",
        ),
        "whisper-small" => mark("Turns speech into text."),
        "kokoro-82m" => mark("Reads answers aloud, in English and Hindi."),
        "sdxs-512" => mark("Makes pictures in seconds from a short description in English."),
        _ => return None,
    }))
}

/// A model with its size, rights and download. `note` says more about it,
/// such as whether it fits this computer.
pub fn model_card(m: Model, note: Option<AnyView>, again: Callback<()>) -> impl IntoView {
    let app = app();
    let d = app.download;
    let installed = if m.installed {
        t("Installed")
    } else {
        String::new()
    };
    let rights = tf("Licence: {name}", &[("name", &m.license)]);
    let about = line(&[size(m.bytes), rights, installed]);
    let changed = m.name.ends_with("-uncensored").then(|| {
        let by = m.by.clone().unwrap_or_default();
        told(tf(
            "Uncensored: refuses fewer questions. Changed by {name}, not by Qwen. Its answers can be wrong or offensive.",
            &[("name", &by)],
        ))
    });
    let good = purpose(&m.name).map(told);
    let best = m.suggested.then(|| look(t("Suggested for this computer")));
    let name = m.name.clone();
    let get = move || {
        if m.installed && !m.chats {
            return None;
        }
        if m.installed {
            let id = format!("model:{name}");
            let chat = move || {
                app.who.set(id.clone());
                go(Page::Chat, "");
                async { Ok(()) }
            };
            let button = action(t("Chat with this model"), name.clone(), Look::Quiet, chat);
            return Some(acts(button).into_any());
        }
        let name = name.clone();
        if d.model.get().as_ref() == Some(&name) {
            return Some(
                view! {
                    {progress(format!("{}: {name}", t("Download")), move || d.percent.get())}
                    {acts(
                        action(t("Stop"), name, Look::Quiet, || async {
                            api::stop().await;
                            Ok(())
                        }),
                    )}
                }
                .into_any(),
            );
        }
        let failed = d.failed.get().filter(|(n, _)| *n == name);
        let start = name.clone();
        let press = move |_| download(app, start.clone(), move || again.run(()));
        Some(
            view! {
                {failed.map(|(_, why)| view! { <p class="told wrong" role="alert">{why}</p> })}
                {acts(
                    view! {
                        <button
                            type="button"
                            disabled=app.busy
                            aria-label=format!("{}: {name}", t("Download"))
                            on:click=press
                        >
                            {t("Download")}
                        </button>
                    },
                )}
            }
            .into_any(),
        )
    };
    card(
        m.name,
        view! { {told(about)} {changed} {best} {good} {note} {get} },
    )
}

/// The versions of a worker, to use, refuse, or go back.
pub fn versions(w: &Worker, again: Callback<()>) -> impl IntoView + use<> {
    let app = app();
    let rows: Vec<_> = w
        .versions
        .iter()
        .rev()
        .map(|v| {
            let name = version_name(v.number);
            let state = match (v.active, v.rejected) {
                (true, _) => t("In use"),
                (_, true) => t("Refused"),
                _ => String::new(),
            };
            let send = |path: &'static str| {
                let body = json!({ "worker": w.name, "version": v.number });
                move || {
                    let body = body.clone();
                    async move {
                        free(app)?;
                        api::tell(path, body).await?;
                        again.run(());
                        Ok(())
                    }
                }
            };
            let buttons = (!v.active && !v.rejected).then(|| {
                view! {
                    {action(t("Use"), name.clone(), Look::Quiet, send("keep"))}
                    {action(
                        t("Refuse"),
                        name.clone(),
                        Look::Sure(t("Erase this version?")),
                        send("version-reject"),
                    )}
                }
            });
            view! {
                <li>
                    <span>{line(&[name.clone(), state])}</span>
                    <small>{v.note.clone()}</small>
                    {buttons}
                </li>
            }
        })
        .collect();
    let worker = w.name.clone();
    let undo = (w.using != 0).then(|| {
        acts(action(
            t("Undo the last choice"),
            w.name.clone(),
            Look::Quiet,
            move || {
                let body = json!({ "worker": worker });
                async move {
                    free(app)?;
                    api::tell("version-undo", body).await?;
                    again.run(());
                    Ok(())
                }
            },
        ))
    });
    let none = rows.is_empty().then(|| {
        told(t(
            "Not trained yet. Correct its answers and allow it to learn from them.",
        ))
    });
    view! {
        <ul class="versions">{rows}</ul>
        {none}
        {undo}
    }
}

pub fn page() -> impl IntoView {
    let app = app();
    let (all, models) = (workers(), models());
    let again = Callback::new(move |()| {
        all.again();
        models.again();
        spawn_local(async move {
            if let Err(p) = app.refresh().await {
                trouble(&p.text);
            }
        });
    });
    let (name, from) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let create = move || {
        let body = json!({ "name": name.get_untracked().trim(), "model": from.get_untracked() });
        async move {
            free(app)?;
            api::tell("worker-new", body).await?;
            name.set(String::new());
            again.run(());
            Ok(())
        }
    };
    view! {
        {intro(
            t("Your workers"),
            t(
                "A worker learns only from corrections you allow. You choose which version it uses, and can always go back.",
            ),
        )}
        {all
            .show(move |all| {
                if all.is_empty() {
                    return empty(t("You have no worker yet. Give the first one a name."))
                        .into_any();
                }
                all.into_iter()
                    .map(|w| {
                        let using = format!("{}: {}", t("In use"), version_name(w.using));
                        let list = versions(&w, again);
                        card(
                            w.name.clone(),
                            view! {
                                {told(line(&[using, w.model.clone()]))}
                                {list}
                            },
                        )
                    })
                    .collect_view()
                    .into_any()
            })}
        {models
            .show(move |all| {
                let ready: Vec<_> = all
                    .iter()
                    .filter(|m| m.installed && m.chats)
                    .map(|m| (m.name.clone(), m.name.clone()))
                    .collect();
                let new = ready
                    .first()
                    .cloned()
                    .map(|(first, _)| {
                        if !ready.iter().any(|(n, _)| *n == from.get_untracked()) {
                            from.set(first);
                        }
                        form(
                            t("Create"),
                            view! {
                                <label for="worker-name">{t("New worker")}</label>
                                <div class="line">
                                    <input
                                        id="worker-name"
                                        dir="ltr"
                                        required
                                        maxlength="40"
                                        placeholder="developer"
                                        prop:value=name
                                        on:input=move |e| name.set(event_target_value(&e))
                                    />
                                    {choice("worker-model", t("Starts from"), ready, from)}
                                </div>
                            },
                            create,
                        )
                    });
                let first = new
                    .is_none()
                    .then(|| {
                        view! {
                            {intro(
                                t("First, get a model"),
                                t(
                                    "It is downloaded once and then runs on this computer, also without internet. The larger one gives better answers and needs a computer with 16 GB of memory.",
                                ),
                            )}
                            {all
                                .into_iter()
                                .filter(|m| m.chats)
                                .map(|m| model_card(m, None, again))
                                .collect_view()}
                        }
                    });
                view! { {new} {first} }
            })}
    }
}

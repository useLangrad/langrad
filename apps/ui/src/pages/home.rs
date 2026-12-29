//! The first page: whether this computer is fit for it, where to work, a
//! first real task, and what is in use now.

use super::{
    memory,
    settings::Data,
    workers::{self, Model, model_card},
};
use crate::{
    api,
    parts::*,
    shell::{Page, app, go},
    words::{repairs, size, t, tf},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, Deserialize)]
pub struct System {
    version: String,
    state: String,
    device: Device,
    now: Now,
    /// False where code cannot be repaired safely
    sandbox: bool,
    data: Data,
}

#[derive(Clone, Deserialize)]
struct Device {
    chip: Option<String>,
    memory: Option<u64>,
    using: String,
}

#[derive(Clone, Deserialize)]
struct Now {
    disk_free: Option<u64>,
}

#[derive(Debug, PartialEq)]
enum Fit {
    Good,
    /// Works, but the computer becomes slow
    Tight,
    NoMemory,
    NoDisk,
    Unknown,
}

/// A model needs about its own size in memory while it works, and the system
/// and other programs need theirs.
fn fit(m: &Model, memory: Option<u64>, disk: Option<u64>) -> Fit {
    let Some(memory) = memory else {
        return Fit::Unknown;
    };
    if m.bytes + 2_000_000_000 > memory {
        return Fit::NoMemory;
    }
    if !m.installed && disk.is_some_and(|d| d < m.bytes + 1_000_000_000) {
        return Fit::NoDisk;
    }
    match m.bytes * 2 + 6_000_000_000 <= memory {
        true => Fit::Good,
        false => Fit::Tight,
    }
}

pub fn fit_text(m: &Model, s: &System) -> AnyView {
    match fit(m, s.device.memory, s.now.disk_free) {
        Fit::Good => told(t("Fits this computer.")).into_any(),
        Fit::Tight => look(t("Works on this computer, but may be slow.")).into_any(),
        Fit::NoMemory => look(t("Too large for the memory of this computer.")).into_any(),
        Fit::NoDisk => look(t("There is not enough free space on this computer.")).into_any(),
        Fit::Unknown => told(t(
            "Langrad cannot read the memory of this computer, so it cannot say whether this fits.",
        ))
        .into_any(),
    }
}

fn link(page: Page, text: String) -> impl IntoView {
    view! {
        <a class="link" href=format!("#/{}", page.path())>
            {text}
        </a>
    }
}

fn first_task() -> impl IntoView {
    let app = app();
    let ideas = [
        t("Explain Rust ownership with a small example"),
        t("Write a short email asking to move a meeting to Friday"),
        t("What is the difference between a stack and a queue?"),
    ];
    let ask = move |question: String| {
        app.draft.set(question);
        go(Page::Chat, "");
    };
    let own = RwSignal::new(String::new());
    view! {
        {intro(
            t("What do you need?"),
            t(
                "The model runs on this computer, even without internet. If an answer is wrong, correct it, and choose whether your worker may learn from it.",
            ),
        )}
        {form(
            t("Ask"),
            field("own", t("Your question"), own),
            move || async move {
                let question = own.get_untracked().trim().to_string();
                if question.is_empty() {
                    focus("own");
                } else {
                    ask(question);
                }
                Ok(())
            },
        )}
        {ideas
            .map(|idea| {
                let question = idea.clone();
                view! {
                    <button type="button" class="idea" on:click=move |_| ask(question.clone())>
                        {idea}
                    </button>
                }
            })
            .collect_view()}
        {repairs()
            .then(|| {
                view! {
                    <button type="button" class="idea" on:click=move |_| go(Page::Room, "")>
                        {t("Repair a project")}
                    </button>
                }
            })}
    }
}

/// Where work can be done.
fn places() -> impl IntoView {
    view! {
        {card(
            t("On this computer"),
            told(
                t(
                    "Works without internet after one download. No account and no wallet are needed.",
                ),
            ),
        )}
        {card(
            t("In this browser"),
            view! {
                {told(t("Try a very small model without installing anything."))}
                {acts(link(Page::Trial, t("Try in this browser")))}
            },
        )}
        {card(
            t("In the cloud"),
            told(t("Not set up. Langrad has no cloud service yet, so nothing is sent to one.")),
        )}
    }
}

fn status(s: &System) -> impl IntoView + use<> {
    let app = app();
    let notes = memory::notes();
    let who = move || {
        let id = app.who.get();
        app.all
            .get()
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.shown())
            .unwrap_or_else(|| t("None yet"))
    };
    let using = match s.device.using.as_str() {
        "cpu" => t("Processor"),
        "gpu" => t("Graphics card"),
        _ => t("The best one"),
    };
    let chip = s.device.chip.clone().unwrap_or_default();
    let memory = s.device.memory.map(size).unwrap_or_default();
    let device = line(&[chip, memory, using]);
    let kept = move || {
        notes
            .get()
            .map(|n| tf("Notes used in every saved chat: {n}", &[("n", &n.len())]))
            .unwrap_or_default()
    };
    let row = |name: String, value: AnyView| {
        view! {
            <div>
                <dt>{name}</dt>
                <dd dir="auto">{value}</dd>
            </div>
        }
    };
    view! {
        <dl class="facts">
            {row(
                t("Worker"),
                view! { {who} " " {link(Page::Workers, t("Change"))} }.into_any(),
            )}
            {row(t("Computer"), device.into_any())}
            {row(
                t("Memory"),
                view! { {kept} " " {link(Page::Memory, t("Look"))} }.into_any(),
            )}
            {row(
                t("Privacy"),
                view! {
                    {t(
                        "Chats, corrections and code stay on this computer. Langrad uses the internet only for downloads, updates and Crypto watch, when you ask for them.",
                    )}
                    " "
                    {link(Page::Devices, t("Devices and privacy"))}
                }
                    .into_any(),
            )}
            {row(t("Version"), s.version.clone().into_any())}
        </dl>
    }
}

fn paused(state: &str, all: Loaded<System>) -> Option<impl IntoView + use<>> {
    (state == "paused").then(|| {
        view! {
            {look(t("All work is paused."))}
            {acts(
                action(t("Allow work again"), String::new(), Look::Main, move || async move {
                    api::tell("resume", json!({})).await?;
                    all.again();
                    Ok(())
                }),
            )}
        }
    })
}

pub fn page() -> impl IntoView {
    if !api::connected() {
        return view! {
            {intro(
                t("AI workers that run on your own computer"),
                t(
                    "This page is not connected to a Langrad. Open Langrad on your computer, connect to it from here, or try a small model in this browser.",
                ),
            )}
            {acts(
                view! {
                    {link(Page::Trial, t("Try in this browser"))}
                    {link(Page::Remote, t("Use from elsewhere"))}
                },
            )}
        }
        .into_any();
    }
    let app = app();
    let system = load(|| api::call::<System>("system", json!({})));
    let models = workers::models();
    let again = Callback::new(move |()| {
        models.again();
        spawn_local(async move {
            if let Err(p) = app.refresh().await {
                trouble(&p.text);
            }
        });
    });
    let cards = move || {
        let system = system.get();
        models.show(move |all| {
            let ready = all.iter().any(|m| m.installed && m.chats);
            let system = system.clone();
            let list = all
                .into_iter()
                .filter(|m| m.chats)
                .map(|m| {
                    let note = system.as_ref().map(|s| fit_text(&m, s));
                    model_card(m, note, again)
                })
                .collect_view();
            let start = if ready {
                first_task().into_any()
            } else {
                intro(
                    t("First, get a model"),
                    t(
                        "It is downloaded once and then runs on this computer, also without internet. Below each model you see its size, its licence and whether it fits.",
                    ),
                )
                .into_any()
            };
            view! {
                {start}
                {if ready {
                    acts(link(Page::Models, t("Models"))).into_any()
                } else {
                    list.into_any()
                }}
            }
        })
    };
    view! {
        {cards}
        <h2>{t("In use now")}</h2>
        {system
            .show(move |s| {
                let damaged = (s.data.state != "ready")
                    .then(|| {
                        view! {
                            {look(
                                s
                                    .data
                                    .note
                                    .clone()
                                    .unwrap_or_else(|| t("Some saved data is damaged.")),
                            )}
                            {acts(link(Page::Settings, t("Copies and recovery")))}
                        }
                    });
                let closed = (!s.sandbox)
                    .then(|| look(t("Repairing code does not work on this computer.")));
                view! { {damaged} {paused(&s.state, system)} {closed} {status(&s)} }
            })}
        <h2>{t("Where work can be done")}</h2>
        {places()}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_offered_only_where_it_fits() {
        let gb = 1_000_000_000;
        let model = |bytes, installed| Model {
            name: "m".into(),
            license: "MIT".into(),
            by: None,
            installed,
            bytes,
            chats: true,
            suggested: false,
        };
        let large = model(4 * gb, false);
        assert_eq!(fit(&large, Some(16 * gb), Some(50 * gb)), Fit::Good);
        assert_eq!(fit(&large, Some(8 * gb), Some(50 * gb)), Fit::Tight);
        assert_eq!(fit(&large, Some(4 * gb), Some(50 * gb)), Fit::NoMemory);
        assert_eq!(fit(&large, Some(16 * gb), Some(4 * gb)), Fit::NoDisk);
        assert_eq!(
            fit(&model(4 * gb, true), Some(16 * gb), Some(gb)),
            Fit::Good
        );
        assert_eq!(fit(&large, None, None), Fit::Unknown);
    }
}

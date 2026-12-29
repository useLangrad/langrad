//! One project and its parts.

use super::*;
use leptos::html;
use wasm_bindgen_futures::JsFuture;

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Job {
    title: String,
    detail: String,
    state: String,
    worker: String,
    changed: i64,
    revision: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Item {
    id: String,
    kind: String,
    title: String,
    reference: Option<String>,
    added: i64,
    bytes: Option<u64>,
    missing: bool,
    rights: String,
    task: Option<Job>,
}

#[derive(Clone, Deserialize)]
struct Member {
    id: String,
    name: String,
    here: bool,
    role: String,
}

#[derive(Clone, Deserialize)]
struct Person {
    id: String,
    name: String,
    here: bool,
    blocked: bool,
}

#[derive(Clone, Deserialize)]
struct Folder {
    id: String,
    path: String,
}

#[derive(Clone, Deserialize)]
struct Shown {
    project: Project,
    items: Vec<Item>,
    members: Vec<Member>,
    folders: Vec<Folder>,
}

/// The largest file that fits into one request.
const MOST_SENT: f64 = 1_400_000.0;

/// What every part of the page needs.
#[derive(Clone, Copy)]
struct Here {
    id: StoredValue<String>,
    all: Loaded<Shown>,
    /// The item whose content is shown over the page
    looking: RwSignal<Option<(String, String, Value)>>,
    rights: RwSignal<Option<Item>>,
    task: RwSignal<Option<Item>>,
}

impl Here {
    /// A request about this project.
    fn body(self, mut more: Value) -> Value {
        more["project"] = json!(self.id.get_value());
        more
    }

    fn change(self, path: &'static str, more: Value) -> impl Fn() -> Doing + 'static {
        change(path, self.body(more), self.all)
    }
}

pub fn page(id: String, section: Section) -> impl IntoView {
    let asked = id.clone();
    let all = load(move || {
        let body = json!({"project": asked});
        async move { api::call::<Shown>("project-show", body).await }
    });
    let here = Here {
        id: StoredValue::new(id.clone()),
        all,
        looking: RwSignal::new(None),
        rights: RwSignal::new(None),
        task: RwSignal::new(None),
    };
    let links = Section::ALL
        .into_iter()
        .map(|s| {
            let href = format!("#/projects/{}", address(&id, s));
            view! {
                <a class="to" href=href aria-current=(s == section).then_some("page")>
                    {s.title()}
                </a>
            }
        })
        .collect_view();
    view! {
        <p>
            <a class="link" href="#/projects">
                {t("All projects")}
            </a>
        </p>
        {move || {
            all.get()
                .map(|s| {
                    let p = s.project;
                    let state = if p.archived() {
                        t("Archived. It can be read, searched and exported, but not changed.")
                    } else if p.edited() {
                        String::new()
                    } else {
                        t("You can look at this project, but not change it.")
                    };
                    view! {
                        {intro(p.name, p.about)}
                        {(!state.is_empty()).then(|| look(state))}
                    }
                })
        }}
        <nav class="acts" aria-label=t("Parts of the project")>
            {links}
        </nav>
        <h2>{section.title()}</h2>
        {all.show(move |s| part(here, section, s))}
        {sheets(here)}
    }
}

fn part(here: Here, section: Section, s: Shown) -> AnyView {
    match section {
        Section::About => about(here, s).into_any(),
        Section::Chats => chats(here, s).into_any(),
        Section::Files => files(here, s).into_any(),
        Section::Notes => notes(here, s).into_any(),
        Section::Workers => workers(here, s).into_any(),
        Section::Tasks => tasks(here, s).into_any(),
        Section::Members => members(here, s).into_any(),
        Section::Search => search::search(Some(here.id.get_value())).into_any(),
        Section::Export => export(here, s).into_any(),
    }
}

fn of(items: &[Item], kinds: &[&str]) -> Vec<Item> {
    let mine = |i: &&Item| kinds.contains(&i.kind.as_str());
    items.iter().filter(mine).cloned().collect()
}

// ---- overview

fn about(here: Here, s: Shown) -> impl IntoView {
    let p = s.project;
    let name = RwSignal::new(p.name.clone());
    let text = RwSignal::new(p.about.clone());
    let asked = RwSignal::new(None::<Removal>);
    let archive = if p.archived() {
        action(
            t("Take out of the archive"),
            String::new(),
            Look::Quiet,
            here.change("project-unarchive", json!({})),
        )
        .into_any()
    } else {
        action(
            t("Archive"),
            String::new(),
            Look::Quiet,
            here.change("project-archive", json!({})),
        )
        .into_any()
    };
    let state = if p.archived() {
        t("Archived")
    } else {
        t("In use")
    };
    view! {
        {facts(vec![
            (t("State"), state),
            (t("Your role"), role_name(&p.role)),
            (t("Created"), when(p.created)),
            (t("Changed"), when(p.changed)),
            (t("Contents"), p.items.to_string()),
            (t("Members"), p.members.to_string()),
        ])}
        {p
            .owned()
            .then(|| {
                view! {
                    {(!p.archived())
                        .then(|| {
                            form(
                                t("Save"),
                                view! {
                                    {field("project-name", t("Name"), name)}
                                    {area("project-about", t("What it is about"), text)}
                                },
                                move || async move {
                                    let more = json!({
                                        "name": name.get_untracked(),
                                        "about": text.get_untracked(),
                                    });
                                    api::tell("project-rename", here.body(more)).await?;
                                    here.all.again();
                                    say(&t("Saved"));
                                    Ok(())
                                },
                            )
                        })}
                    {acts(view! {
                        {archive}
                        {action(
                            t("Delete project"),
                            String::new(),
                            Look::Quiet,
                            move || async move {
                                asked.set(None);
                                let r = api::call("project-delete-ask", here.body(json!({}))).await?;
                                asked.set(Some(r));
                                Ok(())
                            },
                        )}
                    })}
                    {move || asked.get().map(|r| removal(here, r))}
                }
            })}
    }
}

#[derive(Clone, Deserialize)]
struct Removal {
    name: String,
    items: u64,
    copies: u64,
    bytes: u64,
    approval: String,
}

fn removal(here: Here, r: Removal) -> impl IntoView {
    let approval = r.approval;
    card(
        tf("Delete {name}?", &[("name", &r.name)]),
        view! {
            {facts(vec![
                (t("Taken out of the project"), r.items.to_string()),
                (
                    t("Stored only here and erased for good"),
                    line(&[r.copies.to_string(), size(r.bytes)]),
                ),
            ])}
            {told(t("Linked chats, workers and files stay where they are."))}
            {acts(
                action(
                    t("Delete project"),
                    String::new(),
                    Look::Sure(t("Delete for good?")),
                    move || {
                        let body = here.body(json!({"approval": approval}));
                        async move {
                            api::tell("project-delete", body).await?;
                            say(&t("The project is deleted."));
                            go(Page::Projects, "");
                            Ok(())
                        }
                    },
                ),
            )}
        },
    )
}

// ---- items

/// Show what an item holds.
fn show(here: Here, i: &Item) -> impl IntoView + use<> {
    let (id, kind, title) = (i.id.clone(), i.kind.clone(), i.title.clone());
    action(t("Show"), i.title.clone(), Look::Quiet, move || {
        let body = here.body(json!({"item": id}));
        let (kind, title) = (kind.clone(), title.clone());
        async move {
            let r: Value = api::call("project-item", body).await?;
            here.looking.set(Some((kind, title, r["content"].clone())));
            Ok(())
        }
    })
}

fn remove(here: Here, i: &Item) -> impl IntoView + use<> {
    // Without a linked original the only copy is here.
    let (name, sure) = if i.reference.is_some() {
        (t("Take out"), t("Take out of the project?"))
    } else {
        (t("Erase"), t("Erase for good?"))
    };
    let id = i.id.clone();
    action(name, i.title.clone(), Look::Sure(sure), move || {
        let body = here.body(json!({"item": id}));
        async move {
            let r: Value = api::call("project-remove", body).await?;
            here.all.again();
            say(&if r["erased"] == json!(true) {
                t("Erased")
            } else {
                t("Taken out. The original is still there.")
            });
            Ok(())
        }
    })
}

fn item(here: Here, p: &Project, i: Item, more: AnyView) -> impl IntoView + use<> {
    let open = p.open_to_changes();
    let own = i.reference.is_none();
    let about = line(&[
        kind_name(&i.kind),
        bytes(i.bytes),
        tf("Added {when}", &[("when", &when(i.added))]),
        if own {
            t("Stored in the project")
        } else {
            t("Linked")
        },
    ]);
    let (again, about_it) = (i.clone(), i.title.clone());
    card(
        i.title.clone(),
        view! {
            {told(about)}
            {i.missing.then(|| look(t("The original was erased or cannot be read.")))}
            {(!i.rights.is_empty())
                .then(|| told(tf("Rights: {text}", &[("text", &i.rights)])))}
            {acts(view! {
                {more}
                {(!i.missing).then(|| show(here, &i))}
                {open
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="quiet"
                                aria-label=format!("{}: {about_it}", t("Rights"))
                                on:click=move |_| here.rights.set(Some(again.clone()))
                            >
                                {t("Rights")}
                            </button>
                            {remove(here, &i)}
                        }
                    })}
            })}
        },
    )
}

/// Whether the window for `what` is open. Closing it takes `what` away.
/// Setting a signal wakes its readers also when nothing changed, so each side
/// is set only if it differs. Otherwise the two would wake each other forever.
fn opened<T: Send + Sync + 'static>(what: RwSignal<Option<T>>) -> RwSignal<bool> {
    let open = RwSignal::new(false);
    Effect::new(move |_| {
        let some = what.with(Option::is_some);
        if open.get_untracked() != some {
            open.set(some);
        }
    });
    Effect::new(move |_| {
        if !open.get() && what.with_untracked(Option::is_some) {
            what.set(None);
        }
    });
    open
}

/// The windows over the page: content, rights and changing a task.
fn sheets(here: Here) -> impl IntoView {
    let (seen, rights, task) = (opened(here.looking), opened(here.rights), opened(here.task));
    view! {
        {dialog(
            seen,
            t("Content"),
            move || {
                here.looking.get().map(|(kind, title, data)| content(&kind, title, &data))
            },
        )}
        {dialog(rights, t("Rights"), move || here.rights.get().map(|i| edit_rights(here, i)))}
        {dialog(task, t("Task"), move || here.task.get().map(|i| edit_task(here, i)))}
    }
}

fn edit_rights(here: Here, i: Item) -> impl IntoView {
    let text = RwSignal::new(i.rights);
    let id = StoredValue::new(i.id);
    view! {
        <p dir="auto">{i.title}</p>
        {form(
            t("Save"),
            area("item-rights", t("What may be done with it, for example a license"), text),
            move || async move {
                let more = json!({"item": id.get_value(), "rights": text.get_untracked()});
                api::tell("project-rights", here.body(more)).await?;
                here.rights.set(None);
                here.all.again();
                say(&t("Saved"));
                Ok(())
            },
        )}
    }
}

/// Names and values of an item whose content is no text.
fn fields(data: &Value) -> Vec<(String, String)> {
    let Some(all) = data.as_object() else {
        return Vec::new();
    };
    all.iter()
        .filter(|(_, v)| !v.is_null() && **v != json!("") && **v != json!([]))
        .map(|(k, v)| {
            let value = match v {
                Value::String(s) => s.clone(),
                v => serde_json::to_string_pretty(v).unwrap_or_default(),
            };
            (k.replace('_', " "), value)
        })
        .collect()
}

fn content(kind: &str, title: String, data: &Value) -> AnyView {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let inside = match kind {
        "chat" => data["exchanges"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| {
                view! {
                    <h4>{t("You")}</h4>
                    {rich(&text(&e["question"]))}
                    <h4>"Langrad"</h4>
                    {rich(&text(&e["answer"]))}
                }
            })
            .collect_view()
            .into_any(),
        "note" => view! { <p dir="auto">{text(&data["text"])}</p> }.into_any(),
        "file" => match data["text"].as_str() {
            Some(words) => {
                let words = words.to_string();
                view! {
                    <div class="rich">
                        <pre tabindex="0">
                            <code>{words}</code>
                        </pre>
                    </div>
                }
                .into_any()
            }
            None => told(t("This file is not text. Save a copy to open it.")).into_any(),
        },
        _ => facts(fields(data)).into_any(),
    };
    view! {
        <h3 dir="auto">{title}</h3>
        {inside}
    }
    .into_any()
}

/// A list of things that exist on this computer, to link one of them.
fn link(
    here: Here,
    label: String,
    options: Vec<(String, String)>,
    chosen: RwSignal<String>,
) -> impl IntoView {
    if options.is_empty() {
        return told(t("There is nothing more to link.")).into_any();
    }
    let all = std::iter::once((String::new(), t("Choose")))
        .chain(options)
        .collect();
    form(
        t("Link"),
        choice("link-what", label, all, chosen),
        move || async move {
            let value = chosen.get_untracked();
            let Some((kind, reference)) = value.split_once(' ') else {
                return Err(Problem {
                    text: t("Choose something first."),
                    ..Problem::failed("nothing chosen")
                });
            };
            let more = json!({"kind": kind, "reference": reference});
            api::tell("project-link", here.body(more)).await?;
            here.all.again();
            Ok(())
        },
    )
    .into_any()
}

/// Which of the things on this computer are not in the project yet.
fn not_linked(items: &[Item], all: Vec<(&str, String, String)>) -> Vec<(String, String)> {
    all.into_iter()
        .filter(|(kind, reference, _)| {
            !items
                .iter()
                .any(|i| i.kind == *kind && i.reference.as_ref() == Some(reference))
        })
        .map(|(kind, reference, name)| (format!("{kind} {reference}"), name))
        .collect()
}

// ---- chats

fn chats(here: Here, s: Shown) -> impl IntoView {
    #[derive(Clone, Deserialize)]
    struct Chat {
        id: i64,
        title: String,
    }
    let open = s.project.open_to_changes();
    let mine = of(&s.items, &["chat"]);
    let none = mine.is_empty();
    let saved = mine.clone();
    let project = s.project.clone();
    view! {
        {none.then(|| empty(t("No chats in this project yet.")))}
        {mine
            .into_iter()
            .map(|i| {
                let more = match &i.reference {
                    Some(n) => {
                        let href = format!("#/chat/{n}");
                        view! {
                            <a class="link" href=href aria-label=format!("{}: {}", t("Open"), i.title)>
                                {t("Open")}
                            </a>
                        }
                            .into_any()
                    }
                    None if open => {
                        let id = i.id.clone();
                        action(
                            t("Continue"),
                            i.title.clone(),
                            Look::Quiet,
                            move || {
                                let body = here.body(json!({"item": id}));
                                async move {
                                    let r: Value = api::call("project-chat-continue", body).await?;
                                    go(Page::Chat, &r["chat"].to_string());
                                    Ok(())
                                }
                            },
                        )
                            .into_any()
                    }
                    None => ().into_any(),
                };
                item(here, &project, i, more)
            })
            .collect_view()}
        {open
            .then(|| {
                let href = format!("#/chat/in/{}", here.id.get_value());
                let all = load(|| api::call::<Vec<Chat>>("chats", json!({"words": ""})));
                let chosen = RwSignal::new(String::new());
                view! {
                    <p>
                        <a class="link" href=href>
                            {t("New chat in this project")}
                        </a>
                    </p>
                    <h2>{t("Link a saved chat")}</h2>
                    {told(t("A chat is in one project at a time. Linking takes it out of another one."))}
                    {all
                        .show(move |all| {
                            let all = all
                                .into_iter()
                                .map(|c| ("chat", c.id.to_string(), c.title))
                                .collect();
                            link(here, t("Saved chat"), not_linked(&saved, all), chosen)
                        })}
                }
            })}
    }
}

// ---- files

/// Bytes as base64, for a request in JSON.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let n = three
            .iter()
            .chain([0, 0].iter())
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            if i <= three.len() {
                let six = (n >> (18 - 6 * i)) & 63;
                out.push(char::from(LETTERS[six as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

async fn read(file: &web_sys::File) -> Result<String, Problem> {
    if file.size() > MOST_SENT {
        return Err(Problem {
            text: tf(
                "This file is larger than {size}. Add it by its path instead.",
                &[("size", &size(MOST_SENT as u64))],
            ),
            ..Problem::failed("too large")
        });
    }
    match JsFuture::from(file.array_buffer()).await {
        Ok(data) => Ok(base64(&js_sys::Uint8Array::new(&data).to_vec())),
        Err(_) => Err(Problem {
            text: t("The browser could not read this file."),
            ..Problem::failed("not read")
        }),
    }
}

fn files(here: Here, s: Shown) -> impl IntoView {
    let project = s.project.clone();
    let open = project.open_to_changes();
    let mine = of(&s.items, &["file"]);
    let picked = NodeRef::<html::Input>::new();
    let path = RwSignal::new(String::new());
    let (folder, inner) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let new_folder = RwSignal::new(String::new());
    let names: Vec<_> = std::iter::once((String::new(), t("Choose")))
        .chain(s.folders.iter().map(|f| (f.id.clone(), f.path.clone())))
        .collect();
    let (edited, folders) = (project.edited(), s.folders);
    let any_folder = !folders.is_empty();
    view! {
        {mine.is_empty().then(|| empty(t("No files in this project yet.")))}
        {mine
            .into_iter()
            .map(|i| {
                let more = (edited && !i.missing).then(|| save_copy(here, &i)).into_any();
                item(here, &project, i, more)
            })
            .collect_view()}
        {open
            .then(|| {
                view! {
                    <h2>{t("Add a file")}</h2>
                    {form(
                        t("Add"),
                        view! {
                            <label for="file-pick">{t("File from this device")}</label>
                            <input id="file-pick" type="file" node_ref=picked/>
                        },
                        move || async move {
                            let file = picked
                                .get_untracked()
                                .and_then(|i| i.files())
                                .and_then(|f| f.get(0))
                                .ok_or_else(|| Problem {
                                    text: t("Choose a file first."),
                                    ..Problem::failed("no file")
                                })?;
                            let more = json!({"name": file.name(), "base64": read(&file).await?});
                            api::tell("project-file-add", here.body(more)).await?;
                            here.all.again();
                            Ok(())
                        },
                    )}
                    {form(
                        t("Add a copy"),
                        field("file-path", t("Or the whole path of a file, up to 16 MB"), path),
                        move || async move {
                            let more = json!({"path": path.get_untracked().trim()});
                            api::tell("project-file-add", here.body(more)).await?;
                            here.all.again();
                            Ok(())
                        },
                    )}
                    <h2>{t("Folders")}</h2>
                    {told(
                        t("Files of an allowed folder can be linked without a copy. Nothing in the folder is changed."),
                    )}
                    {folders
                        .into_iter()
                        .map(|f| {
                            card(
                                f.path.clone(),
                                acts(
                                    action(
                                        t("Take out"),
                                        f.path,
                                        Look::Sure(t("Take out the folder and its files?")),
                                        here.change("project-folder-remove", json!({"folder": f.id})),
                                    ),
                                ),
                            )
                        })
                        .collect_view()}
                    {any_folder
                        .then(|| {
                            form(
                                t("Link file"),
                                view! {
                                    {choice("folder-of", t("Folder"), names, folder)}
                                    {field(
                                        "folder-file",
                                        t("File in that folder, such as src/lib.rs"),
                                        inner,
                                    )}
                                },
                                move || async move {
                                    let more = json!({
                                        "folder": folder.get_untracked(),
                                        "path": inner.get_untracked().trim(),
                                    });
                                    api::tell("project-file-link", here.body(more)).await?;
                                    here.all.again();
                                    Ok(())
                                },
                            )
                        })}
                    {form(
                        t("Allow folder"),
                        field("folder-path", t("Whole path of the folder"), new_folder),
                        move || async move {
                            let more = json!({"path": new_folder.get_untracked().trim()});
                            api::tell("project-folder-add", here.body(more)).await?;
                            here.all.again();
                            Ok(())
                        },
                    )}
                }
            })}
    }
}

/// Write a copy of a stored file to a new place on this computer.
fn save_copy(here: Here, i: &Item) -> impl IntoView + use<> {
    let asking = RwSignal::new(false);
    let path = RwSignal::new(String::new());
    let id = StoredValue::new(i.id.clone());
    let about = format!("{}: {}", t("Save a copy"), i.title);
    view! {
        <button
            type="button"
            class="quiet"
            aria-label=about
            on:click=move |_| asking.set(true)
        >
            {t("Save a copy")}
        </button>
        {dialog(
            asking,
            t("Save a copy"),
            move || {
                form(
                    t("Save"),
                    field("copy-path", t("Whole path of the new file"), path),
                    move || async move {
                        let more = json!({
                            "item": id.get_value(),
                            "path": path.get_untracked().trim(),
                        });
                        let r: Value = api::call("project-save-item", here.body(more)).await?;
                        asking.set(false);
                        let n = r["bytes"].as_u64().unwrap_or_default();
                        say(&tf("Saved: {size}", &[("size", &size(n))]));
                        Ok(())
                    },
                )
            },
        )}
    }
}

// ---- memory

fn notes(here: Here, s: Shown) -> impl IntoView {
    #[derive(Clone, Deserialize)]
    struct Told {
        item: Option<String>,
        worker: String,
        text: String,
        project: Option<String>,
    }
    #[derive(Clone, Deserialize)]
    struct Any {
        note: i64,
        text: String,
        scope: String,
    }
    let app = app();
    let open = s.project.open_to_changes();
    let id = here.id.get_value();
    let all = load(move || {
        let body = json!({"project": id});
        async move { api::call::<Vec<Told>>("project-memory", body).await }
    });
    let text = RwSignal::new(String::new());
    let worker = RwSignal::new(String::new());
    let items = s.items;
    let workers: Vec<_> = std::iter::once((String::new(), t("All workers")))
        .chain(app.all.get_untracked().into_iter().filter_map(|w| {
            let name = w.id.strip_prefix("worker:")?.to_string();
            Some((name.clone(), name))
        }))
        .collect();
    view! {
        {told(t("This is everything a chat in this project is told. Other chats never see the notes of the project."))}
        {all
            .show(move |all| {
                if all.is_empty() {
                    return empty(t("No notes yet.")).into_any();
                }
                all.into_iter()
                    .map(|n| {
                        let about = line(&[
                            if n.project.is_some() {
                                t("Only in this project")
                            } else {
                                t("Used in all chats")
                            },
                            n.worker,
                        ]);
                        let kept = items
                            .iter()
                            .find(|i| n.project.is_some() && Some(&i.id) == n.item.as_ref());
                        view! {
                            <article class="card">
                                <p dir="auto">{n.text}</p>
                                {told(about)}
                                {kept.filter(|_| open).map(|i| acts(remove(here, i)))}
                            </article>
                        }
                    })
                    .collect_view()
                    .into_any()
            })}
        {open
            .then(|| {
                let old = load(|| api::call::<Vec<Any>>("project-notes", json!({})));
                let chosen = RwSignal::new(String::new());
                view! {
                    {form(
                        t("Remember"),
                        view! {
                            {field("note-text", t("New note"), text)}
                            {choice("note-worker", t("For"), workers, worker)}
                        },
                        move || async move {
                            let mut more = json!({"text": text.get_untracked()});
                            if !worker.get_untracked().is_empty() {
                                more["worker"] = json!(worker.get_untracked());
                            }
                            api::tell("project-note", here.body(more)).await?;
                            here.all.again();
                            say(&t("The note is saved."));
                            Ok(())
                        },
                    )}
                    <h2>{t("Use a note only here")}</h2>
                    {told(t("The note is then no longer used in other chats."))}
                    {old
                        .show(move |all| {
                            let all = all
                                .into_iter()
                                .filter(|n| n.scope != "project")
                                .map(|n| (format!("note {}", n.note), n.text))
                                .collect();
                            link(here, t("Note"), all, chosen)
                        })}
                }
            })}
    }
}

// ---- workers, versions, corrections and code changes

/// Everything of these kinds on this computer: kind, reference and name.
async fn linkable() -> Result<Vec<(String, String, String)>, Problem> {
    let mut out = Vec::new();
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    let short = |s: String| {
        s.lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(60)
            .collect::<String>()
    };
    let workers: Vec<Value> = api::call("workers", json!({})).await?;
    for w in &workers {
        let name = text(&w["name"]);
        out.push((
            "worker".into(),
            name.clone(),
            format!("{}: {name}", t("Worker")),
        ));
        for v in w["versions"].as_array().into_iter().flatten() {
            let n = text(&v["number"]);
            let shown = format!("{name}, {}", tf("Version {n}", &[("n", &n)]));
            out.push(("version".into(), format!("{name}:{n}"), shown));
        }
    }
    let corrections: Vec<Value> = api::call("corrections", json!({})).await?;
    for c in &corrections {
        let shown = format!("{}: {}", t("Correction"), short(text(&c["prompt"])));
        out.push(("correction".into(), text(&c["id"]), shown));
    }
    let changes: Vec<Value> = api::call("changes", json!({})).await?;
    for c in &changes {
        let shown = format!("{}: {}", t("Code change"), text(&c["file"]));
        out.push(("change".into(), text(&c["id"]), shown));
    }
    Ok(out)
}

fn workers(here: Here, s: Shown) -> impl IntoView {
    let project = s.project.clone();
    let open = project.open_to_changes();
    let mine = of(&s.items, &["worker", "version", "correction", "change"]);
    let linked = mine.clone();
    view! {
        {mine.is_empty().then(|| empty(t("No workers in this project yet.")))}
        {mine.into_iter().map(|i| item(here, &project, i, ().into_any())).collect_view()}
        {open
            .then(|| {
                let all = load(linkable);
                let chosen = RwSignal::new(String::new());
                view! {
                    <h2>{t("Link a worker, version, correction or code change")}</h2>
                    {all
                        .show(move |all| {
                            let all = all
                                .iter()
                                .map(|(k, r, n)| (k.as_str(), r.clone(), n.clone()))
                                .collect();
                            link(here, t("What to link"), not_linked(&linked, all), chosen)
                        })}
                }
            })}
    }
}

// ---- tasks

const STATES: [&str; 5] = ["doing", "blocked", "todo", "done", "dropped"];

fn state_name(state: &str) -> String {
    match state {
        "todo" => t("To do"),
        "doing" => t("Being done"),
        "blocked" => t("Blocked"),
        "done" => t("Done"),
        "dropped" => t("Dropped"),
        other => other.into(),
    }
}

/// Where a task can go from here.
fn next_states(state: &str) -> &'static [&'static str] {
    match state {
        "todo" => &["doing", "done", "dropped"],
        "doing" => &["done", "blocked", "todo", "dropped"],
        "blocked" => &["doing", "dropped"],
        "done" => &["doing"],
        "dropped" => &["todo"],
        _ => &[],
    }
}

fn tasks(here: Here, s: Shown) -> impl IntoView {
    let open = s.project.open_to_changes();
    let mine = of(&s.items, &["task"]);
    let (title, detail) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let worker = RwSignal::new(String::new());
    view! {
        {mine.is_empty().then(|| empty(t("No tasks yet.")))}
        {STATES
            .iter()
            .map(|state| {
                let some: Vec<_> = mine
                    .iter()
                    .filter(|i| i.task.as_ref().is_some_and(|j| j.state == *state))
                    .cloned()
                    .collect();
                (!some.is_empty())
                    .then(|| {
                        view! {
                            <h2>{state_name(state)}</h2>
                            {some.into_iter().map(|i| task(here, i, open)).collect_view()}
                        }
                    })
            })
            .collect_view()}
        {open
            .then(|| {
                view! {
                    <h2>{t("New task")}</h2>
                    {form(
                        t("Add task"),
                        view! {
                            {field("task-title", t("Task"), title)}
                            {area("task-detail", t("Details"), detail)}
                            {field("task-worker", t("Who does it, if known"), worker)}
                        },
                        move || async move {
                            let more = json!({
                                "title": title.get_untracked(),
                                "detail": detail.get_untracked(),
                                "worker": worker.get_untracked().trim(),
                            });
                            api::tell("project-task-new", here.body(more)).await?;
                            here.all.again();
                            Ok(())
                        },
                    )}
                }
            })}
    }
}

fn task(here: Here, i: Item, open: bool) -> impl IntoView {
    let Some(job) = i.task.clone() else {
        return ().into_any();
    };
    let about = line(&[
        job.worker.clone(),
        tf("Changed {when}", &[("when", &when(job.changed))]),
    ]);
    let moves = next_states(&job.state)
        .iter()
        .map(|to| {
            let more = json!({"item": i.id, "revision": job.revision, "state": to});
            action(
                state_name(to),
                job.title.clone(),
                Look::Quiet,
                here.change("project-task-change", more),
            )
        })
        .collect_view();
    let (edit, erase) = (i.clone(), remove(here, &i));
    let name = format!("{}: {}", t("Edit"), job.title);
    card(
        job.title,
        view! {
            {(!job.detail.is_empty()).then(|| rich(&job.detail))}
            {told(about)}
            {open
                .then(|| {
                    acts(view! {
                        {moves}
                        <button
                            type="button"
                            class="quiet"
                            aria-label=name
                            on:click=move |_| here.task.set(Some(edit.clone()))
                        >
                            {t("Edit")}
                        </button>
                        {erase}
                    })
                })}
        },
    )
    .into_any()
}

fn edit_task(here: Here, i: Item) -> impl IntoView {
    let job = i.task?;
    let title = RwSignal::new(job.title);
    let detail = RwSignal::new(job.detail);
    let worker = RwSignal::new(job.worker);
    let id = StoredValue::new(i.id);
    let revision = job.revision;
    Some(form(
        t("Save"),
        view! {
            {field("edit-title", t("Task"), title)}
            {area("edit-detail", t("Details"), detail)}
            {field("edit-worker", t("Who does it, if known"), worker)}
        },
        move || async move {
            let more = json!({
                "item": id.get_value(),
                "revision": revision,
                "title": title.get_untracked(),
                "detail": detail.get_untracked(),
                "worker": worker.get_untracked().trim(),
            });
            api::tell("project-task-change", here.body(more)).await?;
            here.task.set(None);
            here.all.again();
            say(&t("Saved"));
            Ok(())
        },
    ))
}

// ---- members

const ROLES: [&str; 3] = ["viewer", "editor", "owner"];

fn members(here: Here, s: Shown) -> impl IntoView {
    let owner = s.project.owned();
    let people = load(|| api::call::<Vec<Person>>("project-people", json!({})));
    let person = RwSignal::new(String::new());
    let role = RwSignal::new(ROLES[0].to_string());
    let name = RwSignal::new(String::new());
    view! {
        {told(
            t("A role decides what a person or paired device can do with this project on this computer. Sharing sends nothing."),
        )}
        {s
            .members
            .into_iter()
            .map(|m| {
                let me = if m.here { t("You, at this computer") } else { String::new() };
                let out = here.change("project-unshare", json!({"person": m.id}));
                card(
                    m.name.clone(),
                    view! {
                        {told(line(&[role_name(&m.role), me]))}
                        {owner
                            .then(|| {
                                acts(
                                    action(
                                        t("Remove"),
                                        m.name,
                                        Look::Sure(t("Remove from the project?")),
                                        out,
                                    ),
                                )
                            })}
                    },
                )
            })
            .collect_view()}
        {owner
            .then(|| {
                view! {
                    <h2>{t("Share or change a role")}</h2>
                    {people
                        .show(move |all| {
                            let names = std::iter::once((String::new(), t("Choose")))
                                .chain(
                                    all
                                        .iter()
                                        .filter(|p| !p.blocked)
                                        .map(|p| (p.id.clone(), p.name.clone())),
                                )
                                .collect();
                            let roles = ROLES
                                .iter()
                                .map(|r| (r.to_string(), role_name(r)))
                                .collect();
                            view! {
                                {form(
                                    t("Share"),
                                    view! {
                                        {choice("share-person", t("Person or device"), names, person)}
                                        {choice("share-role", t("Role"), roles, role)}
                                    },
                                    move || async move {
                                        let more = json!({
                                            "person": person.get_untracked(),
                                            "role": role.get_untracked(),
                                        });
                                        api::tell("project-share", here.body(more)).await?;
                                        here.all.again();
                                        Ok(())
                                    },
                                )}
                                <h2>{t("Everybody known here")}</h2>
                                {all
                                    .into_iter()
                                    .filter(|p| !p.here)
                                    .map(|p| block(p, here, people))
                                    .collect_view()}
                            }
                        })}
                    {form(
                        t("Add person"),
                        field("person-name", t("Name"), name),
                        move || async move {
                            api::tell("project-person-add", json!({"name": name.get_untracked()}))
                                .await?;
                            name.set(String::new());
                            people.again();
                            Ok(())
                        },
                    )}
                }
            })}
    }
}

fn block(p: Person, here: Here, people: Loaded<Vec<Person>>) -> impl IntoView {
    let (name, look) = if p.blocked {
        (t("Allow again"), Look::Quiet)
    } else {
        (
            t("Block"),
            Look::Sure(t("Take away access to all projects?")),
        )
    };
    let body = json!({"person": p.id, "blocked": !p.blocked});
    card(
        p.name.clone(),
        view! {
            {p.blocked.then(|| told(t("Blocked: no access to any project.")))}
            {acts(
                action(
                    name,
                    p.name,
                    look,
                    move || {
                        let body = body.clone();
                        async move {
                            api::tell("project-person-block", body).await?;
                            people.again();
                            here.all.again();
                            Ok(())
                        }
                    },
                ),
            )}
        },
    )
}

// ---- export

fn export(here: Here, s: Shown) -> impl IntoView {
    #[derive(Clone, Deserialize)]
    struct Written {
        path: String,
        bytes: u64,
        entries: u64,
        sha256: String,
        left_out: Vec<String>,
    }
    #[derive(Clone, Deserialize)]
    struct Compared {
        same: bool,
        checked: u64,
        differences: Vec<String>,
    }
    let (path, other) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let written = RwSignal::new(None::<Written>);
    let compared = RwSignal::new(None::<Compared>);
    if !s.project.edited() {
        return told(t("Your role does not allow an export.")).into_any();
    }
    view! {
        {told(
            t("One file with everything in the project. It is not encrypted: whoever has it can read it."),
        )}
        {form(
            t("Export"),
            field("export-path", t("Whole path of the new file"), path),
            move || async move {
                written.set(None);
                let more = json!({"path": path.get_untracked().trim()});
                let r: Written = api::call("project-export", here.body(more)).await?;
                other.set(r.path.clone());
                say(&t("The project is exported."));
                written.set(Some(r));
                Ok(())
            },
        )}
        {move || {
            written
                .get()
                .map(|w| {
                    card(
                        t("The project is exported."),
                        view! {
                            {facts(vec![
                                (t("File"), w.path),
                                (t("Size"), size(w.bytes)),
                                (t("Contents"), w.entries.to_string()),
                                (t("Checksum (SHA-256)"), w.sha256),
                            ])}
                            {left_out(w.left_out)}
                        },
                    )
                })
        }}
        <h2>{t("Compare with an exported file")}</h2>
        {form(
            t("Compare"),
            field("compare-path", t("Whole path of the exported file"), other),
            move || async move {
                compared.set(None);
                let more = json!({"path": other.get_untracked().trim()});
                compared.set(Some(api::call("project-compare", here.body(more)).await?));
                Ok(())
            },
        )}
        <div role="status">
            {move || {
                compared
                    .get()
                    .map(|c| {
                        let title = if c.same {
                            t("Both are the same.")
                        } else {
                            t("They are different.")
                        };
                        card(
                            title,
                            view! {
                                {told(tf("Compared: {n}", &[("n", &c.checked)]))}
                                <ul>
                                    {c
                                        .differences
                                        .into_iter()
                                        .map(|d| view! { <li dir="auto">{d}</li> })
                                        .collect_view()}
                                </ul>
                            },
                        )
                    })
            }}
        </div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thing(kind: &str, reference: Option<&str>) -> Item {
        Item {
            id: "i".into(),
            kind: kind.into(),
            title: "test".into(),
            reference: reference.map(Into::into),
            added: 0,
            bytes: None,
            missing: false,
            rights: String::new(),
            task: None,
        }
    }

    thread_local! {
        static TASKS: std::cell::RefCell<Vec<any_spawner::PinnedLocalFuture<()>>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Runs effects without a browser, one round at a time.
    struct Rounds;

    impl any_spawner::CustomExecutor for Rounds {
        fn spawn(&self, task: any_spawner::PinnedFuture<()>) {
            self.spawn_local(task);
        }
        fn spawn_local(&self, task: any_spawner::PinnedLocalFuture<()>) {
            TASKS.with_borrow_mut(|all| all.push(task));
        }
        fn poll_local(&self) {
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            let mut all = TASKS.take();
            all.retain_mut(|task| task.as_mut().poll(&mut cx).is_pending());
            TASKS.with_borrow_mut(|new| new.extend(all));
        }
    }

    #[test]
    fn a_window_opens_and_closes_and_then_rests() {
        any_spawner::Executor::init_custom_executor(Rounds).unwrap();
        let owner = Owner::new();
        owner.set();
        let what = RwSignal::new(None::<u8>);
        let open = opened(what);
        let woken = StoredValue::new(0);
        Effect::new(move |_| {
            what.track();
            open.track();
            woken.update_value(|n| *n += 1);
        });
        let settle = || {
            woken.set_value(0);
            for _ in 0..50 {
                any_spawner::Executor::poll_local();
            }
            assert!(woken.get_value() <= 3, "never rests: {}", woken.get_value());
        };
        settle();
        assert!(!open.get_untracked());
        what.set(Some(1));
        settle();
        assert!(open.get_untracked() && what.get_untracked() == Some(1));
        open.set(false);
        settle();
        assert!(!open.get_untracked() && what.get_untracked().is_none());
        what.set(Some(2));
        settle();
        assert!(open.get_untracked());
    }

    #[test]
    fn base64_is_the_usual_one() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
        assert_eq!(base64(&[0xff, 0xef, 0xbe]), "/+++");
    }

    #[test]
    fn every_task_state_leads_on_and_never_to_itself() {
        for state in STATES {
            let next = next_states(state);
            assert!(!next.is_empty() && !next.contains(&state), "{state}");
            assert!(next.iter().all(|s| STATES.contains(s)));
        }
        assert!(next_states("something new").is_empty());
        assert!(!next_states("blocked").contains(&"done"));
    }

    #[test]
    fn what_is_linked_already_is_not_offered() {
        let items = [thing("chat", Some("5")), thing("chat", None)];
        let all = ["5", "6"].map(|n| ("chat", n.to_string(), format!("chat {n}")));
        let left = not_linked(&items, all.into());
        assert_eq!(left, [("chat 6".to_string(), "chat 6".to_string())]);
        // The same number of another kind is another thing.
        let left = not_linked(&items, vec![("change", "5".into(), "x".into())]);
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn empty_fields_are_left_out_of_a_view() {
        let shown = fields(&json!({"may_train": true, "why": "", "tests": [], "goal": "g"}));
        assert_eq!(
            shown,
            [
                ("goal".into(), "g".into()),
                ("may train".into(), "true".into())
            ]
        );
        assert!(fields(&json!("text")).is_empty());
    }
}

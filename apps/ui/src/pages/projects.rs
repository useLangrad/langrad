//! All projects, restoring one from a file, and searching them. One project is
//! in `one`.

mod one;
mod search;

use crate::{
    api::{self, Problem},
    parts::*,
    shell::{Page, app, go},
    words::{size, t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{future::Future, pin::Pin};

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Project {
    id: String,
    name: String,
    about: String,
    state: String,
    role: String,
    created: i64,
    changed: i64,
    items: u64,
    members: u64,
}

impl Project {
    fn archived(&self) -> bool {
        self.state == "archived"
    }

    fn owned(&self) -> bool {
        self.role == "owner"
    }

    /// Whether this person may export, and change content if it is not archived.
    fn edited(&self) -> bool {
        matches!(self.role.as_str(), "owner" | "editor")
    }

    fn open_to_changes(&self) -> bool {
        self.edited() && !self.archived()
    }
}

/// What the address after `#/projects/` asks for.
#[derive(Clone, Debug, PartialEq)]
enum Spot {
    List,
    One(String, Section),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Section {
    About,
    Chats,
    Files,
    Notes,
    Workers,
    Tasks,
    Members,
    Search,
    Export,
}

impl Section {
    const ALL: [Self; 9] = [
        Self::About,
        Self::Chats,
        Self::Files,
        Self::Notes,
        Self::Workers,
        Self::Tasks,
        Self::Members,
        Self::Search,
        Self::Export,
    ];

    fn path(self) -> &'static str {
        match self {
            Self::About => "",
            Self::Chats => "chats",
            Self::Files => "files",
            Self::Notes => "notes",
            Self::Workers => "workers",
            Self::Tasks => "tasks",
            Self::Members => "members",
            Self::Search => "search",
            Self::Export => "export",
        }
    }

    fn title(self) -> String {
        match self {
            Self::About => t("Overview"),
            Self::Chats => t("Chats"),
            Self::Files => t("Files"),
            Self::Notes => t("Memory"),
            Self::Workers => t("Workers and versions"),
            Self::Tasks => t("Tasks"),
            Self::Members => t("Members"),
            Self::Search => t("Search"),
            Self::Export => t("Export"),
        }
    }

    /// Where content of this kind is shown.
    fn of(kind: &str) -> Self {
        match kind {
            "chat" => Self::Chats,
            "file" => Self::Files,
            "note" => Self::Notes,
            "worker" | "version" | "correction" | "change" => Self::Workers,
            "task" => Self::Tasks,
            _ => Self::About,
        }
    }
}

impl Spot {
    fn read(rest: &str) -> Self {
        let (id, section) = rest.split_once('/').unwrap_or((rest, ""));
        if id.is_empty() {
            return Self::List;
        }
        let section = Section::ALL.into_iter().find(|s| s.path() == section);
        Self::One(id.into(), section.unwrap_or(Section::About))
    }
}

fn address(id: &str, section: Section) -> String {
    match section.path() {
        "" => id.into(),
        path => format!("{id}/{path}"),
    }
}

fn kind_name(kind: &str) -> String {
    match kind {
        "chat" => t("Chat"),
        "note" => t("Note"),
        "worker" => t("Worker"),
        "version" => t("Version"),
        "correction" => t("Correction"),
        "change" => t("Code change"),
        "file" => t("File"),
        "task" => t("Task"),
        "project" => t("Project"),
        other => other.into(),
    }
}

fn role_name(role: &str) -> String {
    match role {
        "owner" => t("Owner"),
        "editor" => t("Can edit"),
        "viewer" => t("Can look"),
        other => other.into(),
    }
}

pub(super) type Doing = Pin<Box<dyn Future<Output = Result<(), Problem>>>>;

/// For a button: send a change, then read the data on the page again.
pub(super) fn change<T: Clone + Send + Sync + 'static>(
    path: &'static str,
    body: Value,
    all: Loaded<T>,
) -> impl Fn() -> Doing + 'static {
    move || {
        let body = body.clone();
        Box::pin(async move {
            api::tell(path, body).await?;
            all.again();
            Ok(())
        })
    }
}

/// What an export or a restore left out, and that nothing was if so.
fn left_out(all: Vec<String>) -> impl IntoView {
    if all.is_empty() {
        return told(t("Nothing was left out.")).into_any();
    }
    view! {
        {look(t("Left out:"))}
        <ul>{all.into_iter().map(|l| view! { <li dir="auto">{l}</li> }).collect_view()}</ul>
    }
    .into_any()
}

pub fn page() -> impl IntoView {
    let app = app();
    let spot = Memo::new(move |old: Option<&Spot>| {
        let route = app.route.get();
        match old {
            // Another page is about to be drawn.
            Some(old) if route.page != Page::Projects => old.clone(),
            _ => Spot::read(&route.rest),
        }
    });
    move || match spot.get() {
        Spot::List => list().into_any(),
        Spot::One(id, section) => one::page(id, section).into_any(),
    }
}

fn list() -> impl IntoView {
    let all = load(|| api::call::<Vec<Project>>("project-list", json!({})));
    let (name, about) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    view! {
        {intro(
            t("Projects"),
            t("A project keeps files, chats, memory, workers and tasks together. Its memory is used only in its own chats."),
        )}
        {all
            .show(|all| {
                if all.is_empty() {
                    return empty(t("No projects yet. Create the first one below.")).into_any();
                }
                let (old, now): (Vec<_>, Vec<_>) = all.into_iter().partition(Project::archived);
                view! {
                    {now.into_iter().map(project_card).collect_view()}
                    {(!old.is_empty())
                        .then(|| {
                            view! {
                                <details>
                                    <summary>
                                        {tf("Archived projects: {n}", &[("n", &old.len())])}
                                    </summary>
                                    {old.into_iter().map(project_card).collect_view()}
                                </details>
                            }
                        })}
                }
                    .into_any()
            })}
        <h2>{t("Search all projects")}</h2>
        {search::search(None)}
        <h2>{t("New project")}</h2>
        {form(
            t("Create project"),
            view! {
                {field("project-name", t("Name"), name)}
                {area("project-about", t("What it is about"), about)}
            },
            move || async move {
                #[derive(Deserialize)]
                struct New {
                    id: String,
                }
                let body = json!({"name": name.get_untracked(), "about": about.get_untracked()});
                let new: New = api::call("project-new", body).await?;
                go(Page::Projects, &new.id);
                Ok(())
            },
        )}
        <h2>{t("Restore a project from a file")}</h2>
        {restore(all)}
    }
}

fn project_card(p: Project) -> impl IntoView {
    let href = format!("#/projects/{}", p.id);
    let facts = line(&[
        role_name(&p.role),
        tf("Contents: {n}", &[("n", &p.items)]),
        tf("Members: {n}", &[("n", &p.members)]),
        tf("Changed {when}", &[("when", &when(p.changed))]),
    ]);
    let label = p.name.clone();
    view! {
        <article class="card" aria-label=label>
            <h3 dir="auto">
                <a class="link" href=href>
                    {p.name}
                </a>
            </h3>
            {(!p.about.is_empty()).then(|| view! { <p dir="auto">{p.about}</p> })}
            {told(facts)}
        </article>
    }
}

fn restore(all: Loaded<Vec<Project>>) -> impl IntoView {
    #[derive(Clone, Deserialize)]
    struct Restored {
        id: String,
        name: String,
        entries: u64,
        left_out: Vec<String>,
    }
    let (path, name) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let done = RwSignal::new(None::<Restored>);
    view! {
        {form(
            t("Restore"),
            view! {
                {field("restore-path", t("Whole path of the exported file"), path)}
                {field("restore-name", t("New name, or empty to keep the old one"), name)}
            },
            move || async move {
                done.set(None);
                let mut body = json!({"path": path.get_untracked().trim()});
                if !name.get_untracked().trim().is_empty() {
                    body["name"] = json!(name.get_untracked());
                }
                let r: Restored = api::call("project-restore", body).await?;
                say(&tf("{name} is restored.", &[("name", &r.name)]));
                done.set(Some(r));
                all.again();
                Ok(())
            },
        )}
        {told(t("It always becomes a new project. Nothing you have now is changed."))}
        {move || {
            done.get()
                .map(|r| {
                    let href = format!("#/projects/{}", r.id);
                    card(
                        tf("{name} is restored.", &[("name", &r.name)]),
                        view! {
                            {told(tf("Entries checked and restored: {n}", &[("n", &r.entries)]))}
                            {left_out(r.left_out)}
                            <p>
                                <a class="link" href=href>
                                    {t("Open project")}
                                </a>
                            </p>
                        },
                    )
                })
        }}
    }
}

/// Size of a file, or nothing.
fn bytes(n: Option<u64>) -> String {
    n.map(size).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_to_its_part_of_a_project() {
        assert_eq!(Spot::read(""), Spot::List);
        for section in Section::ALL {
            let spot = Spot::read(&address("ab12", section));
            assert_eq!(spot, Spot::One("ab12".into(), section));
        }
        for odd in ["ab12/", "ab12/nothing", "ab12/files/more"] {
            assert_eq!(Spot::read(odd), Spot::One("ab12".into(), Section::About));
        }
    }

    #[test]
    fn a_found_thing_is_shown_where_it_is() {
        assert_eq!(Section::of("version"), Section::Workers);
        assert_eq!(Section::of("file"), Section::Files);
        assert_eq!(Section::of("project"), Section::About);
    }

    #[test]
    fn a_role_and_the_archive_decide_what_can_be_changed() {
        let of = |role: &str, state: &str| Project {
            id: "a".into(),
            name: "n".into(),
            about: String::new(),
            state: state.into(),
            role: role.into(),
            created: 0,
            changed: 0,
            items: 0,
            members: 1,
        };
        assert!(of("editor", "active").open_to_changes());
        assert!(!of("editor", "archived").open_to_changes());
        assert!(of("editor", "archived").edited());
        assert!(!of("viewer", "active").open_to_changes());
        assert!(!of("something new", "active").edited());
        assert!(of("owner", "archived").owned());
    }
}

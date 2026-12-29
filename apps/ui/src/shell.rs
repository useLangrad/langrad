//! What every page has around it: the menu, the title, who answers, and the
//! line that says where work is done.

use crate::{
    api, pages,
    parts::{self, say},
    words::{self, mark, t, tf},
};
use leptos::{ev, prelude::*};
use serde::Deserialize;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

macro_rules! pages {
    ($($page:ident $path:literal $title:expr, $view:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Page { $($page),* }

        impl Page {
            pub const ALL: &[Page] = &[$(Page::$page),*];
            pub fn path(self) -> &'static str {
                match self { $(Page::$page => $path),* }
            }
            pub fn title(self) -> String {
                t(match self { $(Page::$page => mark($title)),* })
            }
            fn view(self) -> AnyView {
                match self { $(Page::$page => $view().into_any()),* }
            }
        }
    };
}

// Page, address after `#/`, title, and the function that draws it.
pages! {
    Home "" "Home", pages::home::page;
    Chat "chat" "Chat", pages::chat::page;
    Room "room" "Worker room", pages::room::page;
    Learning "learning" "Learning center", pages::learning::page;
    Workers "workers" "Workers", pages::workers::page;
    Models "models" "Models", pages::models::page;
    Projects "projects" "Projects", pages::projects::page;
    Memory "memory" "Memory", pages::memory::page;
    Watch "watch" "Crypto watch", pages::watch::page;
    Catalog "catalog" "Catalog", pages::catalog::page;
    Console "console" "Developer console", pages::console::page;
    Settings "settings" "Settings", pages::settings::page;
    Devices "devices" "Devices and privacy", pages::devices::page;
    Remote "remote" "Use from elsewhere", pages::remote::page;
    Trial "trial" "Try in this browser", pages::trial::page;
}

/// Lines of the small picture beside a page's name, 20 by 20.
fn lines(page: Page) -> &'static str {
    match page {
        Page::Home => "M3.5 9 10 3.5 16.5 9v7.5H12v-4H8v4H3.5z",
        Page::Chat => {
            "M4 4.5h12A1.5 1.5 0 0 1 17.5 6v6.5A1.5 1.5 0 0 1 16 14H9l-4 3v-3H4a1.5 1.5 0 0 1-1.5-1.5V6A1.5 1.5 0 0 1 4 4.5z"
        }
        Page::Room => "M5 3.5h10v13H5zM8 7.5h4M8 10.5h4",
        Page::Learning => {
            "M10 5.5c-2-1.5-4.5-1.5-6.5-1v11c2-.5 4.5-.5 6.5 1 2-1.5 4.5-1.5 6.5-1v-11c-2-.5-4.5-.5-6.5 1zm0 0v11"
        }
        Page::Workers => {
            "M10 4a3 3 0 1 0 0 6 3 3 0 1 0 0-6zM4 16.5c.6-3.2 3-4.7 6-4.7s5.4 1.5 6 4.7"
        }
        Page::Models => {
            "m10 3 6.5 3.5L10 10 3.5 6.5zM3.5 10l6.5 3.5 6.5-3.5M3.5 13.5 10 17l6.5-3.5"
        }
        Page::Projects => {
            "M3 6.5A1.5 1.5 0 0 1 4.5 5H8l1.6 2h5.9A1.5 1.5 0 0 1 17 8.5v5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 13.5z"
        }
        Page::Memory => "M6 3.5h8A1.5 1.5 0 0 1 15.5 5v12L10 13.5 4.5 17V5A1.5 1.5 0 0 1 6 3.5z",
        Page::Watch => "m3 14 4-5 3.5 3L17 5m-4 0h4v4",
        Page::Catalog => "M3.5 3.5h5v5h-5zM11.5 3.5h5v5h-5zM3.5 11.5h5v5h-5zM11.5 11.5h5v5h-5z",
        Page::Console => "m4 6 4 4-4 4m6 0h6",
        Page::Settings => "M3 6h8m4 0h2m-4-2v4M3 14h2m4 0h8M7 12v4",
        Page::Devices => "M3 4h14v9H3zM7 17h6m-3-4v4",
        Page::Remote => {
            "M10 3a7 7 0 1 0 0 14 7 7 0 1 0 0-14zM3 10h14M10 3c2.5 2.5 2.5 11.5 0 14-2.5-2.5-2.5-11.5 0-14z"
        }
        Page::Trial => "m6 4 10 6-10 6z",
    }
}

/// The page on screen and what follows it in the address, such as the `12` of
/// `#/chat/12`.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub page: Page,
    pub rest: String,
}

impl Route {
    fn read(hash: &str) -> Option<Self> {
        let path = hash.trim_start_matches('#').trim_start_matches('/');
        let (first, rest) = path.split_once('/').unwrap_or((path, ""));
        let page = *Page::ALL.iter().find(|p| p.path() == first)?;
        Some(Self {
            page,
            rest: rest.into(),
        })
    }

    fn now() -> Self {
        let hash = window().location().hash().unwrap_or_default();
        Self::read(&hash).unwrap_or(Self {
            page: Page::Home,
            rest: String::new(),
        })
    }
}

/// Go to another page: `go(Page::Chat, "12")`.
pub fn go(page: Page, rest: &str) {
    let slash = if rest.is_empty() { "" } else { "/" };
    let _ = window()
        .location()
        .set_hash(&format!("/{}{slash}{rest}", page.path()));
}

/// Where the work of the page on screen is done. Always shown.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    ThisComputer,
    ThisBrowser,
    /// Another computer of the user, by its name
    Paired(String),
    /// No work is possible yet
    Nowhere,
}

impl Place {
    fn text(&self) -> String {
        match self {
            Place::ThisComputer => t("Work is done on this computer."),
            Place::ThisBrowser => t("Work is done in this browser."),
            Place::Paired(name) => tf(
                "Work is done on your computer {name}. This page only shows it.",
                &[("name", name)],
            ),
            Place::Nowhere => t("Not connected to a computer. No work is done here."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Who {
    pub id: String,
    pub name: String,
}

impl Who {
    pub fn shown(&self) -> String {
        match self.id.strip_prefix("model:") {
            Some(model) => format!("{model} ({})", t("Untrained model")),
            None => self.name.clone(),
        }
    }
}

/// Shared by all pages: `let app = app();`
#[derive(Clone, Copy)]
pub struct App {
    pub route: RwSignal<Route>,
    pub place: RwSignal<Place>,
    /// Workers and models that can answer
    pub all: RwSignal<Vec<Who>>,
    /// Models that can be downloaded
    pub offered: RwSignal<Vec<pages::workers::Model>>,
    /// The chosen one, such as `worker:developer`; empty if there is none
    pub who: RwSignal<String>,
    /// A model is working. Only one can work at a time.
    pub busy: RwSignal<bool>,
    /// A question for the chat page, which puts it into its box and empties
    /// this
    pub draft: RwSignal<String>,
    pub download: pages::workers::Download,
    pub room: pages::room::Room,
}

pub fn app() -> App {
    expect_context()
}

impl App {
    /// Read the list of workers and models again, after one was added. Also
    /// asked as soon as the page loads: the check of the installers waits for
    /// this call.
    pub async fn refresh(self) -> Result<(), api::Problem> {
        let all: Vec<Who> = api::call("who", serde_json::json!({})).await?;
        let models: Vec<pages::workers::Model> = api::call("models", serde_json::json!({})).await?;
        self.offered.set(
            models
                .into_iter()
                .filter(|m| !m.installed && m.chats)
                .collect(),
        );
        let old = self.who.get_untracked();
        if !all.iter().any(|w| w.id == old) {
            self.who
                .set(all.first().map(|w| w.id.clone()).unwrap_or_default());
        }
        self.all.set(all);
        Ok(())
    }
}

fn usual_place(page: Page) -> Place {
    match page {
        Page::Trial => Place::ThisBrowser,
        _ if api::connected() => Place::ThisComputer,
        _ => Place::Nowhere,
    }
}

#[component]
pub fn Shell() -> impl IntoView {
    let start = Route::now();
    let app = App {
        place: RwSignal::new(usual_place(start.page)),
        route: RwSignal::new(start),
        all: RwSignal::new(Vec::new()),
        offered: RwSignal::new(Vec::new()),
        who: RwSignal::new(String::new()),
        busy: RwSignal::new(false),
        draft: RwSignal::new(String::new()),
        download: pages::workers::Download::new(),
        room: pages::room::Room::new(),
    };
    provide_context(app);
    let open = RwSignal::new(false);
    window_event_listener(ev::hashchange, move |_| {
        // The address of a newer start was opened in this tab.
        if api::take_key() {
            let _ = window().location().reload();
            return;
        }
        let next = Route::now();
        if next == app.route.get_untracked() {
            return;
        }
        app.place.set(usual_place(next.page));
        app.route.set(next);
        open.set(false);
        parts::trouble("");
        parts::focus("title");
    });
    window_event_listener(ev::keydown, move |e| {
        if e.key() == "Escape" && open.get_untracked() {
            open.set(false);
            parts::focus("menu");
        }
    });
    Effect::new(move |_| {
        document().set_title(&format!("{} · Langrad", app.route.get().page.title()));
    });
    if api::connected() {
        spawn_local(async move {
            if let Err(p) = app.refresh().await {
                parts::trouble(&p.text);
            }
        });
    }
    let page = Memo::new(move |_| app.route.get().page);
    view! {
        <button
            id="skip"
            class="sr"
            on:click=move |_| {
                open.set(false);
                parts::focus("title");
            }
        >
            {t("Go to the main area")}
        </button>
        <aside id="side" class:show=open aria-label=t("Pages")>
            <div class="brand">
                <img class="mark" src=icon() alt=""/>
                "Langrad"
            </div>
            <nav aria-label=t("Pages")>
                {Page::ALL
                    .iter()
                    .filter(|p| **p != Page::Room || words::repairs())
                    .map(|p| {
                        view! {
                            <a
                                class="to"
                                href=format!("#/{}", p.path())
                                aria-current=move || (page.get() == *p).then_some("page")
                            >
                                <svg viewBox="0 0 20 20" aria-hidden="true">
                                    <path d=lines(*p)></path>
                                </svg>
                                {p.title()}
                            </a>
                        }
                    })
                    .collect_view()}
            </nav>
            <Language/>
        </aside>
        <main id="main" inert=move || open.get() && parts::narrow()>
            <header>
                <button
                    id="menu"
                    class="icon"
                    aria-label=t("Show pages")
                    aria-controls="side"
                    aria-expanded=move || open.get().to_string()
                    on:click=move |_| {
                        open.set(true);
                        parts::focus_in("side");
                    }
                >
                    "\u{2630}"
                </button>
                <h1 id="title" dir="auto" tabindex="-1">
                    {move || page.get().title()}
                </h1>
                <Answers/>
            </header>
            <p id="place">{move || app.place.get().text()}</p>
            <p id="trouble" class="wrong" role="alert"></p>
            <section id="page" aria-labelledby="title">
                {move || page.get().view()}
            </section>
        </main>
        <div
            class="shade"
            class:show=open
            on:click=move |_| open.set(false)
        ></div>
        <p id="say" class="sr" role="status"></p>
    }
}

/// The build gives files names with a digest; the page names the icon.
fn icon() -> String {
    document()
        .query_selector("link[rel=icon]")
        .ok()
        .flatten()
        .and_then(|e| e.get_attribute("href"))
        .unwrap_or_default()
}

/// The worker or model that answers. The list also shows models that are not
/// downloaded yet; choosing one of those opens its card instead.
#[component]
fn Answers() -> impl IntoView {
    let app = app();
    let choose = move |e: web_sys::Event| {
        let chosen = event_target_value(&e);
        match chosen.strip_prefix("get:") {
            None => app.who.set(chosen),
            Some(model) => {
                if let Some(list) = e
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::HtmlSelectElement>().ok())
                {
                    list.set_value(&app.who.get_untracked());
                }
                go(Page::Models, model);
            }
        }
    };
    let option = move |id: String, name: String| {
        let chosen = id == app.who.get_untracked();
        view! {
            <option value=id selected=chosen>
                {name}
            </option>
        }
    };
    let group = |name: String, all: Vec<_>| {
        (!all.is_empty()).then(|| view! { <optgroup label=name>{all}</optgroup> })
    };
    move || {
        let (models, workers): (Vec<_>, Vec<_>) = app
            .all
            .get()
            .into_iter()
            .partition(|w| w.id.starts_with("model:"));
        let offered = app.offered.get();
        if models.is_empty() && workers.is_empty() && offered.is_empty() {
            return None;
        }
        let list = |all: Vec<Who>| {
            all.into_iter()
                .map(|w| option(w.id.clone(), w.shown()))
                .collect::<Vec<_>>()
        };
        let (workers, models) = (list(workers), list(models));
        let offered = offered
            .into_iter()
            .map(|m| {
                let name = format!("{} · {}", m.name, words::size(m.bytes));
                option(format!("get:{}", m.name), name)
            })
            .collect::<Vec<_>>();
        Some(view! {
            <label class="pick">
                <span class="sr">{t("Answer with")}</span>
                <select disabled=app.busy prop:value=app.who on:change=choose>
                    {workers}
                    {group(t("Installed"), models)}
                    {group(t("Download"), offered)}
                </select>
            </label>
        })
    }
}

#[component]
fn Language() -> impl IntoView {
    let choose = move |code: String| {
        spawn_local(async move {
            match words::choose(&code).await {
                Ok(()) => {
                    let _ = window().location().reload();
                }
                Err(p) => {
                    say(&p.text);
                    parts::trouble(&p.text);
                }
            }
        });
    };
    let now = words::language();
    view! {
        <select
            id="language"
            aria-label=t("Language")
            on:change=move |e| choose(event_target_value(&e))
        >
            {words::ALL
                .iter()
                .map(|(code, name)| {
                    view! {
                        <option value=*code lang=*code selected=*code == now>
                            {*name}
                        </option>
                    }
                })
                .collect_view()}
        </select>
        {(now != "en")
            .then(|| {
                view! {
                    <p id="draft">
                        {t("This translation has not been checked by a native speaker yet.")}
                    </p>
                }
            })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_its_own_address() {
        for page in Page::ALL {
            let hash = format!("#/{}", page.path());
            assert_eq!(Route::read(&hash).unwrap().page, *page);
        }
        let chat = Route::read("#/chat/12").unwrap();
        assert_eq!((chat.page, chat.rest.as_str()), (Page::Chat, "12"));
        assert_eq!(Route::read("").unwrap().page, Page::Home);
        assert_eq!(Route::read("#/nothing"), None);
    }
}

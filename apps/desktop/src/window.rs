//! The window, the menu bar icon and what they do.

use crate::{
    VERSION, engine,
    engine::{Engine, Page},
    notice::{self, Notice},
    now,
    place::Place,
};
use anyhow::{Context, Result, ensure};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, RunEvent, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
    http::Response,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    webview::PageLoadEvent,
};
use update::{Trial, Updater, launch};

const WINDOW: &str = "main";
/// A program that ends by itself this often is not started again.
const MOST_CRASHES: usize = 3;
const CRASH_TIME: Duration = Duration::from_secs(600);

struct Items {
    state: MenuItem<tauri::Wry>,
    pause: MenuItem<tauri::Wry>,
    stop: MenuItem<tauri::Wry>,
}

struct Shared {
    home: PathBuf,
    updater: Option<Updater>,
    engine: Mutex<Option<Engine>>,
    page: Mutex<Option<Page>>,
    notice: Mutex<Notice>,
    /// ready, working, learning, paused, starting, stopped or failed
    state: Mutex<String>,
    items: Mutex<Option<Items>>,
    /// Closing the window leaves Langrad in the menu bar.
    keep_running: AtomicBool,
    ending: AtomicBool,
    place: Mutex<Option<(Place, Instant)>>,
    crashes: Mutex<Vec<Instant>>,
}

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type Me = Arc<Shared>;

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(WINDOW)
}

fn show(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(w) = window(app) {
        let _ = w.show().and_then(|()| w.unminimize());
        let _ = w.set_focus();
    }
}

fn hide(app: &AppHandle) {
    if let Some(w) = window(app) {
        let _ = w.hide();
    }
    // Without a window it is only in the menu bar.
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

fn words(state: &str) -> &'static str {
    match state {
        "ready" => "Langrad is ready",
        "working" => "Langrad is working",
        "learning" => "A worker is learning",
        "paused" => "All work is paused",
        "stopped" => "Everything is stopped",
        "failed" => "Langrad does not run",
        _ => "Langrad is starting",
    }
}

fn set_state(app: &AppHandle, me: &Me, state: &str) {
    *hold(&me.state) = state.into();
    let running = !["stopped", "failed", "starting"].contains(&state);
    if let Some(items) = &*hold(&me.items) {
        let _ = items.state.set_text(words(state));
        let _ = items.pause.set_text(if state == "paused" {
            "Resume work"
        } else {
            "Pause all work"
        });
        let _ = items.pause.set_enabled(running);
        let _ = items.stop.set_text(if state == "stopped" {
            "Allow work again"
        } else {
            "Stop everything"
        });
    }
    if let Some(tray) = app.tray_by_id("langrad") {
        let _ = tray.set_tooltip(Some(words(state)));
    }
    eprintln!("state: {state}");
}

fn show_notice(app: &AppHandle, me: &Me, notice: Notice, state: &str) {
    *hold(&me.notice) = notice;
    *hold(&me.page) = None;
    set_state(app, me, state);
    if let (Some(w), Ok(url)) = (window(app), notice::address().parse()) {
        let _ = w.navigate(url);
    }
}

/// This version was installed just now and has not shown that it works.
fn on_trial(me: &Me) -> bool {
    let state = me.updater.as_ref().and_then(|u| u.state().ok().flatten());
    state.is_some_and(|s| {
        s.trial == Trial::Started && s.current.is_some_and(|c| c.to_string() == VERSION)
    })
}

/// Tell why the work cannot be done. On trial, end instead: the version that
/// started this one then goes back.
fn failed(app: &AppHandle, me: &Me, why: String) {
    eprintln!("error: {why}");
    if on_trial(me) {
        end_engine(me);
        std::process::exit(1);
    }
    let mut actions = vec![("again", "Start again".to_string())];
    let back = me.updater.as_ref().and_then(|u| u.back().ok().flatten());
    if back.is_some() {
        actions.push(("back", "Go back to the version before".into()));
    }
    let notice = Notice {
        title: "Langrad could not start".into(),
        text: format!("{why}\n\nYour data was not changed."),
        actions,
    };
    show_notice(app, me, notice, "failed");
}

/// Start the program that does the work, and follow it until it ends.
fn follow(app: AppHandle, me: Me) {
    std::thread::spawn(move || {
        loop {
            if me.home.join("stopped").exists() {
                return show_notice(&app, &me, Notice::stopped(), "stopped");
            }
            let mut output = match engine::start(&me.home) {
                Ok((engine, output)) => {
                    *hold(&me.engine) = Some(engine);
                    output
                }
                Err(e) => return failed(&app, &me, format!("{e:#}")),
            };
            // Quit was chosen while it was starting.
            if me.ending.load(Ordering::SeqCst) {
                return end_engine(&me);
            }
            let page = output.page();
            let started = page.is_some();
            if let Some(page) = page {
                eprintln!("page: {}", page.url.split('#').next().unwrap_or_default());
                let url = page.url.parse();
                *hold(&me.page) = Some(page);
                set_state(&app, &me, "ready");
                if let (Some(w), Ok(url)) = (window(&app), url) {
                    let _ = w.navigate(url);
                }
                while let Some(message) = output.message() {
                    receive(&app, &me, &message);
                }
            }
            *hold(&me.page) = None;
            end_engine(&me);
            if me.ending.load(Ordering::SeqCst) {
                return;
            }
            if me.home.join("stopped").exists() {
                continue;
            }
            let complaint = output.complaint();
            let mut crashes = hold(&me.crashes);
            crashes.retain(|t| t.elapsed() < CRASH_TIME);
            crashes.push(Instant::now());
            if !started || on_trial(&me) || crashes.len() >= MOST_CRASHES {
                crashes.clear();
                drop(crashes);
                return failed(&app, &me, complaint);
            }
            drop(crashes);
            show_notice(&app, &me, Notice::starting(), "starting");
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

fn end_engine(me: &Me) {
    let engine = hold(&me.engine).take();
    if let Some(mut engine) = engine {
        engine.end();
    }
}

/// A message from the program that does the work.
fn receive(app: &AppHandle, me: &Me, message: &serde_json::Value) {
    if let Some(state) = message["state"].as_str() {
        set_state(app, me, state);
    }
    if let Some(keep) = message["settings"]["keep_running"].as_bool() {
        me.keep_running.store(keep, Ordering::SeqCst);
    }
    if let Some(text) = message["notify"].as_str() {
        let seen = window(app).is_some_and(|w| w.is_focused().unwrap_or(false));
        eprintln!("notification{}", if seen { " not needed" } else { "" });
        if !seen && let Err(e) = notice::notify(text) {
            eprintln!("the notification could not be shown: {e:#}");
        }
    }
    if message["restart"] == true {
        restart(app, me);
    }
}

fn restart(app: &AppHandle, me: &Me) {
    let shown = window(app).is_some_and(|w| w.is_visible().unwrap_or(true));
    match launch::again(!shown) {
        Ok(()) => quit(app, me),
        Err(e) => failed(app, me, format!("{e:#}")),
    }
}

fn quit(app: &AppHandle, me: &Me) {
    me.ending.store(true, Ordering::SeqCst);
    app.exit(0);
}

/// Something the user chose in the menu or in a notice.
fn act(app: &AppHandle, me: &Me, name: &str) {
    let (app, me, name) = (app.clone(), me.clone(), name.to_string());
    // Some of it takes seconds, and the window has to stay alive.
    std::thread::spawn(move || {
        eprintln!("chosen: {name}");
        let state = hold(&me.state).clone();
        let result: Result<()> = (|| {
            match name.as_str() {
                "open" => show(&app),
                "quit" => quit(&app, &me),
                "pause" => {
                    let page = hold(&me.page).clone().context("Langrad is not ready yet")?;
                    let name = if state == "paused" { "resume" } else { "pause" };
                    let answer = page.call(name)?;
                    set_state(&app, &me, answer["state"].as_str().unwrap_or("ready"));
                }
                "stop" | "resume" if state == "stopped" => {
                    engine::command(&me.home, "resume")?;
                    show_notice(&app, &me, Notice::starting(), "starting");
                    follow(app.clone(), me.clone());
                }
                // `follow` sees that everything was stopped and says so.
                "stop" => {
                    let failed = state == "failed";
                    engine::command(&me.home, "stop")?;
                    if failed {
                        show_notice(&app, &me, Notice::stopped(), "stopped");
                    }
                }
                "again" if state == "failed" => {
                    show_notice(&app, &me, Notice::starting(), "starting");
                    follow(app.clone(), me.clone());
                }
                "back" if state == "failed" => {
                    let updater = me.updater.as_ref().context("updates are not set up")?;
                    updater.go_back(now())?;
                    restart(&app, &me);
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("error: {e:#}");
            let _ = notice::notify(&format!("{e:#}"));
        }
    });
}

/// The library for the icon is not on every Linux, and without it the attempt
/// to show one would end this program.
#[cfg(target_os = "linux")]
fn tray_possible() -> bool {
    [
        "libayatana-appindicator3.so.1",
        "libappindicator3.so.1",
        "libayatana-appindicator3.so",
        "libappindicator3.so",
    ]
    .iter()
    // SAFETY: a known system library, the same that the icon needs anyway.
    .any(|name| unsafe { libloading::Library::new(name) }.is_ok())
}

#[cfg(not(target_os = "linux"))]
fn tray_possible() -> bool {
    true
}

fn make_tray(app: &AppHandle, me: &Me) -> Result<()> {
    ensure!(tray_possible(), "libayatana-appindicator3 is not installed");
    let item = |id: &str, text: &str, on: bool| MenuItem::with_id(app, id, text, on, None::<&str>);
    let items = Items {
        state: item("state", words("starting"), false)?,
        pause: item("pause", "Pause all work", false)?,
        stop: item("stop", "Stop everything", true)?,
    };
    let (open, quit) = (
        item("open", "Open Langrad", true)?,
        item("quit", "Quit Langrad", true)?,
    );
    let line = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &items.state,
            &line()?,
            &open,
            &items.pause,
            &items.stop,
            &line()?,
            &quit,
        ],
    )?;
    let chosen = me.clone();
    let mut tray = TrayIconBuilder::with_id("langrad")
        .menu(&menu)
        .tooltip(words("starting"))
        .on_menu_event(move |app, event| act(app, &chosen, event.id().as_ref()));
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    *hold(&me.items) = Some(items);
    Ok(())
}

fn make_window(app: &AppHandle, me: &Me, hidden: bool) -> Result<()> {
    let url = WebviewUrl::CustomProtocol(notice::address().parse()?);
    let (nav, nav_app, loaded) = (me.clone(), app.clone(), me.clone());
    let window = WebviewWindowBuilder::new(app, WINDOW, url)
        .title("Langrad")
        .inner_size(1180.0, 780.0)
        .min_inner_size(420.0, 480.0)
        .visible(false)
        // Nothing but Langrad's own pages may ever load here.
        .on_navigation(move |url| {
            let url = url.as_str();
            if let Some(name) = notice::action(url) {
                // The page of the engine has functions of its own.
                if hold(&nav.page).is_none() {
                    act(&nav_app, &nav, name);
                }
                return false;
            }
            url == notice::address() || hold(&nav.page).as_ref().is_some_and(|p| p.owns(url))
        })
        .on_page_load(move |window, load| {
            if load.event() == PageLoadEvent::Finished {
                page_loaded(window.app_handle(), &loaded, load.url().as_str());
            }
        })
        .build()?;
    let screens: Vec<_> = window
        .available_monitors()?
        .iter()
        .map(|m| {
            let (at, size) = (m.position(), m.size());
            (at.x, at.y, size.width, size.height)
        })
        .collect();
    if let Some(p) = Place::load(&me.home).filter(|p| p.reachable(&screens)) {
        window.set_size(PhysicalSize::new(p.width, p.height))?;
        window.set_position(PhysicalPosition::new(p.x, p.y))?;
    }
    if hidden {
        hide(app);
    } else {
        show(app);
    }
    Ok(())
}

/// The page is there. A version on trial has now shown that it works, unless
/// it could not update the databases.
fn page_loaded(app: &AppHandle, me: &Me, url: &str) {
    let page = hold(&me.page).clone().filter(|p| p.owns(url));
    let Some(page) = page else {
        return;
    };
    let (app, me) = (app.clone(), me.clone());
    std::thread::spawn(move || {
        let Some(updater) = me.updater.as_ref().filter(|_| on_trial(&me)) else {
            return eprintln!("page loaded");
        };
        match page.call("window-state") {
            Ok(v) if v["data"] != "failed" => {
                if let Err(e) = updater.works() {
                    eprintln!("error: {e:#}");
                }
                eprintln!("page loaded, version {VERSION} works");
            }
            Ok(_) => failed(&app, &me, "the databases could not be updated".into()),
            Err(e) => failed(&app, &me, format!("{e:#}")),
        }
    });
}

fn remember_place(app: &AppHandle, me: &Me) {
    let Some(w) = window(app) else { return };
    // The size of a full screen or a small icon is not the one to go back to.
    if w.is_minimized().unwrap_or(true) || w.is_fullscreen().unwrap_or(true) {
        return;
    }
    if let (Ok(at), Ok(size)) = (w.outer_position(), w.inner_size()) {
        let place = Place {
            x: at.x,
            y: at.y,
            width: size.width,
            height: size.height,
        };
        *hold(&me.place) = Some((place, Instant::now()));
    }
}

fn save_place(me: &Me, at_least: Duration) {
    let mut place = hold(&me.place);
    if let Some((p, _)) = place.take_if(|(_, since)| since.elapsed() >= at_least)
        && let Err(e) = p.save(&me.home)
    {
        eprintln!("error: {e:#}");
    }
}

pub fn run(home: PathBuf, updater: Option<Updater>, hidden: bool) -> Result<()> {
    let me = Arc::new(Shared {
        home,
        updater,
        engine: Mutex::new(None),
        page: Mutex::new(None),
        notice: Mutex::new(Notice::starting()),
        state: Mutex::new("starting".into()),
        items: Mutex::new(None),
        keep_running: AtomicBool::new(false),
        ending: AtomicBool::new(false),
        place: Mutex::new(None),
        crashes: Mutex::new(Vec::new()),
    });
    let (shown, setup, events) = (me.clone(), me.clone(), me.clone());
    let app = tauri::Builder::default()
        .register_uri_scheme_protocol(notice::SCHEME, move |_, _| {
            let html = hold(&shown.notice).html().into_bytes();
            Response::builder()
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .header(
                    "Content-Security-Policy",
                    "default-src 'none'; style-src 'unsafe-inline'",
                )
                .body(html)
                .expect("fixed headers")
        })
        .setup(move |app| {
            let app = app.handle();
            // Some Linux desktops have no place for such an icon.
            if let Err(e) = make_tray(app, &setup) {
                eprintln!("no menu bar icon: {e:#}");
            }
            make_window(app, &setup, hidden)?;
            follow(app.clone(), setup.clone());
            let (app, me) = (app.clone(), setup.clone());
            std::thread::spawn(move || {
                while !me.ending.load(Ordering::SeqCst) {
                    if launch::asked_to_show(&me.home) {
                        eprintln!("asked to show");
                        show(&app);
                    }
                    save_place(&me, Duration::from_secs(1));
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
            Ok(())
        })
        .on_window_event(move |window, event| {
            let app = window.app_handle();
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    // Without the icon nobody would find it again.
                    let icon = hold(&events.items).is_some();
                    if icon && events.keep_running.load(Ordering::SeqCst) {
                        api.prevent_close();
                        hide(app);
                    }
                }
                WindowEvent::Resized(_) | WindowEvent::Moved(_) => remember_place(app, &events),
                _ => {}
            }
        })
        .build(tauri::generate_context!())?;
    app.run(move |app, event| match event {
        RunEvent::Exit => {
            me.ending.store(true, Ordering::SeqCst);
            save_place(&me, Duration::ZERO);
            end_engine(&me);
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show(app),
        _ => {
            let _ = app;
        }
    });
    Ok(())
}

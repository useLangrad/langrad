//! Sharing a worker from the window. It answers while the window is open.
//! Strangers with the link get words from the model, and nothing else: no
//! notes, chats, files or actions.

use crate::sharing::{Wanted, key_and_desk, prepare};
use anyhow::{Context, Result, bail, ensure};
use engine::{Chat, Device, store::Store};
use serde_json::{Value, json};
use share::{
    Ask, PAGE, RELAYS,
    host::{self, Answerer, News, Open, Shared},
    link,
    model::ModelAnswerer,
    visit,
};
use std::{
    ops::ControlFlow,
    panic::{self, AssertUnwindSafe},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// One worker at a time, because each needs a model of its own in memory.
struct Running {
    worker: String,
    link: String,
    public: bool,
    /// loading, on, or ending
    state: &'static str,
    relays: usize,
    answered: usize,
    refused: usize,
    failed: usize,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    device: Option<Device>,
    /// What the user is looking at, waiting for a yes
    asked: Option<Wanted>,
    running: Option<Running>,
    /// Why the last one ended by itself
    trouble: String,
}

static STATE: Mutex<State> = Mutex::new(State {
    device: None,
    asked: None,
    running: None,
    trouble: String::new(),
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The device the window was started with
pub fn begin(device: Device) {
    state().device = Some(device);
}

/// A crash in the engine ends the sharing, not the window.
struct Careful {
    inner: ModelAnswerer,
    stop: Arc<AtomicBool>,
}

impl Answerer for Careful {
    fn answer(&mut self, ask: &Ask, piece: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<()> {
        panic::catch_unwind(AssertUnwindSafe(|| self.inner.answer(ask, piece))).unwrap_or_else(
            |_| {
                state().trouble = "The model stopped unexpectedly. Please try again.".into();
                self.stop.store(true, Ordering::Relaxed);
                bail!("the model stopped unexpectedly")
            },
        )
    }
}

pub fn command(home: &Path, name: &str, body: &Value) -> Result<Value> {
    match name {
        "share-status" => Ok(status()),
        "share-ask" => {
            let wanted: Wanted = serde_json::from_value(body.clone())?;
            let (card, learned) = prepare(home, &wanted)?;
            let approval = policy::approval(policy::Action::Publish, &wanted.subject()?);
            state().asked = Some(wanted);
            Ok(json!({"card": card, "learned": learned, "approval": approval}))
        }
        "share-start" => {
            // Taken away here, so that one yes starts one sharing.
            let wanted = state().asked.take().context("look at it again first")?;
            let code = body["approval"].as_str().unwrap_or_default();
            start(home, wanted, code)?;
            Ok(status())
        }
        "share-stop" => {
            if let Some(r) = &mut state().running {
                r.stop.store(true, Ordering::Relaxed);
                r.state = "ending";
            }
            Ok(status())
        }
        "share-list" => {
            let relays = RELAYS.map(String::from);
            let all = visit::list(&relays, Duration::from_secs(4))
                .context("looking at the public list")?;
            Ok(all
                .iter()
                .map(|(k, c)| json!({"link": link(PAGE, k, &relays), "card": c}))
                .collect())
        }
        _ => bail!("not found"),
    }
}

fn status() -> Value {
    let s = state();
    let running = s.running.as_ref().map(|r| {
        json!({"worker": r.worker, "link": r.link, "public": r.public, "state": r.state,
               "relays": r.relays, "answered": r.answered, "refused": r.refused, "failed": r.failed})
    });
    json!({"running": running, "trouble": s.trouble})
}

fn start(home: &Path, wanted: Wanted, code: &str) -> Result<()> {
    let (card, _) = prepare(home, &wanted)?;
    let active = crate::workers::active(home, &wanted.worker)?;
    let model = Store::new(home).path(&active.model)?;
    let gate = policy::Gate::open(home, &format!("share {}", wanted.worker))?;
    let detail = if wanted.public {
        "through a link and in the public list"
    } else {
        "through a link"
    };
    let subject = wanted.subject()?;
    gate.act_approved(policy::Action::Publish, detail, &subject, code, || {
        let (key, desk) = key_and_desk(home, &wanted.worker, wanted.new_link, wanted.away)?;
        let shared = Shared {
            key,
            card,
            relays: RELAYS.map(String::from).to_vec(),
            listed: wanted.public,
            desk,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let mut s = state();
        ensure!(s.running.is_none(), "a worker is already shared");
        let device = s.device.unwrap_or(Device::Auto);
        s.trouble.clear();
        s.running = Some(Running {
            worker: wanted.worker.clone(),
            link: link(PAGE, &shared.key.public(), &shared.relays),
            public: wanted.public,
            state: "loading",
            relays: 0,
            answered: 0,
            refused: 0,
            failed: 0,
            stop: stop.clone(),
        });
        drop(s);
        std::thread::spawn(move || {
            let work = || -> Result<()> {
                let answerer = Careful {
                    inner: ModelAnswerer {
                        chat: Chat::load(&model, device, 4096, active.adapter.as_deref())?,
                        about: wanted.about.clone(),
                        max_tokens: 512,
                    },
                    stop: stop.clone(),
                };
                if let Some(r) = &mut state().running
                    && r.state == "loading"
                {
                    r.state = "on";
                }
                host::run(&shared, answerer, Open::new(wanted.most), &stop, told)
            };
            let done = panic::catch_unwind(AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("The model stopped unexpectedly.")));
            let mut s = state();
            s.running = None;
            if let Err(e) = done {
                s.trouble = format!("{e:#}");
            }
        });
        Ok(())
    })
}

fn told(n: News) {
    let mut s = state();
    let Some(r) = &mut s.running else { return };
    match n {
        News::Connected(n) => r.relays = n,
        News::Answered { .. } => r.answered += 1,
        News::Left(_) => {}
        News::Refused { .. } => r.refused += 1,
        News::Failed(_) => r.failed += 1,
    }
}

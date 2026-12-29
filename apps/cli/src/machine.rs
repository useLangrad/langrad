//! The part of `langrad gpu` that runs on the rented machine. It takes one
//! job, teaches, and hands back what came out. Everything that is sent needs
//! the secret made for this one machine. When this program ends, for whatever
//! reason, the machine ends too.

use crate::{
    corrections::private_file,
    download::download,
    teach::{Teacher, normal},
    training::Lessons,
};
use anyhow::{Context, Result, bail, ensure};
use engine::{
    Device,
    store::{Manifest, Store, plain},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tiny_http::{Method, Request, Response, Server};

pub const PORT: u16 = 8000;
/// Of a file, sent at once. The way to the machine refuses 100 MB and more.
pub const PART: usize = 16 << 20;
/// The name of what the worker learned before
pub const BEFORE: &str = "before.safetensors";
/// Room for 5,000 examples of the longest kind
const MOST: u64 = 64 << 20;

#[derive(Serialize, Deserialize)]
pub struct Task {
    pub manifest: Manifest,
    /// The machine gets the model itself, from where everybody can
    pub public: bool,
    /// Whether the worker learned something before, sent as `BEFORE`
    pub before: bool,
    pub pairs: Vec<(String, String)>,
    pub unseen: Vec<(String, String)>,
}

struct Machine {
    home: PathBuf,
    /// Only its digest, compared in one go
    secret: [u8; 32],
    device: Device,
    /// What the other side is told
    state: Mutex<Value>,
    trained: Mutex<Option<PathBuf>>,
}

/// Wait for a job until `until`, or until told to end.
pub fn serve(
    server: &Server,
    home: &Path,
    secret: &str,
    device: Device,
    until: Instant,
) -> Result<()> {
    ensure!(secret.len() >= 32, "the secret is too short");
    fs::create_dir_all(home.join("in"))?;
    let m = Arc::new(Machine {
        home: home.into(),
        secret: Sha256::digest(secret).into(),
        device,
        state: Mutex::new(json!({"phase": "waiting"})),
        trained: Mutex::new(None),
    });
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        let Some(mut request) = server.recv_timeout(left.min(Duration::from_secs(5)))? else {
            continue;
        };
        if !m.knows(&request) {
            let _ = request.respond(Response::empty(403));
            continue;
        }
        let (method, path) = (request.method().clone(), request.url().to_string());
        if method == Method::Post && path == "/end" {
            let _ = request.respond(Response::empty(200));
            return Ok(());
        }
        if method == Method::Get && path == "/trained" {
            let file = m.trained.lock().expect("not poisoned").clone();
            let _ = match file.and_then(|f| fs::File::open(f).ok()) {
                Some(f) => request.respond(Response::from_file(f)),
                None => request.respond(Response::empty(404)),
            };
            continue;
        }
        let (code, v) = match m.answer(&method, &path, &mut request) {
            Ok(v) => (200, v),
            Err(e) => (400, json!({"error": format!("{e:#}")})),
        };
        let _ = request.respond(Response::from_string(v.to_string()).with_status_code(code));
    }
    Ok(())
}

impl Machine {
    fn knows(&self, r: &Request) -> bool {
        let given = r.headers().iter().find(|h| h.field.equiv("Authorization"));
        given
            .and_then(|h| h.value.as_str().strip_prefix("Bearer "))
            .is_some_and(|s| <[u8; 32]>::from(Sha256::digest(s)) == self.secret)
    }

    fn set(&self, v: Value) {
        *self.state.lock().expect("not poisoned") = v;
    }

    fn answer(self: &Arc<Self>, method: &Method, path: &str, r: &mut Request) -> Result<Value> {
        let parts: Vec<&str> = path.split('/').skip(1).collect();
        match (method, parts.as_slice()) {
            (Method::Get, ["state"]) => {
                let mut v = self.state.lock().expect("not poisoned").clone();
                let mut here = json!({});
                for f in fs::read_dir(self.home.join("in"))? {
                    let f = f?;
                    here[&*f.file_name().to_string_lossy()] = json!(f.metadata()?.len());
                }
                v["here"] = here;
                Ok(v)
            }
            (Method::Put, ["part", name, at]) => {
                ensure!(plain(name), "file name {name:?} is not allowed");
                self.must_wait()?;
                let at: u64 = at.parse()?;
                let mut part = Vec::new();
                r.as_reader().take(PART as u64 + 1).read_to_end(&mut part)?;
                ensure!(part.len() <= PART, "the part is too large");
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(self.home.join("in").join(name))?;
                // A part that was sent again takes the place of the first try.
                ensure!(f.metadata()?.len() >= at, "an earlier part is missing");
                f.set_len(at)?;
                f.seek(SeekFrom::Start(at))?;
                f.write_all(&part)?;
                Ok(json!({"size": at + part.len() as u64}))
            }
            (Method::Post, ["start"]) => {
                let task: Task = serde_json::from_reader(r.as_reader().take(MOST))?;
                task.manifest.check()?;
                self.must_wait()?;
                self.set(json!({"phase": "model"}));
                let me = self.clone();
                std::thread::spawn(move || {
                    if let Err(e) = me.work(task) {
                        me.set(json!({"phase": "failed", "error": format!("{e:#}")}));
                    }
                });
                Ok(json!({}))
            }
            _ => bail!("not found"),
        }
    }

    fn must_wait(&self) -> Result<()> {
        let state = self.state.lock().expect("not poisoned");
        ensure!(state["phase"] == "waiting", "the machine has a job already");
        Ok(())
    }

    fn work(&self, task: Task) -> Result<()> {
        let store = Store::new(&self.home);
        let came = self.home.join("in");
        store.import(&task.manifest, |f| {
            if task.public {
                return download(&task.manifest, f);
            }
            let at = came.join(&f.path);
            Ok(Box::new(
                fs::File::open(&at).with_context(|| format!("{} was not sent", f.path))?,
            ))
        })?;
        let recipe = normal(self.device);
        let teacher = Teacher {
            home: &self.home,
            store: &store,
            recipe: &recipe,
        };
        let lessons = Lessons {
            pairs: task.pairs,
            corrections: Vec::new(),
            own: true,
            unseen: task.unseen,
        };
        let before = task.before.then(|| came.join(BEFORE));
        let say = |mut v: Value| {
            v["phase"] = json!("learning");
            self.set(v);
        };
        let mut learned = teacher.learn(
            &task.manifest.name,
            before.as_ref(),
            lessons,
            &self.home,
            say,
            || false,
        )?;
        let raw = fs::read(&learned.trained)?;
        learned.result["phase"] = json!("done");
        learned.result["sha256"] = json!(format!("{:x}", Sha256::digest(&raw)));
        learned.result["size"] = json!(raw.len());
        *self.trained.lock().expect("not poisoned") = Some(learned.trained);
        self.set(learned.result);
        Ok(())
    }
}

/// `langrad gpu machine`, started by the commands in `gpu::commands`.
pub fn run(home: &Path, minutes: u64, device: Device) -> Result<()> {
    let secret = std::env::var("LANGRAD_GPU_SECRET").context("LANGRAD_GPU_SECRET is missing")?;
    let server = Server::http(("0.0.0.0", PORT)).map_err(|e| anyhow::anyhow!("{e}"))?;
    eprintln!("waiting for the job, at most {minutes} minutes");
    // Nobody else may read what comes in, also on the machine itself.
    drop(private_file(&home.join("started"), true)?);
    let until = Instant::now() + Duration::from_secs(minutes * 60);
    serve(&server, home, &secret, device, until)
}

mod adult;
mod api;
mod app;
mod automation;
mod backup;
mod builtin;
mod chatting;
mod coding;
mod coins;
mod conditions;
mod corrections;
mod download;
mod exam;
mod examples;
mod gpu;
mod halt;
mod listen;
mod machine;
mod market;
mod media;
mod mind;
mod night;
mod office;
mod ollama;
mod own;
mod projects;
mod proof;
mod registry;
mod remote;
mod schedule;
mod sharing;
mod teach;
mod team;
mod training;
mod watch;
mod workers;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use engine::{
    Answer, Chat, Device, SamplerConfig,
    quant::Format,
    store::{Manifest, Store},
};
use serde_json::json;
use std::{
    io::{Read, Write},
    ops::ControlFlow,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

#[derive(Parser)]
#[command(name = "langrad", version, about = "AI workers you own")]
struct Cli {
    /// Print results as JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show whether this computer is ready
    Doctor,
    /// Check the engine on this computer against values PyTorch worked out:
    /// the same next words, the same scores and the same gradients
    Proof,
    /// Say that you are 18 or older, for the models made for adults
    Adult,
    /// Manage local models
    Models {
        #[command(subcommand)]
        command: Models,
    },
    /// Save a model, or a worker with what it learned, as a GGUF file for
    /// Ollama, llama.cpp and similar programs
    Export {
        #[arg(long, default_value = "qwen3-0.6b")]
        model: String,
        /// Export this worker, using the version you kept
        #[arg(long, conflicts_with_all = ["model", "adapter"])]
        worker: Option<String>,
        /// Trained add-on to include
        #[arg(long)]
        adapter: Option<PathBuf>,
        /// Bits for each weight: 16, 8 or 4
        #[arg(long, default_value_t = 8)]
        bits: u32,
        /// New folder for the result
        #[arg(long)]
        out: PathBuf,
    },
    /// Train a small model from nothing on question and answer pairs, and
    /// install it. Stopping and running the same command again continues.
    Grow {
        /// Lines of {"question": ..., "answer": ...}
        #[arg(long)]
        data: PathBuf,
        /// Name of the new model
        #[arg(long, default_value = "langrad-tiny")]
        name: String,
        /// Folder for the model files and the saved progress
        #[arg(long)]
        work: PathBuf,
        #[arg(long, default_value_t = 4096)]
        vocab: usize,
        #[arg(long, default_value_t = 256)]
        hidden: usize,
        #[arg(long, default_value_t = 6)]
        layers: usize,
        #[arg(long, default_value_t = 4)]
        heads: usize,
        #[arg(long, default_value_t = 2)]
        kv_heads: usize,
        #[arg(long, default_value_t = 640)]
        ff: usize,
        /// Longest stretch of tokens the model sees
        #[arg(long, default_value_t = 512)]
        context: usize,
        #[arg(long, default_value_t = 6000)]
        steps: u64,
        /// Stretches of `context` tokens in each step
        #[arg(long, default_value_t = 32)]
        batch: usize,
        #[arg(long, default_value_t = 2e-3)]
        learning_rate: f32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Only print the number of weights
        #[arg(long)]
        count: bool,
    },
    /// Ask a local model one question. Never uses the network.
    Ask {
        prompt: String,
        #[arg(long, default_value = "qwen3-0.6b")]
        model: String,
        /// Ask this worker, using the version you kept
        #[arg(long, conflicts_with_all = ["model", "adapter"])]
        worker: Option<String>,
        #[arg(long, default_value_t = 256)]
        max_tokens: usize,
        /// Most tokens to keep in memory, prompt included
        #[arg(long, default_value_t = 4096)]
        context: usize,
        /// 0 always picks the most likely token
        #[arg(long, default_value_t = 0.0)]
        temperature: f32,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
        /// Trained add-on to use with the model
        #[arg(long)]
        adapter: Option<PathBuf>,
    },
    /// Open Langrad in your browser. Everything stays on this computer.
    App(app::AppArgs),
    /// Hold a conversation. Works offline and is saved on this computer only.
    Chat(chatting::ChatArgs),
    /// Turn speech in a sound file into text. Works offline.
    Hear(media::HearArgs),
    /// Read a text aloud. Works offline.
    Say(media::SayArgs),
    /// Make a picture from a description, or change one. Works offline.
    Draw(media::DrawArgs),
    /// Search, show, export or erase saved chats
    Chats {
        #[command(subcommand)]
        command: chatting::History,
    },
    /// Notes you asked to be remembered in later chats
    Memory {
        #[command(subcommand)]
        command: chatting::Memory,
    },
    /// Let a worker repair the failing tests of a Rust project. It works in a
    /// closed copy and proposes a change; the project itself is not touched.
    Run(coding::RunArgs),
    /// Review, apply or undo the changes workers propose
    Changes {
        #[command(subcommand)]
        command: coding::Command,
    },
    /// Score a model on a folder of bug-fixing tasks with hidden tests
    Eval {
        #[arg(long)]
        suite: PathBuf,
        #[arg(long, default_value = "qwen3-0.6b")]
        model: String,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
        /// Trained add-on to use with the model
        #[arg(long)]
        adapter: Option<PathBuf>,
        /// Answers allowed for each task; it counts if any of them is right
        #[arg(long, default_value_t = 1)]
        answers: usize,
        /// Save the full report, answers included
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Create a worker or store a trained version for it
    Worker {
        #[command(subcommand)]
        command: workers::Command,
    },
    /// List a worker's versions; the one in use has a star
    Versions { worker: String },
    /// Start using a trained version
    Keep { worker: String, version: i64 },
    /// Refuse a trained version and erase its file
    Reject { worker: String, version: i64 },
    /// Go back to the version used before the last keep
    Undo { worker: String },
    /// Correct the last answer from `ask`. Saved on this computer only.
    Correct(corrections::CorrectArgs),
    /// Review, edit, approve, export or forget saved corrections
    Corrections {
        #[command(subcommand)]
        command: corrections::Command,
    },
    /// Your own examples, from a file, for a worker to learn from
    Examples {
        #[command(subcommand)]
        command: examples::Command,
    },
    /// Train an add-on. Run again to continue after a stop.
    Train(training::TrainArgs),
    /// Learn from allowed corrections while the computer is idle and plugged in,
    /// then compare the new version with the current one
    Night(night::NightArgs),
    /// Learn from allowed corrections right now, in minutes instead of a night
    Teach(teach::TeachArgs),
    /// Teach a worker on a graphics card that you rent by the hour. You pay
    /// the company it belongs to; the machine ends by itself.
    Gpu {
        #[command(subcommand)]
        command: gpu::Command,
    },
    /// Learn every night without typing a command
    Nights {
        #[command(subcommand)]
        command: schedule::Nights,
    },
    /// Draft texts, read invoices, add up holdings, and answer from documents.
    /// Works offline and never sends anything.
    Office {
        #[command(subcommand)]
        command: office::Office,
    },
    /// Let programs on this computer use your workers, with a key for each
    Api {
        #[command(subcommand)]
        command: api::Api,
    },
    /// Workflows on a schedule. What reaches outside waits for your approval.
    Automate {
        #[command(subcommand)]
        command: automation::Auto,
    },
    /// Encrypted backup in a folder you choose. Off until you set it up.
    Backup {
        #[command(subcommand)]
        command: backup::Backup,
    },
    /// Watch public addresses on Robinhood Chain and be told about transfers,
    /// permissions and changed contracts. It only looks: no keys, no payments.
    Watch {
        #[command(subcommand)]
        command: watch::Watching,
    },
    /// Let others talk to a worker through a link, answered by this computer
    Share(sharing::ShareArgs),
    /// Talk to a worker that somebody shared
    Talk {
        /// The link you were given
        link: String,
    },
    /// Look into tokens on Robinhood Chain by your own rules, or launch a coin
    Token {
        #[command(subcommand)]
        command: coins::Token,
    },
    /// Write into a public registry who made a worker and which versions it
    /// has, signed with your own wallet. Only fingerprints, never the worker.
    Registry {
        #[command(subcommand)]
        command: registry::Registry,
    },
    /// Find trained workers on a market, add them to your own, or hand in one
    /// of yours for review and sale
    Market {
        #[command(subcommand)]
        command: market::Command,
    },
    /// Keep chats, notes, files, workers and tasks together in projects
    Projects(projects::ProjectsArgs),
    /// Let paired browsers use this computer from elsewhere. Off until you turn
    /// it on.
    Remote {
        #[command(subcommand)]
        command: remote::Command,
    },
    /// Let a small team of workers repair a project
    Team {
        #[command(subcommand)]
        command: team::Command,
    },
    /// Show the workers that people share with everybody right now
    Network,
    /// Show what workers did, what was refused and what you approved
    Activity {
        /// How many actions to show
        #[arg(long, default_value_t = 30)]
        last: u32,
        /// Erase the whole record
        #[arg(long)]
        erase: bool,
    },
    /// Stop all work at once and refuse new work until `resume`
    Stop,
    /// Allow work again after `stop`
    Resume,
    /// Show the latest morning report
    Report { worker: String },
}

#[derive(Subcommand)]
enum Models {
    /// Bring your own model: a folder, a GGUF file, one from Ollama such as
    /// ollama:qwen3:0.6b, or a public model on Hugging Face such as
    /// Qwen/Qwen3-0.6B. It is tried once before it stays installed.
    Add {
        from: String,
        /// How to call it here
        #[arg(long)]
        name: Option<String>,
        /// Its licence, if that is not on its page
        #[arg(long)]
        license: Option<String>,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
    },
    /// Install a model, checking every file against its pinned digest
    Import {
        #[arg(long)]
        manifest: PathBuf,
        /// Read the files from this folder instead of downloading them
        #[arg(long)]
        from: Option<PathBuf>,
    },
    List,
    /// Make a smaller copy of an installed model. It needs less memory and
    /// answers slightly differently.
    Shrink {
        name: String,
        /// Bits for each weight: 8 or 4
        #[arg(long, default_value_t = 8)]
        bits: u32,
    },
    /// Re-check an installed model against its digests
    Verify {
        name: String,
    },
}

fn home() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("LANGRAD_HOME") {
        return Ok(h.into());
    }
    Ok(std::env::home_dir()
        .context("no home folder found; set LANGRAD_HOME")?
        .join(".langrad"))
}

/// Everything is kept here, code of projects included, so other users of this
/// computer are kept out. A folder the user chose keeps its permissions.
#[cfg(unix)]
fn keep_private(home: &Path, chosen: bool) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if !home.exists() {
        let mut new = std::fs::DirBuilder::new();
        new.recursive(true).mode(0o700).create(home)?;
    } else if !chosen && home.metadata()?.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// On Windows the user's own folder is already closed to other users.
#[cfg(not(unix))]
fn keep_private(home: &Path, _: bool) -> Result<()> {
    Ok(std::fs::create_dir_all(home)?)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if json {
                eprintln!("{}", json!({ "error": format!("{e:#}") }));
            } else {
                eprintln!("error: {}", code::project::plain(&format!("{e:#}")));
            }
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let home = home()?;
    keep_private(&home, std::env::var_os("LANGRAD_HOME").is_some())?;
    let store = Store::new(&home);
    // These must work whatever state the databases are in, and the window has
    // functions to recover them.
    if !matches!(
        cli.command,
        Cmd::App(_) | Cmd::Doctor | Cmd::Stop | Cmd::Resume | Cmd::Models { .. }
    ) {
        app::system::ensure_ready(&home)?;
    }
    if matches!(
        cli.command,
        Cmd::Ask { .. }
            | Cmd::App(_)
            | Cmd::Chat(_)
            | Cmd::Hear(_)
            | Cmd::Say(_)
            | Cmd::Draw(_)
            | Cmd::Run(_)
            | Cmd::Eval { .. }
            | Cmd::Train(_)
            | Cmd::Night(_)
            | Cmd::Teach(_)
            | Cmd::Gpu { .. }
            | Cmd::Office { .. }
            | Cmd::Share(_)
            | Cmd::Talk { .. }
            | Cmd::Token { .. }
            | Cmd::Registry { .. }
            | Cmd::Market { .. }
            | Cmd::Models {
                command: Models::Add { .. }
            }
            | Cmd::Api {
                command: api::Api::Serve { .. } | api::Api::Mcp { .. }
            }
            | Cmd::Automate {
                command: automation::Auto::Run { .. }
            }
            | Cmd::Watch { .. }
            | Cmd::Team {
                command: team::Command::Run(_)
                    | team::Command::Resume { .. }
                    | team::Command::Compare(_)
            }
    ) {
        halt::watch(&home)?;
    }
    match cli.command {
        Cmd::Doctor => doctor(&store, cli.json),
        Cmd::Proof => proof::run(&store, cli.json),
        Cmd::Adult => {
            adult::confirm(&home)?;
            println!("The models for adults can be used now.");
            Ok(())
        }
        Cmd::Models { command } => match command {
            Models::Add {
                from,
                name,
                license,
                device,
            } => {
                let wanted = own::Wanted {
                    from,
                    name,
                    license,
                };
                let m = own::add(&home, download::download, &wanted, device, &market::told)?;
                if cli.json {
                    println!(
                        "{}",
                        json!({"installed": m.name, "license": m.license, "public": m.is_public()})
                    );
                } else {
                    println!("installed {} ({})", m.name, m.license);
                    println!("  langrad worker create NAME --model {}", m.name);
                }
                Ok(())
            }
            Models::Import { manifest, from } => {
                let m = Manifest::read(&manifest)?;
                let dir = store.import(&m, |f| -> Result<Box<dyn Read>> {
                    if let Some(from) = &from {
                        let p = from.join(&f.path);
                        let file = std::fs::File::open(&p)
                            .with_context(|| format!("opening {}", p.display()))?;
                        return Ok(Box::new(file));
                    }
                    eprintln!("downloading {} ({} MB)", f.path, f.size / 1_000_000);
                    download::download(&m, f)
                })?;
                if cli.json {
                    println!(
                        "{}",
                        json!({"installed": m.name, "path": dir, "license": m.license})
                    );
                } else {
                    println!("installed {} ({}) in {}", m.name, m.license, dir.display());
                }
                Ok(())
            }
            Models::List => {
                let all = store.list()?;
                if cli.json {
                    println!("{}", serde_json::to_string(&all)?);
                } else if all.is_empty() {
                    println!("no models installed");
                } else {
                    for m in all {
                        println!("{}\t{}\t{}", m.name, m.license, m.revision);
                    }
                }
                Ok(())
            }
            Models::Shrink { name, bits } => {
                let m = store.shrink(&name, bits)?;
                let size: u64 = m.files.iter().map(|f| f.size).sum();
                if cli.json {
                    println!("{}", json!({"installed": m.name, "bytes": size}));
                } else {
                    println!("installed {} ({} MB)", m.name, size / 1_000_000);
                }
                Ok(())
            }
            Models::Verify { name } => {
                store.verify(&name)?;
                if cli.json {
                    println!("{}", json!({"verified": name}));
                } else {
                    println!("{name} matches its pinned digests");
                }
                Ok(())
            }
        },
        Cmd::Grow {
            data,
            name,
            work,
            vocab,
            hidden,
            layers,
            heads,
            kv_heads,
            ff,
            context,
            steps,
            batch,
            learning_rate,
            seed,
            count,
        } => {
            let shape = engine::grow::Shape {
                vocab,
                hidden,
                layers,
                heads,
                kv_heads,
                head_dim: hidden / heads,
                ff,
                context,
            };
            shape.check()?;
            if count {
                println!("{} weights", shape.size());
                return Ok(());
            }
            let model = work.join("model");
            let plan = engine::grow::Plan {
                shape,
                steps,
                batch,
                learning_rate,
                seed,
                checkpoint: work.join("progress.safetensors"),
                every: 500,
            };
            engine::grow::run(&data, &model, &plan, |line| println!("{line}"))?;
            let at = store.add(
                &name,
                &model,
                "Apache-2.0",
                "trained from nothing on this computer by langrad grow",
            )?;
            println!("installed {name} at {}", at.display());
            Ok(())
        }
        Cmd::Export {
            mut model,
            worker,
            mut adapter,
            bits,
            out,
        } => {
            if let Some(worker) = &worker {
                let active = workers::active(&home, worker)?;
                (model, adapter) = (active.model, active.adapter);
            }
            let name = worker.unwrap_or_else(|| model.clone());
            let format = Format::from_bits(bits)?;
            let file = workers::write_gguf(&store, &model, adapter, format, &name, &out)?;
            let size = file.metadata()?.len();
            if cli.json {
                println!("{}", json!({"exported": name, "file": file, "bytes": size}));
            } else {
                println!("saved {} ({} MB)", file.display(), size / 1_000_000);
                println!(
                    "for Ollama: cd {:?} && ollama create NAME -f Modelfile",
                    out
                );
            }
            Ok(())
        }
        Cmd::Ask {
            prompt,
            mut model,
            worker,
            max_tokens,
            context,
            temperature,
            seed,
            device,
            mut adapter,
        } => {
            if let Some(worker) = &worker {
                let active = workers::active(&home, worker)?;
                (model, adapter) = (active.model, active.adapter);
            }
            let sampling = SamplerConfig {
                temperature,
                top_p: 0.8,
                top_k: 20,
                seed,
            };
            adult::check(&home, &model, "", [prompt.as_str()].into_iter())?;
            let mut chat = open_chat(&store, &model, device, context, adapter.as_deref())?;
            let answer = ask(&mut chat, &model, &prompt, max_tokens, sampling, cli.json)?;
            corrections::remember(&home, &model, &prompt, &answer.text)
        }
        Cmd::Eval {
            suite,
            model,
            device,
            adapter,
            answers,
            out,
        } => {
            let mut chat = open_chat(&store, &model, device, 2048, adapter.as_deref())?;
            let about = json!({"model": model, "adapter": adapter, "suite": suite});
            exam::evaluate(&mut chat, &suite, answers, about, out.as_deref(), cli.json)
        }
        Cmd::App(args) => app::run(&home, &args),
        Cmd::Chat(args) => {
            ensure!(!cli.json, "chat has no JSON output; use `ask --json`");
            chatting::chat(&home, &store, &args)
        }
        Cmd::Hear(args) => media::hear(&home, &store, &args, cli.json),
        Cmd::Say(args) => media::say(&home, &store, &args, cli.json),
        Cmd::Draw(args) => media::draw(&store, &args, cli.json),
        Cmd::Chats { command } => chatting::history(&home, command, cli.json),
        Cmd::Memory { command } => chatting::memory(&home, command, cli.json),
        Cmd::Run(args) => coding::run(&home, &store, &args, cli.json),
        Cmd::Changes { command } => coding::changes(&home, command, cli.json),
        Cmd::Worker { command } => workers::run(&home, &store, command, cli.json),
        Cmd::Versions { worker } => workers::versions(&home, &worker, cli.json),
        Cmd::Keep { worker, version } => workers::keep(&home, &worker, version, cli.json),
        Cmd::Reject { worker, version } => workers::reject(&home, &worker, version, cli.json),
        Cmd::Undo { worker } => workers::undo(&home, &worker, cli.json),
        Cmd::Correct(args) => corrections::correct(&home, &args, cli.json),
        Cmd::Corrections { command } => corrections::run(&home, command, cli.json),
        Cmd::Train(args) => training::train(&home, &store, &args, cli.json),
        Cmd::Night(args) => night::run(&home, &store, &args, cli.json),
        Cmd::Examples { command } => examples::run(&home, &store, command, cli.json),
        Cmd::Teach(args) => teach::run(&home, &store, &args, cli.json),
        Cmd::Gpu { command } => gpu::run(&home, &store, command, cli.json),
        Cmd::Nights { command } => schedule::run(&home, command, cli.json),
        Cmd::Activity { last, erase } => coding::activity(&home, last, erase, cli.json),
        Cmd::Office { command } => office::run(&store, command, cli.json),
        Cmd::Api { command } => api::run(&home, command, cli.json),
        Cmd::Automate { command } => automation::run(&home, command, cli.json),
        Cmd::Backup { command } => backup::run(&home, command, cli.json),
        Cmd::Watch { command } => watch::run(&home, command, cli.json),
        Cmd::Share(args) => sharing::share(&home, &store, &args, cli.json),
        Cmd::Talk { link } => sharing::talk(&link, cli.json),
        Cmd::Token { command } => coins::run(&home, &store, command, cli.json),
        Cmd::Market { command } => market::run(&home, download::download, command, cli.json),
        Cmd::Registry { command } => registry::run(&home, command, cli.json),
        Cmd::Projects(args) => projects::run(&home, args, cli.json, learn::now()?),
        Cmd::Remote { command } => remote::run(&home, command, cli.json),
        Cmd::Team { command } => team::run(&home, &store, command, cli.json),
        Cmd::Network => sharing::network(cli.json),
        Cmd::Stop => halt::stop(&home, cli.json),
        Cmd::Resume => halt::resume(&home, cli.json),
        Cmd::Report { worker } => night::show(&home, &worker, cli.json),
    }
}

fn open_chat(
    store: &Store,
    name: &str,
    device: Device,
    context: usize,
    adapter: Option<&Path>,
) -> Result<Chat> {
    let chat = Chat::load(&store.path(name)?, device, context, adapter)?;
    if let Some(note) = &chat.note {
        eprintln!("{note}");
    }
    Ok(chat)
}

fn ask(
    chat: &mut Chat,
    model: &str,
    prompt: &str,
    max_tokens: usize,
    sampling: SamplerConfig,
    json: bool,
) -> Result<Answer> {
    let q = mind::Question {
        about: "",
        turns: &[],
        question: prompt,
        max_tokens,
        sampling,
    };
    let (a, _) = adult::talk(chat, model, &q, |part| {
        let text = match part {
            adult::Part::More(text) => text,
            adult::Part::Instead("") => "\n\n",
            adult::Part::Instead(_) => "",
        };
        let mut out = std::io::stdout();
        if !json && (write!(out, "{}", chatting::clean(text)).is_err() || out.flush().is_err()) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    if json {
        println!("{}", serde_json::to_string(&a)?);
    } else {
        println!();
        eprintln!(
            "[{} tokens, first after {:.1}s, then {:.1}/s, on {}]",
            a.output_tokens,
            a.first_token_ms as f64 / 1000.0,
            a.tokens_per_second,
            chat.device()
        );
    }
    Ok(a)
}

fn doctor(store: &Store, json: bool) -> Result<()> {
    let text = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    // Linux describes itself in files, one "name : value" per line.
    let line = |file: &str, name: &str| {
        let all = std::fs::read_to_string(file).ok()?;
        let line = all.lines().find(|l| l.starts_with(name))?;
        Some(line.split_once(':')?.1.trim().to_string())
    };
    let chip = text("sysctl", &["-n", "machdep.cpu.brand_string"])
        .or_else(|| line("/proc/cpuinfo", "model name"))
        .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok());
    let memory = text("sysctl", &["-n", "hw.memsize"])
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| {
            let kilobytes = line("/proc/meminfo", "MemTotal")?;
            Some(kilobytes.split(' ').next()?.parse::<u64>().ok()? * 1024)
        });
    let cargo = text("cargo", &["--version"]);
    let sandbox = sandbox::available().is_ok();
    let models: Vec<String> = store.list()?.into_iter().map(|m| m.name).collect();
    if json {
        println!(
            "{}",
            json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "chip": chip,
                   "memory_bytes": memory, "cargo": cargo, "native_sandbox": sandbox,
                   "models": models, "ready": models.iter().any(|m| media::chats(m))})
        );
        return Ok(());
    }
    let show = |v: Option<String>| v.unwrap_or_else(|| "not found".into());
    println!(
        "system   {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("chip     {}", show(chip));
    println!(
        "memory   {}",
        show(memory.map(|b| format!("{} GB", b >> 30)))
    );
    println!("cargo    {}", show(cargo));
    println!(
        "sandbox  {}",
        if sandbox {
            "available"
        } else {
            "not found; chat works, repairing code does not"
        }
    );
    if models.is_empty() {
        println!("models   none; run `langrad models import --manifest fixtures/qwen3-0.6b.json`");
    } else {
        println!("models   {}", models.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn other_users_cannot_look_in() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("langrad-private-{}", std::process::id()));
        let set = |mode| std::fs::Permissions::from_mode(mode);
        let mode = || home.metadata().unwrap().permissions().mode() & 0o777;
        keep_private(&home, true).unwrap();
        assert_eq!(mode(), 0o700);
        std::fs::set_permissions(&home, set(0o755)).unwrap();
        keep_private(&home, true).unwrap();
        assert_eq!(mode(), 0o755);
        keep_private(&home, false).unwrap();
        assert_eq!(mode(), 0o700);
        std::fs::remove_dir(&home).unwrap();
    }

    #[test]
    fn options_combine_as_documented() {
        let ok = |line: &str| Cli::try_parse_from(line.split(' ')).is_ok();
        assert!(ok("n train --corrections --out x --passes 2 --rank 8"));
        assert!(ok("n train --suite s --out x --seed 3"));
        assert!(!ok("n train --out x"));
        assert!(!ok("n train --suite s --corrections --out x"));
        assert!(ok("n correct --answer a --why b --family c --language d"));
        assert!(ok("n correct --answer-file f --why b"));
        assert!(!ok("n correct --why b"));
        assert!(!ok("n correct --answer a --answer-file f"));
        assert!(ok(
            "n night dev --suite s --idle-minutes 0 --on-battery --passes 1"
        ));
        assert!(ok("n ask hi --worker dev --max-tokens 5"));
        assert!(ok("n proof") && ok("n proof --json"));
        assert!(!ok("n ask hi --worker dev --model m"));
    }
}

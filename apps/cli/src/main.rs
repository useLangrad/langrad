use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use engine::{
    KvCache, Model, Sampler, SamplerConfig, Tokenizer,
    store::{Manifest, Store},
};
use serde_json::json;
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, ExitCode},
    time::Instant,
};

#[derive(Parser)]
#[command(name = "nightshift", version, about = "AI workers you own")]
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
    /// Manage local models
    Models {
        #[command(subcommand)]
        command: Models,
    },
    /// Ask a local model one question. Never uses the network.
    Ask {
        prompt: String,
        #[arg(long, default_value = "qwen3-0.6b")]
        model: String,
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
    },
}

#[derive(Subcommand)]
enum Models {
    /// Install a model, checking every file against its pinned digest
    Import {
        #[arg(long)]
        manifest: PathBuf,
        /// Read the files from this folder instead of downloading them
        #[arg(long)]
        from: Option<PathBuf>,
    },
    List,
    /// Re-check an installed model against its digests
    Verify {
        name: String,
    },
}

fn home() -> Result<PathBuf> {
    if let Some(h) = std::env::var_os("NIGHTSHIFT_HOME") {
        return Ok(h.into());
    }
    Ok(std::env::home_dir()
        .context("no home folder found; set NIGHTSHIFT_HOME")?
        .join(".nightshift"))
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
                eprintln!("error: {e:#}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let store = Store::new(&home()?);
    match cli.command {
        Cmd::Doctor => doctor(&store, cli.json),
        Cmd::Models { command } => match command {
            Models::Import { manifest, from } => {
                let m = Manifest::read(&manifest)?;
                let dir = store.import(&m, |f| -> Result<Box<dyn Read>> {
                    if let Some(from) = &from {
                        let p = from.join(&f.path);
                        let file = std::fs::File::open(&p)
                            .with_context(|| format!("opening {}", p.display()))?;
                        return Ok(Box::new(file));
                    }
                    ensure!(
                        m.source.starts_with("https://"),
                        "model source must use https"
                    );
                    eprintln!("downloading {} ({} MB)", f.path, f.size / 1_000_000);
                    let url = format!("{}/{}/{}", m.source, m.revision, f.path);
                    let body = ureq::get(&url)
                        .call()
                        .with_context(|| url.clone())?
                        .into_body();
                    Ok(Box::new(body.into_reader()))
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
        Cmd::Ask {
            prompt,
            model,
            max_tokens,
            context,
            temperature,
            seed,
        } => {
            let sampling = SamplerConfig {
                temperature,
                top_p: 0.8,
                top_k: 20,
                seed,
            };
            ask(
                &store, &prompt, &model, max_tokens, context, sampling, cli.json,
            )
        }
    }
}

fn ask(
    store: &Store,
    prompt: &str,
    name: &str,
    max_tokens: usize,
    context: usize,
    sampling: SamplerConfig,
    json: bool,
) -> Result<()> {
    let dir = store.path(name)?;
    let t0 = Instant::now();
    let tok = Tokenizer::load(&dir.join("tokenizer.json"))?;
    let model = Model::load(&dir)?;
    let load = t0.elapsed();

    let mut ids = tok.encode_template("<|im_start|>user\n")?;
    ids.extend(tok.encode(prompt)?);
    ids.extend(tok.encode_template("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")?);
    ensure!(
        ids.len() < context,
        "the question is {} tokens and the context holds {context}; raise --context",
        ids.len()
    );
    let stops: Vec<u32> = ["<|im_end|>", "<|endoftext|>"]
        .iter()
        .filter_map(|s| tok.special_id(s))
        .collect();

    let mut cache = KvCache::new(&model.config, context)?;
    let mut sampler = Sampler::new(sampling);
    let limit = max_tokens.min(context - ids.len());
    let t1 = Instant::now();
    let mut logits = model.forward(&ids, &mut cache)?;
    let first = t1.elapsed();

    let mut out = Vec::new();
    let mut pending = Vec::new();
    let mut finish = "length";
    let t2 = Instant::now();
    for i in 0..limit {
        let id = sampler.pick(&logits);
        if stops.contains(&id) {
            finish = "stop";
            break;
        }
        out.push(id);
        if !json {
            pending.extend_from_slice(tok.token_bytes(id));
            // Print whole characters only; keep a split one for the next token.
            let ready = match std::str::from_utf8(&pending) {
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                _ => pending.len(),
            };
            print!("{}", String::from_utf8_lossy(&pending[..ready]));
            std::io::stdout().flush()?;
            pending.drain(..ready);
        }
        if i + 1 < limit {
            logits = model.forward(&[id], &mut cache)?;
        }
    }
    let decode = t2.elapsed().as_secs_f64();
    let rate = out.len() as f64 / decode.max(1e-9);
    if json {
        println!(
            "{}",
            json!({
                "model": name, "text": tok.decode(&out), "finish": finish,
                "prompt_tokens": ids.len(), "output_tokens": out.len(),
                "load_ms": load.as_millis() as u64, "first_token_ms": first.as_millis() as u64,
                "tokens_per_second": rate,
            })
        );
    } else {
        println!("{}", String::from_utf8_lossy(&pending));
        eprintln!(
            "[{} tokens, first after {:.1}s, then {rate:.1}/s, on this computer]",
            out.len(),
            first.as_secs_f64()
        );
    }
    Ok(())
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
    let chip = text("sysctl", &["-n", "machdep.cpu.brand_string"]);
    let memory = text("sysctl", &["-n", "hw.memsize"]).and_then(|s| s.parse::<u64>().ok());
    let cargo = text("cargo", &["--version"]);
    let sandbox = std::path::Path::new("/usr/bin/sandbox-exec").exists();
    let models: Vec<String> = store.list()?.into_iter().map(|m| m.name).collect();
    if json {
        println!(
            "{}",
            json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "chip": chip,
                   "memory_bytes": memory, "cargo": cargo, "native_sandbox": sandbox,
                   "models": models, "ready": !models.is_empty()})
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
        if sandbox { "available" } else { "not found" }
    );
    if models.is_empty() {
        println!(
            "models   none; run `nightshift models import --manifest fixtures/qwen3-0.6b.json`"
        );
    } else {
        println!("models   {}", models.join(", "));
    }
    Ok(())
}

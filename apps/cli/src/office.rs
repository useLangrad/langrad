//! Writing, invoices, holdings and answers from documents. Nothing here uses
//! the network or sends anything; files are only written where asked.

use crate::open_chat;
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand, ValueEnum};
use engine::{
    chat::{Chat, Device},
    sample::SamplerConfig,
    store::Store,
};
use office::{Writer, finance, invoice, pdf, research, sheet, write};
use serde::Serialize;
use serde_json::json;
use std::{
    fs,
    io::{Read, Write as _},
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Args)]
pub struct Using {
    #[arg(long, default_value = "qwen3-1.7b")]
    model: String,
    /// auto, cpu or gpu
    #[arg(long, default_value = "auto")]
    device: Device,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Form {
    Email,
    Article,
    Post,
    Document,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Tone {
    Friendly,
    Neutral,
    Formal,
    Short,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Tongue {
    English,
    Bengali,
}

#[derive(Subcommand)]
pub enum Office {
    /// Draft a text. Names, numbers, dates and links are checked afterwards.
    /// It is shown or saved, never sent.
    Write {
        /// What the text should say
        wish: String,
        #[arg(long, default_value = "email")]
        form: Form,
        #[arg(long, default_value = "neutral")]
        tone: Tone,
        #[arg(long, default_value = "english")]
        language: Tongue,
        /// A name that must be kept as it is; repeat for more
        #[arg(long)]
        name: Vec<String>,
        /// A text from someone else, such as the email to answer
        #[arg(long)]
        about: Option<PathBuf>,
        /// Rewrite this draft instead of starting new
        #[arg(long, requires = "change")]
        draft: Option<PathBuf>,
        /// What to change in the draft
        #[arg(long, requires = "draft")]
        change: Option<String>,
        /// Save as .txt, .md or .html
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        using: Using,
    },
    /// Read an invoice (.pdf, .txt or .csv) and check that it adds up
    Invoice {
        file: PathBuf,
        /// Save as .xlsx
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Add up holdings from your own files, in one currency. Not advice.
    Holdings {
        /// CSV with name, quantity, price, currency, time and source
        positions: PathBuf,
        /// CSV with from, to, rate, time and source
        #[arg(long)]
        rates: PathBuf,
        /// Currency of the result
        #[arg(long)]
        currency: String,
        /// Hours after which a price or rate is too old to count
        #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(i64).range(1..=87_600))]
        hours: i64,
        /// Save as .xlsx or .csv
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Answer a question from documents only, with checked passages
    Research {
        question: String,
        /// .txt, .md, .html or .pdf
        #[arg(required = true)]
        documents: Vec<PathBuf>,
        /// Save the report as .md
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        using: Using,
    },
}

struct Words(Chat);

impl Writer for Words {
    fn write(&mut self, prompt: &str, stop: &AtomicBool) -> Result<String> {
        let sampling = SamplerConfig {
            temperature: 0.0,
            top_p: 0.8,
            top_k: 20,
            seed: 0,
        };
        let a = self.0.ask(prompt, 1024, sampling, |_| {
            if stop.load(Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        ensure!(
            a.finish != "length",
            "the text became too long and was cut off. Ask for something shorter"
        );
        Ok(a.text)
    }
}

const LARGEST: u64 = 20 << 20;

fn bytes(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut out = Vec::new();
    file.take(LARGEST + 1).read_to_end(&mut out)?;
    ensure!(
        out.len() as u64 <= LARGEST,
        "{} is larger than 20 MB",
        path.display()
    );
    Ok(out)
}

fn text(path: &Path) -> Result<String> {
    String::from_utf8(bytes(path)?).with_context(|| format!("{} is not UTF-8 text", path.display()))
}

fn ending(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Never over a file that is already there
fn save(path: &Path, content: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(path)
        .with_context(|| format!("{} is already there, or cannot be written", path.display()))?;
    f.write_all(content)?;
    Ok(())
}

/// Is the ending one we can write? Asked before any work is done.
fn wanted(out: Option<&PathBuf>, endings: &[&str]) -> Result<()> {
    if let Some(path) = out {
        ensure!(
            endings.contains(&&*ending(path)),
            "choose a file that ends with .{}",
            endings.join(" or .")
        );
        ensure!(!path.exists(), "{} is already there", path.display());
    }
    Ok(())
}

fn show(value: &impl Serialize, saved: Option<&PathBuf>) -> Result<()> {
    println!("{}", json!({"result": value, "saved": saved}));
    Ok(())
}

pub fn run(store: &Store, c: Office, as_json: bool) -> Result<()> {
    let stop = AtomicBool::new(false);
    let load = |u: &Using| open_chat(store, &u.model, u.device, 16_384, None).map(Words);
    let told = |out: &Option<PathBuf>| {
        if let Some(p) = out {
            println!("\nsaved in {}", p.display());
        }
    };
    match c {
        Office::Write {
            wish,
            form,
            tone,
            language,
            name,
            about,
            draft,
            change,
            out,
            using,
        } => {
            wanted(out.as_ref(), &["txt", "md", "html"])?;
            let request = write::Request {
                form: match form {
                    Form::Email => write::Form::Email,
                    Form::Article => write::Form::Article,
                    Form::Post => write::Form::Post,
                    Form::Document => write::Form::Document,
                },
                tone: match tone {
                    Tone::Friendly => write::Tone::Friendly,
                    Tone::Neutral => write::Tone::Neutral,
                    Tone::Formal => write::Tone::Formal,
                    Tone::Short => write::Tone::Short,
                },
                language: match language {
                    Tongue::English => write::Language::English,
                    Tongue::Bengali => write::Language::Bengali,
                },
                facts: write::extract(&wish, &name),
                wish,
                material: about.as_deref().map(text).transpose()?.unwrap_or_default(),
            };
            let old = draft.as_deref().map(text).transpose()?;
            let mut words = load(&using)?;
            let done = match (&old, &change) {
                (Some(old), Some(change)) => {
                    write::revise(&mut words, &request, old, change, &stop)?
                }
                _ => write::draft(&mut words, &request, &stop)?,
            };
            if let Some(path) = &out {
                let format = match &*ending(path) {
                    "md" => write::Format::Md,
                    "html" => write::Format::Html,
                    _ => write::Format::Txt,
                };
                save(path, write::export(&done.text, format).as_bytes())?;
            }
            if as_json {
                return show(&done, out.as_ref());
            }
            println!("{}", crate::chatting::clean(&done.text));
            for w in &done.warnings {
                println!("\nCheck this: {w}");
            }
            told(&out);
        }
        Office::Invoice { file, out } => {
            wanted(out.as_ref(), &["xlsx"])?;
            let read = match &*ending(&file) {
                "csv" => invoice::from_csv(&text(&file)?)?,
                "pdf" => {
                    let pages = pdf::read(&bytes(&file)?)?;
                    let all: Vec<String> = pages.into_iter().map(|p| p.text).collect();
                    invoice::from_text(&all.join("\n"))?
                }
                _ => invoice::from_text(&text(&file)?)?,
            };
            if let Some(path) = &out {
                save(path, &sheet::xlsx(&read.sheets()?)?)?;
            }
            if as_json {
                return show(&read, out.as_ref());
            }
            for s in read.sheets()? {
                println!("{}", sheet::csv(&s)?);
            }
            for i in &read.issues {
                println!("Look at this: {i}");
            }
            println!(
                "{}",
                if read.adds_up {
                    "Everything was read and adds up."
                } else {
                    "Not everything could be read or adds up. Compare it with the invoice."
                }
            );
            told(&out);
        }
        Office::Holdings {
            positions,
            rates,
            currency,
            hours,
            out,
        } => {
            wanted(out.as_ref(), &["xlsx", "csv"])?;
            let report = finance::calculate(
                &finance::positions(&text(&positions)?)?,
                &finance::rates(&text(&rates)?)?,
                &finance::Settings {
                    currency: currency.to_uppercase(),
                    fresh: hours * 3600,
                    scenario: None,
                },
                learn::now()?,
            )?;
            if let Some(path) = &out {
                if ending(path) == "csv" {
                    save(path, report.csv()?.as_bytes())?;
                } else {
                    save(path, &sheet::xlsx(&report.sheets()?)?)?;
                }
            }
            if as_json {
                return show(&report, out.as_ref());
            }
            println!("{}", report.csv()?);
            told(&out);
        }
        Office::Research {
            question,
            documents,
            out,
            using,
        } => {
            wanted(out.as_ref(), &["md"])?;
            let sources: Vec<_> = documents.into_iter().map(research::Source::File).collect();
            let library = research::collect(&sources, learn::now()?)?;
            let answer = research::answer(&mut load(&using)?, &library, &question, &stop)?;
            if let Some(path) = &out {
                save(path, answer.markdown().as_bytes())?;
            }
            if as_json {
                return show(&answer, out.as_ref());
            }
            println!("{}", crate::chatting::clean(&answer.markdown()));
            told(&out);
        }
    }
    Ok(())
}

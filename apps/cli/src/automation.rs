//! Commands for workflows that run on a schedule or by hand on this computer.

use crate::mind::{Mind, Question, STEADY};
use anyhow::{Context, Result, ensure};
use automate::{Ask, Automations, Deliver, Failure, Outgoing, Proposal, Trigger, Workflow};
use clap::Subcommand;
use engine::chat::Device;
use serde_json::{Value, json};
use std::{
    cell::OnceCell,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::channel,
    time::{Duration, Instant},
};

#[derive(Subcommand)]
pub enum Auto {
    /// Save a workflow from a JSON file. It starts paused: look at it with
    /// `try`, then `resume` it.
    Add { file: PathBuf },
    /// Show the workflows and when they start next
    List,
    /// Show what a workflow would do, without doing it
    Try {
        id: i64,
        /// JSON with the fields that the workflow uses
        #[arg(long, default_value = "{}")]
        input: String,
    },
    /// Start a workflow now
    Start {
        id: i64,
        #[arg(long, default_value = "{}")]
        input: String,
    },
    /// Pause one workflow, or all of them
    Pause {
        #[arg(required_unless_present = "all")]
        id: Option<i64>,
        #[arg(long, conflicts_with = "id")]
        all: bool,
    },
    /// Let a paused workflow run again
    Resume { id: i64 },
    /// Remove a workflow with its history. Files it wrote stay.
    Remove { id: i64 },
    /// What happened to a workflow, newest first
    Log { id: i64 },
    /// What waits for your approval, with its whole content
    Proposals,
    /// Approve exactly what `proposals` showed, with the code from there
    Approve { id: i64, code: String },
    /// Do not do it. Also takes back an approval, as long as nothing was done.
    Reject { id: i64 },
    /// Show the secret for the program that may start this workflow
    Secret {
        id: i64,
        /// Make a new one; the old one stops working at once
        #[arg(long)]
        new: bool,
    },
    /// Do what is due, again and again, until Ctrl-C
    Run {
        /// Only once
        #[arg(long)]
        once: bool,
        /// Also take signed messages from programs on this computer, on this port
        #[arg(long, value_name = "PORT", conflicts_with = "once")]
        listen: Option<u16>,
        /// auto, cpu or gpu
        #[arg(long, default_value = "auto")]
        device: Device,
    },
}

struct Workers<'a> {
    home: &'a Path,
    device: Device,
    /// Loaded only when a workflow asks something
    mind: OnceCell<Mind>,
}

impl Ask for Workers<'_> {
    fn ask(&self, w: &str, version: Option<i64>, question: &str, seconds: i64) -> Result<String> {
        let mind = self.mind.get_or_init(|| Mind::new(self.home, self.device));
        let (which, _) = mind.worker(w, version)?;
        let end = Instant::now() + Duration::from_secs(seconds.max(0) as u64);
        let q = Question {
            about: "",
            turns: &[],
            question,
            max_tokens: 1024,
            sampling: STEADY,
        };
        let a = mind.answer(&which, &q, &|| Instant::now() > end, &mut |_| {})?;
        let a = a.context("there was no time left")?;
        ensure!(a.finish != "cancelled", "the time for this step ran out");
        Ok(a.text)
    }
}

struct Files;

impl Deliver for Files {
    fn deliver(&self, _: &str, what: &Outgoing) -> Result<String, Failure> {
        let not = |e: String| Failure::NotSent(e);
        match what {
            Outgoing::Message { .. } => Err(not("sending messages is not set up yet".into())),
            Outgoing::File { path, text } => {
                let mut f = File::create_new(path).map_err(|e| not(format!("{path}: {e}")))?;
                f.write_all(text.as_bytes())
                    .and_then(|()| f.sync_all())
                    .map_err(|e| Failure::Unknown(format!("{path} may be incomplete: {e}")))?;
                Ok(format!("wrote {path}"))
            }
        }
    }
}

fn code(p: &Proposal) -> &str {
    &p.digest[..16]
}

fn show(p: &Proposal) -> String {
    let what = match &p.content {
        Outgoing::Message {
            connector,
            to,
            text,
            ..
        } => format!("send by {connector} to {to}:\n{text}"),
        Outgoing::File { path, text } => format!("write the file {path}:\n{text}"),
    };
    format!(
        "{}: \"{}\" wants to {}\n\nlangrad automate approve {} {}\n",
        p.id,
        crate::chatting::clean(&p.workflow_name),
        crate::chatting::clean(&what),
        p.id,
        code(p)
    )
}

fn seconds() -> i64 {
    learn::now().unwrap_or(0)
}

fn round(a: &mut Automations, ask: &Workers, as_json: bool) -> Result<()> {
    let tell = |v: Value, text: String| {
        if as_json {
            println!("{v}");
        } else {
            println!("{text}");
        }
    };
    a.plan(learn::now()?)?;
    while let Some(r) = a.run_next(&seconds, ask)? {
        let text = format!(
            "workflow {} run {}: {} {}",
            r.workflow, r.id, r.state, r.problem
        );
        tell(json!({"run": r}), text);
    }
    while let Some(p) = a.deliver_next(&seconds, &Files)? {
        let text = format!("proposal {}: {} {}", p.id, p.state, p.result);
        tell(json!({"proposal": p}), text);
    }
    Ok(())
}

pub fn run(home: &Path, c: Auto, as_json: bool) -> Result<()> {
    let mut a = Automations::open(home)?;
    let now = learn::now()?;
    let say = |v: Value, text: String| {
        if as_json {
            println!("{v}");
        } else {
            println!("{text}");
        }
        Ok(())
    };
    match c {
        Auto::Add { file } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let w: Workflow = serde_json::from_str(&text)
                .with_context(|| format!("{} is not a workflow", file.display()))?;
            let id = a.add(&w, now)?;
            a.pause(id, now)?;
            say(
                json!({"workflow": id, "paused": true}),
                format!(
                    "saved as {id}, paused. See what it would do: langrad automate try {id}\n\
                     Then: langrad automate resume {id}"
                ),
            )
        }
        Auto::List => {
            let all = a.list()?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
                return Ok(());
            }
            for s in all {
                let next = match (s.paused, a.next(s.id, now)?) {
                    (true, _) => "paused".into(),
                    (_, Some(o)) => format!("next {}", o.name),
                    _ if s.workflow.trigger == Trigger::Webhook => "starts by a message".into(),
                    _ => "starts by hand".into(),
                };
                println!(
                    "{}\t{}\t{next}",
                    s.id,
                    crate::chatting::clean(&s.workflow.name)
                );
            }
            Ok(())
        }
        Auto::Try { id, input } => {
            let input: Value = serde_json::from_str(&input).context("--input is not JSON")?;
            let steps = a.dry_run(&a.get(id)?.workflow, &input)?;
            if as_json {
                println!("{}", json!({"steps": steps}));
                return Ok(());
            }
            let Some(steps) = steps else {
                println!("It would do nothing, because a condition is not met.");
                return Ok(());
            };
            for s in steps {
                println!(
                    "{}{}{}",
                    serde_json::to_string(&s.action)?,
                    if s.needs_approval {
                        "\n  waits for your approval"
                    } else {
                        ""
                    },
                    s.problem
                        .map_or(String::new(), |p| format!("\n  would fail: {p}"))
                );
            }
            Ok(())
        }
        Auto::Start { id, input } => {
            let input: Value = serde_json::from_str(&input).context("--input is not JSON")?;
            let mut key = [0; 8];
            getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
            let run = a.start(
                id,
                &format!("{:016x}", u64::from_le_bytes(key)),
                &input,
                now,
            )?;
            say(
                json!({"run": run}),
                format!("run {run} waits. `langrad automate run` does it."),
            )
        }
        Auto::Pause { id, .. } => {
            match id {
                Some(id) => a.pause(id, now)?,
                None => a.pause_all(now)?,
            }
            say(json!({"paused": id}), "paused".into())
        }
        Auto::Resume { id } => {
            a.resume(id, now)?;
            say(
                json!({"resumed": id}),
                format!("{id} runs again while `langrad automate run` is open"),
            )
        }
        Auto::Remove { id } => {
            a.remove(id)?;
            say(json!({"removed": id}), format!("removed {id}"))
        }
        Auto::Log { id } => {
            let lines = a.log(id, 100)?;
            if as_json {
                println!("{}", serde_json::to_string(&lines)?);
                return Ok(());
            }
            for l in lines {
                println!(
                    "{}\t{}",
                    office::date::shown(l.time),
                    crate::chatting::clean(&l.text)
                );
            }
            Ok(())
        }
        Auto::Proposals => {
            let all = a.proposals(true, 100)?;
            if as_json {
                println!("{}", serde_json::to_string(&all)?);
            } else if all.is_empty() {
                println!("nothing waits for you");
            } else {
                all.iter().for_each(|p| println!("{}", show(p)));
            }
            Ok(())
        }
        Auto::Approve { id, code: given } => {
            let p = a.proposal(id)?;
            ensure!(
                given == code(&p),
                "this is not the code for proposal {id}; look at it again with `langrad automate proposals`"
            );
            a.approve(id, &p.digest, now)?;
            say(
                json!({"approved": id}),
                format!("approved {id}. `langrad automate run` does it."),
            )
        }
        Auto::Reject { id } => {
            a.reject(id, now)?;
            say(json!({"rejected": id}), format!("rejected {id}"))
        }
        Auto::Secret { id, new } => {
            ensure!(
                a.get(id)?.workflow.trigger == Trigger::Webhook,
                "this workflow is not started by messages"
            );
            let secret = if new {
                a.new_webhook_secret(id, now)?
            } else {
                a.webhook_secret(id)?
            };
            say(json!({"workflow": id, "secret": secret}), secret.clone())
        }
        Auto::Run {
            once,
            listen,
            device,
        } => {
            let (woken, wakes) = channel();
            if let Some(port) = listen {
                let at = crate::listen::start(home, port, woken.clone())?;
                eprintln!("taking messages at http://{at}/workflows/NUMBER");
            }
            let ask = Workers {
                home,
                device,
                mind: OnceCell::new(),
            };
            loop {
                round(&mut a, &ask, as_json)?;
                if once {
                    return Ok(());
                }
                // `woken` lives on, so this only ends early for a message.
                let _ = wakes.recv_timeout(Duration::from_secs(20));
            }
        }
    }
}

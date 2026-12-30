//! Teams of workers in the window. The work itself is `langrad team`, in a
//! process of its own, so that a crash or a stop there leaves the window open.

use super::{App, Lines, Loaded, view};
use anyhow::{Context, Result, bail, ensure};
use code::{change::Changes, project::plain};
use engine::Device;
use learn::now;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{atomic::Ordering, mpsc},
    time::Duration,
};
use teams::{plan, store::Store};

/// Everything the page shows of a run.
fn whole(home: &Path, id: &str) -> Result<Value> {
    let runs = Store::open(home)?;
    let mut approvals = Vec::new();
    for a in runs.approvals(id)? {
        let action = plan::action(&a.action).context("an unknown action waits for a yes")?;
        let mut shown = serde_json::to_value(&a)?;
        shown["code"] = json!(policy::approval(action, &a.subject));
        approvals.push(shown);
    }
    // A change that cannot be read must not hide the run.
    let all = Changes::open(home)?.list().unwrap_or_default();
    let change = all
        .iter()
        .find(|c| c.steps.iter().any(|s| s["team_run"] == json!(id)))
        .map(view);
    Ok(
        json!({"run": runs.run(id)?, "steps": runs.steps(id)?, "used": runs.used(id)?,
              "approvals": approvals, "change": change}),
    )
}

/// `None` if the command is not one of a team.
pub fn command(home: &Path, name: &str, v: &Value) -> Result<Option<Value>> {
    let text = |k: &str| v[k].as_str().with_context(|| format!("{k} is missing"));
    Ok(Some(match name {
        "team-runs" => json!(Store::open(home)?.runs(20)?),
        "team-run" => whole(home, text("run")?)?,
        "team-stop" => {
            let (runs, id) = (Store::open(home)?, text("run")?);
            if v["end"] == json!(true) {
                runs.stop(id, now()?)?;
            } else {
                runs.pause(id, now()?)?;
            }
            json!({})
        }
        "team-approve" => {
            Store::open(home)?.approve(text("approval")?, text("code")?, now()?)?;
            json!({})
        }
        "team-deny" => {
            Store::open(home)?.deny(text("approval")?, now()?)?;
            json!({})
        }
        _ => return Ok(None),
    }))
}

/// The command line for a start. Each value stands behind `=`, so that none
/// can be taken for an option.
fn start(v: &Value) -> Result<Vec<String>> {
    let text = |k: &str| v[k].as_str().map(str::trim).filter(|t| !t.is_empty());
    let worker = text("worker").context("choose a worker or a model")?;
    let folder = text("workspace").unwrap_or_default();
    ensure!(Path::new(folder).is_absolute(), "{}", super::WHOLE_PATH);
    let with = v["with"].as_array().cloned().unwrap_or_default();
    let with: Vec<_> = with.iter().filter_map(Value::as_str).collect();
    for name in with.iter().copied().chain([worker]) {
        ensure!(!name.starts_with('-'), "there is no worker {name}");
    }
    let mut args = vec!["run".to_string(), format!("--workspace={folder}")];
    args.extend(with.iter().map(|w| format!("--with={w}")));
    for (key, option) in [
        ("goal", "goal"),
        ("research", "research"),
        ("security", "security"),
    ] {
        args.extend(text(key).map(|t| format!("--{option}={t}")));
    }
    if let Some(minutes) = v["minutes"].as_u64() {
        args.push(format!("--minutes={minutes}"));
    }
    match text("mode") {
        Some("team") => args.push("--team".into()),
        Some("alone") => args.push("--alone".into()),
        _ => {}
    }
    args.push(worker.into());
    Ok(args)
}

/// Ends the process if the work here ends early.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl App {
    /// `team-start` and `team-resume`: tells each step, then the result.
    pub(super) fn team(
        &self,
        loaded: &mut Loaded,
        name: &str,
        body: &str,
        lines: &mut Lines,
    ) -> Result<Value> {
        let v: Value = serde_json::from_str(body)?;
        let mut run = None;
        let mut args = match name {
            "team-resume" => {
                let id = v["run"].as_str().context("run is missing")?;
                // Also refuses what is not the name of a run.
                run = Some(Store::open(&self.home)?.run(id)?.id);
                vec!["resume".to_string(), id.to_string()]
            }
            _ => start(&v)?,
        };
        let device = match self.device {
            Device::Auto => "auto",
            Device::Cpu => "cpu",
            Device::Gpu => "gpu",
        };
        args.push(format!("--device={device}"));
        // The team loads the model itself; two may not fit in memory.
        *loaded = None;
        if let Some(id) = &run {
            let _ = lines.send(&json!({ "run": id }));
        }
        let mut child = Running(
            Command::new(std::env::current_exe()?)
                .args(["--json", "team"])
                .args(&args)
                .env("LANGRAD_HOME", &self.home)
                .env(crate::team::UNTIL_CLOSED, "1")
                // Closed when this program ends, and the team ends with it.
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context("starting the team")?,
        );
        let (tell, told) = mpsc::channel();
        let steps = child.0.stderr.take().context("no messages of the team")?;
        std::thread::spawn(move || {
            for line in BufReader::new(steps).lines().map_while(Result::ok) {
                if tell.send(line).is_err() {
                    return;
                }
            }
        });
        let mut out = child.0.stdout.take().context("no result of the team")?;
        let result = std::thread::spawn(move || {
            let mut all = String::new();
            out.read_to_string(&mut all).map(|_| all)
        });
        let (mut last, mut stopping) = (String::new(), false);
        loop {
            match told.recv_timeout(Duration::from_millis(300)) {
                Ok(line) => {
                    let news = match line.strip_prefix("run ") {
                        Some(id) if run.is_none() => {
                            run = Some(id.to_string());
                            json!({ "run": id })
                        }
                        _ if line.starts_with('{') => json!({}),
                        _ => json!({ "step": plain(&line) }),
                    };
                    // The page was closed: nobody could see or stop the rest.
                    if lines.send(&news).is_err() {
                        self.stop.store(true, Ordering::Relaxed);
                    }
                    // How the program tells why it ended
                    let why = serde_json::from_str::<Value>(&line).ok();
                    last = match why.as_ref().and_then(|v| v["error"].as_str()) {
                        Some(why) => why.to_string(),
                        None => line,
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if self.stop.load(Ordering::Relaxed) && !stopping {
                stopping = true;
                match &run {
                    Some(id) => Store::open(&self.home)?.pause(id, now()?)?,
                    // One worker alone has no run that could be continued.
                    None => return Ok(json!({"done": true, "result": "ended"})),
                }
            }
        }
        child.0.wait()?;
        let all = result
            .join()
            .map_err(|_| anyhow::anyhow!("the result of the team was lost"))??;
        let Some(end) = all.lines().rev().find_map(|l| {
            serde_json::from_str::<Value>(l)
                .ok()
                .filter(|v| v["result"].is_string())
        }) else {
            bail!("{last}");
        };
        Ok(json!({"done": true, "result": end["result"], "why": end["why"], "run": run}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_page_sends_cannot_become_an_option() {
        const P: &str = if cfg!(windows) { "C:/p" } else { "/p" };
        let good = json!({"worker": "ann", "with": ["bob"], "research": null, "security": "eve",
            "workspace": P, "goal": "--team", "mode": "auto", "minutes": 5});
        assert_eq!(
            start(&good).unwrap(),
            [
                "run",
                &format!("--workspace={P}"),
                "--with=bob",
                "--goal=--team",
                "--security=eve",
                "--minutes=5",
                "ann"
            ]
        );
        let but = |k: &str, new: Value| {
            let mut v = good.clone();
            v[k] = new;
            start(&v)
        };
        assert!(but("worker", json!("--json")).is_err());
        assert!(but("worker", json!("")).is_err());
        assert!(but("with", json!(["-x"])).is_err());
        assert!(but("workspace", json!("p")).is_err());
        assert!(
            but("mode", json!("team"))
                .unwrap()
                .contains(&"--team".into())
        );
    }

    #[test]
    fn a_run_can_be_seen_paused_and_ended_but_only_by_its_name() {
        let home = std::env::temp_dir().join(format!("langrad-crew-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let ask = |name: &str, v: Value| command(&home, name, &v);
        assert_eq!(ask("team-runs", json!({})).unwrap(), Some(json!([])));
        let new = teams::store::NewRun {
            goal: "make the tests pass".into(),
            actor: "you".into(),
            workspace: "/p".into(),
            privacy: teams::store::Privacy::LocalOnly,
            allowed: teams::work::ALLOWED.to_vec(),
            budget: teams::Budget {
                seconds: 60,
                tokens: 1000,
                tool_calls: 10,
            },
            deadline: now().unwrap() + 60,
            at_once: 1,
        };
        let id = Store::open(&home)
            .unwrap()
            .start(&new, now().unwrap())
            .unwrap()
            .id;
        let run = json!({ "run": id });
        let seen = || ask("team-run", run.clone()).unwrap().unwrap();
        assert_eq!(seen()["run"]["goal"], "make the tests pass");
        assert_eq!(seen()["change"], Value::Null);
        ask("team-stop", run.clone()).unwrap();
        assert_eq!(seen()["run"]["paused"], true);
        ask("team-stop", json!({"run": id, "end": true})).unwrap();
        assert_eq!(seen()["run"]["state"], "cancelled");
        assert!(ask("team-run", json!({"run": "x"})).is_err());
        assert!(ask("team-approve", json!({"approval": "x", "code": "y"})).is_err());
        assert!(ask("team-deny", json!({"approval": "x"})).is_err());
        assert_eq!(ask("team-else", json!({})).unwrap(), None);
        std::fs::remove_dir_all(&home).unwrap();
    }
}

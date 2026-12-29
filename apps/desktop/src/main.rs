//! Shows Langrad in a window of its own. The work is done by the `langrad`
//! program next to this one, which ends together with the window.

// Without this, Windows opens an empty console next to the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{Context, Result};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::Mutex,
};
use tauri::{RunEvent, WebviewUrl, WebviewWindowBuilder};

/// Start the engine and return its address. It ends when its input closes,
/// so it cannot stay behind, even if this program crashes.
fn start() -> Result<(Child, String)> {
    let program = std::env::current_exe()?.with_file_name(if cfg!(windows) {
        "langrad.exe"
    } else {
        "langrad"
    });
    let mut command = Command::new(&program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .args(["app", "--no-open", "--until-closed", "--port", "0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    let out = child.stdout.take().context("no output")?;
    let mut lines = BufReader::new(out).lines();
    let first = lines.next().context(
        "Langrad could not start. If you used `langrad stop`, allow work again with `langrad resume`",
    )??;
    let address = first
        .split_whitespace()
        .find(|w| w.starts_with("http://127.0.0.1:"))
        .context("no address")?
        .to_string();
    Ok((child, address))
}

fn main() -> Result<()> {
    let (child, address) = start()?;
    let own = address.split('#').next().unwrap_or_default().to_string();
    let child = Mutex::new(Some(child));
    let app = tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(address.parse()?))
                .title("Langrad")
                .inner_size(1180.0, 780.0)
                .min_inner_size(420.0, 480.0)
                // Nothing but Langrad's own page may ever load here.
                .on_navigation(move |url| url.as_str().starts_with(&own))
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(move |_, event| {
        if let RunEvent::Exit = event
            && let Some(mut child) = child.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            // Closing its input asks it to end, and to clean up first.
            drop(child.stdin.take());
            let _ = child.wait();
        }
    });
    Ok(())
}

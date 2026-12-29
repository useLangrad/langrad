//! Shows Langrad in a window of its own and in the menu bar. The work is done
//! by the `langrad` program next to this one, which ends together with it.

// Without this, Windows opens an empty console next to the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod engine;
mod notice;
mod place;
mod window;

use anyhow::Result;
use std::{process::ExitCode, time::Duration};
use update::{
    Updater,
    launch::{self, Launch, Patience},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs() as i64)
}

fn run(options: &[String]) -> Result<()> {
    launch::program();
    let home = std::path::absolute(update::home()?)?;
    let has = |option: &str| options.iter().any(|o| o == option);
    let updater = Updater::new(&home, VERSION).ok();
    let lock = if has(launch::STARTED) {
        launch::window_lock(&home, Duration::from_secs(10))?
    } else {
        match launch::launch(&home, updater.as_ref(), options, &Patience::default(), now)? {
            Launch::Here(lock) => Some(lock),
            Launch::Elsewhere => None,
        }
    };
    let Some(lock) = lock else {
        return Ok(());
    };
    window::run(home, updater, has(launch::HIDDEN))?;
    drop(lock);
    Ok(())
}

fn main() -> ExitCode {
    let options: Vec<String> = std::env::args().skip(1).collect();
    if options.iter().any(|o| o == "--version") {
        println!("langrad-window {VERSION}");
        return ExitCode::SUCCESS;
    }
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            let _ = notice::notify(&format!("Langrad could not start: {e:#}"));
            ExitCode::FAILURE
        }
    }
}

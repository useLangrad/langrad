//! Stops everything Langrad is doing, and keeps it stopped until resumed.

use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn flag(home: &Path) -> PathBuf {
    home.join("stopped")
}

/// Every working program shares this lock, so it is free once all have ended.
fn lock(home: &Path) -> Result<File> {
    fs::create_dir_all(home)?;
    Ok(File::create(home.join("working.lock"))?)
}

/// Call before starting any work. Ends this program when a stop is asked for.
pub fn watch(home: &Path) -> Result<()> {
    let working = lock(home)?;
    // Taken before looking, so a stop asked for right now is never missed.
    working.lock_shared()?;
    let flag = flag(home);
    ensure!(
        !flag.exists(),
        "everything is stopped. To allow work again: langrad resume"
    );
    std::thread::spawn(move || {
        let _working = working;
        while !flag.exists() {
            std::thread::sleep(Duration::from_millis(200));
        }
        sandbox::stop_all();
        connect::stop_all();
        code::project::remove_copies();
        eprintln!("\nstopped by `langrad stop`");
        std::process::exit(130);
    });
    Ok(())
}

pub fn stop(home: &Path, as_json: bool) -> Result<()> {
    let working = lock(home)?;
    File::create(flag(home))?;
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match working.try_lock() {
            Ok(()) => break,
            Err(TryLockError::Error(e)) => return Err(e.into()),
            Err(TryLockError::WouldBlock) => ensure!(
                Instant::now() < end,
                "new work is refused, but something is still running after 10 seconds; close it by hand"
            ),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if as_json {
        println!("{}", json!({"stopped": true}));
    } else {
        println!("everything is stopped, and nothing new will start");
        println!("to allow work again: langrad resume");
    }
    Ok(())
}

pub fn resume(home: &Path, as_json: bool) -> Result<()> {
    let flag = flag(home);
    if flag.exists() {
        fs::remove_file(flag)?;
    }
    if as_json {
        println!("{}", json!({"stopped": false}));
    } else {
        println!("work is allowed again; training continues from its last checkpoint");
    }
    Ok(())
}

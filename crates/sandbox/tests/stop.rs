//! In its own program, because a stop holds for the rest of the program.
#![cfg(target_os = "macos")]

use sandbox::{Job, run, stop_all};
use std::{fs, path::Path, time::Duration};

#[test]
fn a_stop_ends_running_programs_and_refuses_new_ones() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("langrad-stop-{}", std::process::id()));
    fs::create_dir_all(root.join("work")).unwrap();
    let work = root.join("work");
    let log = root.join("log");
    let go = || {
        run(&Job {
            work: &work,
            folder: &work,
            readable: &[],
            program: Path::new("/bin/sh"),
            // The child of the shell must end too.
            args: &["-c", "(sleep 3; touch late) & touch started; wait"],
            env: &[],
            may_fork: true,
            log: &log,
            limit: Duration::from_secs(20),
            stop: &|| false,
            file_megabytes: 1,
        })
    };
    let result = std::thread::scope(|s| {
        let job = s.spawn(go);
        for _ in 0..500 {
            if work.join("started").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(work.join("started").exists());
        stop_all();
        job.join().unwrap()
    });
    assert!(!matches!(result, Ok(Some((true, _)))));
    assert!(go().is_err());
    std::thread::sleep(Duration::from_millis(3500));
    assert!(!work.join("late").exists());
    fs::remove_dir_all(&root).unwrap();
}

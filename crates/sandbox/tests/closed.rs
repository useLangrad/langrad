//! What a hostile program in the sandbox cannot do.
#![cfg(target_os = "macos")]

use sandbox::{Job, run};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap();
        let root = root.join(format!("langrad-closed-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("work")).unwrap();
        Self(root)
    }
    fn sh(&self, script: &str) -> Option<(bool, String)> {
        let work = self.0.join("work");
        run(&Job {
            work: &work,
            folder: &work,
            readable: &[],
            program: Path::new("/bin/sh"),
            args: &["-c", script],
            env: &[],
            may_fork: true,
            log: &self.0.join("log"),
            limit: Duration::from_secs(20),
            stop: &|| false,
            file_megabytes: 100,
        })
        .unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn it_cannot_have_the_system_start_a_program_outside() {
    let f = Folder::new("open");
    let (inner, sign) = (f.0.join("work/A.app/Contents"), f.0.join("escaped"));
    fs::create_dir_all(inner.join("MacOS")).unwrap();
    let info = format!(
        "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
         <key>CFBundleExecutable</key><string>run</string>\
         <key>CFBundleIdentifier</key><string>test.langrad.closed{}</string>\
         <key>CFBundlePackageType</key><string>APPL</string>\
         <key>LSUIElement</key><true/></dict></plist>",
        std::process::id()
    );
    fs::write(inner.join("Info.plist"), info).unwrap();
    let program = inner.join("MacOS/run");
    fs::write(&program, format!("#!/bin/sh\ntouch '{}'\n", sign.display())).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let (opened, log) = f.sh("open -g A.app").unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert!(!opened && !sign.exists(), "{log}");
}

#[test]
fn it_cannot_end_other_programs_or_read_their_files() {
    let f = Folder::new("others");
    fs::write(f.0.join("private"), "x").unwrap();
    let mut other = Command::new("/bin/sleep").arg("20").spawn().unwrap();
    let script = format!("kill -KILL {}; cat ../private", other.id());
    let (read, log) = f.sh(&script).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let ended = other.try_wait().unwrap().is_some();
    let _ = other.kill();
    other.wait().unwrap();
    assert!(!ended && !read, "{log}");
}

#[test]
fn a_program_that_left_its_group_is_ended_too() {
    let f = Folder::new("stray");
    let script = "/usr/bin/perl -MPOSIX -e 'if (!fork) { setsid(); if (!fork) { \
                  open(F, \">started\"); close F; sleep 3; open(F, \">late\"); } exit } wait; \
                  select(undef, undef, undef, 0.05) until -e \"started\"'";
    let (ok, log) = f.sh(script).unwrap();
    assert!(ok && f.0.join("work/started").exists(), "{log}");
    std::thread::sleep(Duration::from_millis(4000));
    assert!(!f.0.join("work/late").exists());
}

#[test]
fn endless_output_ends_it() {
    let f = Folder::new("output");
    assert!(f.sh("head -c 70000000 /dev/zero").is_none());
}

#[test]
fn processes_are_left_for_other_programs() {
    let f = Folder::new("many");
    let own = Command::new("/bin/sh").args(["-c", "ulimit -u"]).output();
    let own = String::from_utf8(own.unwrap().stdout).unwrap();
    if let Ok(own) = own.trim().parse::<u32>() {
        let inside: u32 = f.sh("ulimit -u").unwrap().1.trim().parse().unwrap();
        assert_eq!(inside, own * 3 / 4);
    }
}

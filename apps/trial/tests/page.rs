//! Runs the tests of the page's scripts, if node is installed.

use std::{path::Path, process::Command};

#[test]
fn the_scripts_of_the_page_pass_their_tests() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: node is not installed");
        return;
    }
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let done = Command::new("node")
        .arg("--test")
        .args(["store.test.mjs", "session.test.mjs", "smoke.test.mjs"].map(|f| tests.join(f)))
        .output()
        .expect("node starts");
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stdout)
    );
}

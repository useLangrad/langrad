//! The checks and packing steps of this repository.

mod cargo;
mod checks;
mod coverage;
mod parts;
mod release;
mod report;
mod ui;
mod workflows;

use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: cargo run -p xtask -- COMMAND

checks
  doctor                       is this computer ready to build and test
  test-local-learning [--with-model] [--with-gpu]
  test-journeys [--with-model] [--with-gpu]
  test-economics
  check-coverage FOLDER [PLAN] compare a list of features with the code
  licences                     every library has a licence we allow
  release-check [--all]        what is missing before a release

building
  ui ...                       the pages for browsers
  sbom FILE                    every library, as CycloneDX
  package PLATFORM PROGRAMS FOLDER
                               PLATFORM is like linux-x86_64; PROGRAMS holds the built programs
  sign FOLDER KEY_FILE         sign what is in FOLDER and write the install scripts";

/// The folder of this repository.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask is inside the repository")
        .to_path_buf()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        bail!("{USAGE}");
    };
    if command == "ui" {
        return ui::run(rest);
    }
    let root = root();
    let (flags, words): (Vec<&str>, Vec<&str>) = rest
        .iter()
        .map(String::as_str)
        .partition(|a| a.starts_with("--"));
    match (command.as_str(), &words[..], &flags[..]) {
        ("doctor", [], []) => checks::doctor(&root),
        ("test-local-learning", [], f) => checks::learning(&root, checks::Extra::new(f)?),
        ("test-journeys", [], f) => checks::journeys(&root, checks::Extra::new(f)?),
        ("test-economics", [], []) => checks::economics(&root),
        ("check-coverage", [folder], []) => coverage::run(&root, folder.as_ref(), None),
        ("check-coverage", [folder, plan], []) => {
            coverage::run(&root, folder.as_ref(), Some(plan.as_ref()))
        }
        ("licences", [], []) => checks::licences(&root),
        ("release-check", [], []) => checks::release(&root, false),
        ("release-check", [], ["--all"]) => checks::release(&root, true),
        ("sbom", [file], []) => parts::write(&root, file.as_ref()),
        ("package", [platform, programs, out], []) => {
            release::package(&root, platform, programs.as_ref(), out.as_ref())
        }
        ("sign", [folder, key], []) => release::sign(&root, folder.as_ref(), key.as_ref()),
        _ => bail!("{USAGE}"),
    }
}

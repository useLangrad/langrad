//! Makes `release.json` and `release.sig` for a release folder whose `files/`
//! holds what will be installed.
//!
//! usage: cargo run -p update --example release -- FOLDER VERSION KEY_FILE CONTENTS_PAGE
//!
//! KEY_FILE is an Ed25519 private key in PKCS#8 DER form, as made by
//! `openssl genpkey -algorithm ed25519 -outform DER` (not Apple's openssl). Keep it
//! out of this repo.
//! CONTENTS_PAGE lists what is inside the program, like docs/rights.md.

use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, version, key, page] = &args[..] else {
        bail!("usage: release FOLDER VERSION KEY_FILE CONTENTS_PAGE");
    };
    let text = std::fs::read_to_string(page).with_context(|| format!("reading {page}"))?;
    let contents = update::make::contents(&text);
    ensure!(!contents.is_empty(), "{page} lists nothing");
    let platform = update::platform();
    let public = update::make::release(
        Path::new(folder),
        version,
        &platform,
        contents,
        Path::new(key),
    )?;
    let hex: String = public.iter().map(|b| format!("{b:02x}")).collect();
    println!("signed {version} for {platform}\npublic key {hex}");
    Ok(())
}

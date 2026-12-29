//! Packs and signs what the install scripts and the updater download. The
//! installers themselves are made by tools/installers.sh.
//!
//! `FOLDER/unsigned/PLATFORM/files` holds what will be installed, and
//! `FOLDER/downloads` the finished installers. `sign` makes in `FOLDER/release`:
//!
//! ```text
//! langrad-PLATFORM.tar.gz     release.json, release.sig and files/, see crates/update
//! langrad-PLATFORM.json/.sig  the same two files alone, to look for updates
//! install.sh, install.ps1     with the public key put in
//! langrad-files.txt           the digest of every file above and of the installers
//! langrad-files.txt.sshsig    its signature, which ssh-keygen can check
//! ```

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, GzBuilder};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256, Sha512};
use std::{fs, path::Path};

pub const PLATFORMS: [&str; 4] = [
    "macos-aarch64",
    "macos-x86_64",
    "linux-x86_64",
    "windows-x86_64",
];
const NAMESPACE: &str = "langrad-release";

/// Only 1.2.3. The install scripts cannot order anything else.
pub fn plain_version(v: &str) -> Result<()> {
    let numbers: Vec<_> = v.split('.').collect();
    let fine = numbers.len() == 3
        && numbers.iter().all(|n| {
            (1..=9).contains(&n.len())
                && n.bytes().all(|b| b.is_ascii_digit())
                && (n.len() == 1 || !n.starts_with('0'))
        });
    ensure!(fine, "a release needs a version such as 1.2.3, not {v}");
    Ok(())
}

fn string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    out.extend(bytes);
}

/// The public key as OpenSSH writes it, without the name of its kind.
fn public(pair: &Ed25519KeyPair) -> Vec<u8> {
    let mut out = Vec::new();
    string(&mut out, b"ssh-ed25519");
    string(&mut out, pair.public_key().as_ref());
    out
}

/// A signature that `ssh-keygen -Y verify` accepts, as described in
/// PROTOCOL.sshsig of OpenSSH. macOS, Windows and Linux come with that tool.
fn sshsig(pair: &Ed25519KeyPair, message: &[u8]) -> String {
    let mut signed = b"SSHSIG".to_vec();
    string(&mut signed, NAMESPACE.as_bytes());
    string(&mut signed, b"");
    string(&mut signed, b"sha512");
    string(&mut signed, &Sha512::digest(message));
    let mut signature = Vec::new();
    string(&mut signature, b"ssh-ed25519");
    string(&mut signature, pair.sign(&signed).as_ref());

    let mut out = b"SSHSIG".to_vec();
    out.extend(1u32.to_be_bytes());
    string(&mut out, &public(pair));
    string(&mut out, NAMESPACE.as_bytes());
    string(&mut out, b"");
    string(&mut out, b"sha512");
    string(&mut out, &signature);
    let text = STANDARD.encode(out);
    let lines: Vec<_> = text
        .as_bytes()
        .chunks(70)
        .map(|c| String::from_utf8_lossy(c))
        .collect();
    format!(
        "-----BEGIN SSH SIGNATURE-----\n{}\n-----END SSH SIGNATURE-----\n",
        lines.join("\n")
    )
}

/// The line of each script that gets the key.
const EMPTY_KEYS: [(&str, &str); 2] = [
    ("install.sh", "\nKEY=\"\"\n"),
    ("install.ps1", "\n$Key = \"\"\n"),
];

fn with_key(name: &str, script: &str, key: &str) -> Result<String> {
    let (_, line) = EMPTY_KEYS
        .into_iter()
        .find(|(n, _)| *n == name)
        .with_context(|| format!("{name} is not an install script"))?;
    // Git on Windows may have changed the line ends.
    let script = script.replace("\r\n", "\n");
    ensure!(
        script.matches(line).count() == 1,
        "{name} must have the line {} once",
        line.trim()
    );
    ensure!(
        key.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)),
        "this is not a public key"
    );
    Ok(script.replace(line, &line.replace("\"\"", &format!("\"{key}\""))))
}

/// The scripts in the repository have a place for the key, and no key.
pub fn scripts_are_clean(root: &Path) -> Result<String> {
    for (name, _) in EMPTY_KEYS {
        with_key(name, &fs::read_to_string(root.join(name))?, "")?;
    }
    Ok("a place for the key, and no key in it".into())
}

/// Only programs built with both can update themselves.
pub fn updater_is_set_up() -> Result<String> {
    let set = |name: &str| format!("build with {name}, see docs/releasing.md");
    let nowhere = std::env::temp_dir().join("langrad-no-such-folder");
    update::Updater::new(&nowhere, "0.0.0").with_context(|| set("LANGRAD_UPDATE_KEY"))?;
    let address = update::Updater::address().with_context(|| set("LANGRAD_UPDATE_URL"))?;
    Ok(address.into())
}

/// A tar.gz that is the same whenever its files are the same.
fn pack(out: &Path, entries: &[(String, Vec<u8>, u32)]) -> Result<()> {
    fs::write(out, packed(entries)?).with_context(|| format!("writing {}", out.display()))
}

fn packed(entries: &[(String, Vec<u8>, u32)]) -> Result<Vec<u8>> {
    let gz = GzBuilder::new()
        .mtime(0)
        .write(Vec::new(), Compression::best());
    let mut tar = tar::Builder::new(gz);
    for (name, data, mode) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_mode(*mode);
        h.set_mtime(0);
        h.set_uid(0);
        h.set_gid(0);
        h.set_size(data.len() as u64);
        tar.append_data(&mut h, name, &data[..])?;
    }
    Ok(tar.into_inner()?.finish()?)
}

/// Every file below `dir`, by name. Links are refused.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>, u32)>) -> Result<()> {
    let mut entries = fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e
            .file_name()
            .into_string()
            .ok()
            .context("a file name is not text")?;
        let path = format!("{prefix}{name}");
        let kind = e.file_type()?;
        if kind.is_dir() {
            walk(&e.path(), &format!("{path}/"), out)?;
        } else {
            ensure!(kind.is_file(), "{path} is not a normal file");
            out.push((path, fs::read(e.path())?, mode(&e.path())?));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mode(path: &Path) -> Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    let own = fs::metadata(path)?.permissions().mode();
    Ok(if own & 0o111 != 0 { 0o755 } else { 0o644 })
}

#[cfg(not(unix))]
fn mode(path: &Path) -> Result<u32> {
    Ok(if path.extension().is_some_and(|e| e == "exe") {
        0o755
    } else {
        0o644
    })
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::set_permissions(path, fs::Permissions::from_mode(mode))?)
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> Result<()> {
    Ok(())
}

/// The systems a program was built for, read from its first bytes, so that a
/// program cannot end up in the package of another system.
fn built_for(program: &[u8]) -> Vec<&'static str> {
    const ARM: &[u8] = b"\x01\0\0\x0c";
    const INTEL: &[u8] = b"\x01\0\0\x07";
    let at = |i: usize, n: usize| program.get(i..i + n).unwrap_or_default();
    let number = |b: &[u8]| b.try_into().map_or(0, u32::from_le_bytes) as usize;
    let mac = |chip: &[u8]| match chip {
        ARM => Some("macos-aarch64"),
        INTEL => Some("macos-x86_64"),
        _ => None,
    };
    // Several programs in one file, for both kinds of Mac.
    if at(0, 4) == b"\xca\xfe\xba\xbe" {
        let count = usize::from(at(7, 1).first().copied().unwrap_or(0));
        return (0..count.min(8))
            .filter_map(|i| mac(at(8 + i * 20, 4)))
            .collect();
    }
    if at(0, 4) == b"\xcf\xfa\xed\xfe" {
        let chip: Vec<u8> = at(4, 4).iter().rev().copied().collect();
        return mac(&chip).into_iter().collect();
    }
    if at(0, 6) == b"\x7fELF\x02\x01" && at(18, 2) == [62, 0] {
        return vec!["linux-x86_64"];
    }
    if at(0, 2) == b"MZ" && at(number(at(0x3c, 4)), 6) == b"PE\0\0\x64\x86" {
        return vec!["windows-x86_64"];
    }
    Vec::new()
}

/// Put built programs into the form of a release that is not signed yet. For a
/// Mac, `programs` holds Langrad.app, which has both kinds of program in it.
pub fn package(root: &Path, platform: &str, programs: &Path, out: &Path) -> Result<()> {
    ensure!(
        PLATFORMS.contains(&platform),
        "{platform} is not one of {}",
        PLATFORMS.join(", ")
    );
    let version = crate::parts::version(root)?;
    plain_version(&version)?;
    let mut files = Vec::new();
    let mut add = |name: &str| -> Result<()> {
        let data = fs::read(programs.join(name)).with_context(|| {
            format!(
                "{} is missing; build it first",
                programs.join(name).display()
            )
        })?;
        check_program(name, &data, platform)?;
        files.push((name.to_string(), data, 0o755));
        Ok(())
    };
    match platform.split('-').next() {
        Some("macos") => {
            walk(&programs.join("Langrad.app"), "Langrad.app/", &mut files)?;
            for name in ["langrad", "langrad-window"] {
                let path = format!("Langrad.app/Contents/MacOS/{name}");
                let (_, data, _) = files
                    .iter()
                    .find(|(n, ..)| *n == path)
                    .with_context(|| format!("{path} is missing"))?;
                check_program(name, data, platform)?;
            }
        }
        Some("windows") => {
            add("langrad.exe")?;
            add("langrad-window.exe")?;
        }
        _ => {
            add("langrad")?;
            add("langrad-window")?;
            let icon = fs::read(root.join("apps/desktop/icons/icon.png"))?;
            files.push(("icon.png".into(), icon, 0o644));
        }
    }
    files.push((
        "rights.md".into(),
        fs::read(root.join("docs/rights.md"))?,
        0o644,
    ));

    let dir = out.join("unsigned").join(platform);
    ensure!(
        !dir.exists(),
        "{} exists already; use a new folder",
        dir.display()
    );
    for (name, data, mode) in &files {
        let to = dir.join("files").join(name);
        fs::create_dir_all(to.parent().context("a file without a folder")?)?;
        fs::write(&to, data)?;
        set_mode(&to, *mode)?;
    }
    println!("packed {} files for {platform}", files.len());
    Ok(())
}

fn check_program(name: &str, data: &[u8], platform: &str) -> Result<()> {
    let found = built_for(data);
    ensure!(
        !found.is_empty(),
        "{name} is not a program for any system we release for"
    );
    ensure!(
        found.contains(&platform),
        "{name} was built for {}, not {platform}",
        found.join(" and ")
    );
    Ok(())
}

/// `release.json` and `release.sig` in the folder of one platform.
fn describe(root: &Path, dir: &Path, version: &str, platform: &str, key: &Path) -> Result<()> {
    let page = fs::read_to_string(root.join("docs/rights.md"))?;
    let parts = update::make::contents(&page);
    ensure!(!parts.is_empty(), "docs/rights.md lists nothing");
    update::make::release(dir, version, platform, parts, key)?;
    Ok(())
}

/// Would an installed Langrad accept this release? Only the platform of this
/// computer can be tried.
fn updater_accepts(dir: &Path) -> Result<()> {
    let home = std::env::temp_dir().join(format!("langrad-try-{}", std::process::id()));
    let try_it = || {
        let u = update::Updater::new(&home, "0.0.0")?;
        let offer = u
            .look(update::from_folder(dir))?
            .context("it is not newer than 0.0.0")?;
        u.install(update::from_folder(dir), &offer.approval, |_| Ok(()), 0)
    };
    let done = try_it();
    let _ = fs::remove_dir_all(&home);
    done.context("the updater inside Langrad refuses this release")?;
    Ok(())
}

pub fn sign(root: &Path, folder: &Path, key: &Path) -> Result<()> {
    let version = crate::parts::version(root)?;
    let own = update::platform();
    ensure!(
        folder.join("unsigned").join(&own).is_dir(),
        "nothing was built for {own}, so the updater could not try the release"
    );
    // Without the right key in the programs, nobody could update.
    updater_is_set_up()?;
    let platforms = sign_as(root, folder, key, &version)?;
    if let Err(e) = updater_accepts(&folder.join("unsigned").join(own)) {
        fs::remove_dir_all(folder.join("release"))?;
        return Err(e);
    }
    println!("signed {version} for {}", platforms.join(", "));
    Ok(())
}

/// Returns the platforms it found. The result appears only when it is complete.
fn sign_as(root: &Path, folder: &Path, key: &Path, version: &str) -> Result<Vec<String>> {
    plain_version(version)?;
    let folder = folder
        .canonicalize()
        .with_context(|| format!("{} is missing", folder.display()))?;
    let key = key
        .canonicalize()
        .with_context(|| format!("{} is missing", key.display()))?;
    ensure!(
        !key.starts_with(&folder),
        "the private key is inside the release folder; move it out first"
    );
    let pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&fs::read(&key)?).map_err(|e| {
        anyhow::anyhow!("the key file is not an Ed25519 key in PKCS#8 DER form: {e}")
    })?;
    let done = folder.join("release");
    ensure!(
        !done.exists(),
        "{} exists already; use a new folder",
        done.display()
    );
    let new = folder.join(".release-new");
    if new.exists() {
        fs::remove_dir_all(&new)?;
    }
    fs::create_dir(&new)?;

    let mut platforms = Vec::new();
    let unsigned = folder.join("unsigned");
    let mut entries = fs::read_dir(&unsigned)
        .with_context(|| format!("reading {}", unsigned.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e
            .file_name()
            .into_string()
            .ok()
            .context("a file name is not text")?;
        ensure!(
            PLATFORMS.contains(&name.as_str()),
            "{name} is not a platform we know"
        );
        // What is new, for the user to read before an update.
        let changes = folder.join("changes.txt");
        if changes.is_file() {
            fs::copy(changes, e.path().join("changes.txt"))?;
        }
        describe(root, &e.path(), version, &name, &key)?;
        let mut files = Vec::new();
        walk(&e.path(), "", &mut files)?;
        pack(&new.join(format!("langrad-{name}.tar.gz")), &files)?;
        fs::copy(
            e.path().join("release.json"),
            new.join(format!("langrad-{name}.json")),
        )?;
        fs::copy(
            e.path().join("release.sig"),
            new.join(format!("langrad-{name}.sig")),
        )?;
        platforms.push(name);
    }
    ensure!(
        !platforms.is_empty(),
        "{} has no platform in it",
        unsigned.display()
    );
    finish(root, &new, &folder.join("downloads"), &pair)?;
    fs::rename(&new, &done)?;
    Ok(platforms)
}

/// The install scripts, the digests and their signature. The finished
/// installers in `downloads` are only listed.
fn finish(root: &Path, dir: &Path, downloads: &Path, pair: &Ed25519KeyPair) -> Result<()> {
    let key = STANDARD.encode(public(pair));
    for (name, _) in EMPTY_KEYS {
        let script =
            fs::read_to_string(root.join(name)).with_context(|| format!("reading {name}"))?;
        fs::write(dir.join(name), with_key(name, &script, &key)?)?;
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    let own = files.len();
    if downloads.is_dir() {
        walk(downloads, "", &mut files)?;
    }
    let mut list = String::new();
    for (i, (name, data, _)) in files.iter().enumerate() {
        let plain = name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        ensure!(plain, "the file name {name:?} is not allowed");
        ensure!(
            i < own || !files[..own].iter().any(|(n, ..)| n == name),
            "{name} is among the installers and made here too"
        );
        list += &format!("{:x}  {name}\n", Sha256::digest(data));
    }
    fs::write(
        dir.join("langrad-files.txt.sshsig"),
        sshsig(pair, list.as_bytes()),
    )?;
    fs::write(dir.join("langrad-files.txt"), list)?;
    Ok(())
}

#[cfg(test)]
mod tests;

use super::*;
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{
    os::unix::fs::PermissionsExt,
    panic::{AssertUnwindSafe, catch_unwind},
};

/// A folder with a throwaway key, removed at the end.
struct Lab {
    dir: PathBuf,
    public: [u8; 32],
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn new_key(path: &Path) -> [u8; 32] {
    let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    fs::write(path, key.as_ref()).unwrap();
    let pair = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
    pair.public_key().as_ref().try_into().unwrap()
}

fn v(version: &str) -> Version {
    Version::parse(version).unwrap()
}

fn fine(_: &Path) -> Result<()> {
    Ok(())
}

impl Lab {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let public = new_key(&dir.join("key"));
        Self { dir, public }
    }

    fn updater(&self) -> Updater {
        Updater::with_key(&self.dir.join("root"), "0.1.0", self.public).unwrap()
    }

    fn release_for(&self, version: &str, platform: &str) -> PathBuf {
        let dir = self.dir.join(format!("release-{version}"));
        let bin = dir.join("files/App.app/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("run"), format!("program {version}")).unwrap();
        fs::set_permissions(bin.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(dir.join("files/notes.txt"), "notes").unwrap();
        let parts =
            make::contents("| Library | Version | Licence |\n|---|---|---|\n| a | 1 | MIT |");
        make::release(&dir, version, platform, parts, &self.dir.join("key")).unwrap();
        dir
    }

    fn release(&self, version: &str) -> PathBuf {
        self.release_for(version, &platform())
    }

    fn install(&self, version: &str) -> Result<Version> {
        self.updater()
            .install(from_folder(&self.release(version)), fine)
    }

    /// Change the manifest and sign it again with the right key.
    fn resign(&self, dir: &Path, change: impl FnOnce(&mut Manifest)) {
        let raw = fs::read(dir.join(MANIFEST)).unwrap();
        let mut m: Manifest = serde_json::from_slice(&raw).unwrap();
        change(&mut m);
        let raw = serde_json::to_vec(&m).unwrap();
        let key = fs::read(self.dir.join("key")).unwrap();
        let sig = Ed25519KeyPair::from_pkcs8(&key).unwrap().sign(&raw);
        fs::write(dir.join(MANIFEST), raw).unwrap();
        fs::write(dir.join(SIGNATURE), sig.as_ref()).unwrap();
    }

    /// What someone who starts the program through the link gets.
    fn runs(&self) -> String {
        fs::read_to_string(self.dir.join("root/current/App.app/bin/run")).unwrap()
    }

    /// `current` runs, and only these versions and no partial files are left.
    fn assert_clean(&self, current: &str, versions: &[&str]) {
        assert_eq!(self.runs(), format!("program {current}"));
        assert_eq!(self.updater().state().unwrap().unwrap().current, v(current));
        self.updater().verify(&v(current)).unwrap();
        assert_eq!(names(&self.dir.join("root/versions")), versions);
        assert_eq!(
            names(&self.dir.join("root")),
            [".lock", "current", "state.json", "versions"]
        );
    }

    /// The release is refused for this reason and 0.2.0 stays.
    fn assert_refused(&self, dir: &Path, reason: &str) {
        let started = |_: &Path| -> Result<()> { panic!("a refused release was started") };
        let e = self
            .updater()
            .install(from_folder(dir), started)
            .unwrap_err();
        assert!(format!("{e:#}").contains(reason), "{e:#}");
        self.assert_clean("0.2.0", &["0.2.0"]);
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    out.sort();
    out
}

#[test]
fn installs_and_keeps_only_the_previous_version() {
    let lab = Lab::new("install");
    assert_eq!(lab.install("0.2.0").unwrap(), v("0.2.0"));
    lab.assert_clean("0.2.0", &["0.2.0"]);
    let run = lab.dir.join("root/current/App.app/bin/run");
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o100;
    assert_ne!(mode(&run), 0);
    assert_eq!(mode(&lab.dir.join("root/current/notes.txt")), 0);

    lab.install("0.3.0").unwrap();
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);
    lab.install("0.10.0").unwrap();
    lab.updater().recover().unwrap();
    lab.assert_clean("0.10.0", &["0.10.0", "0.3.0"]);
}

#[test]
fn wrong_signatures_are_refused() {
    let lab = Lab::new("signature");
    lab.install("0.2.0").unwrap();
    let wrong = "signature is wrong";

    // One byte of the manifest changed, still the same JSON.
    let dir = lab.release("0.3.0");
    let mut raw = fs::read(dir.join(MANIFEST)).unwrap();
    raw.push(b'\n');
    fs::write(dir.join(MANIFEST), raw).unwrap();
    lab.assert_refused(&dir, wrong);

    // Damaged, cut, longer and empty signatures.
    let dir = lab.release("0.3.0");
    let sig = fs::read(dir.join(SIGNATURE)).unwrap();
    let mut flipped = sig.clone();
    flipped[10] ^= 1;
    for bad in [
        flipped,
        sig[..63].to_vec(),
        [&sig[..], b"x"].concat(),
        vec![],
    ] {
        fs::write(dir.join(SIGNATURE), bad).unwrap();
        lab.assert_refused(&dir, wrong);
    }
    fs::remove_file(dir.join(SIGNATURE)).unwrap();
    lab.assert_refused(&dir, "release.sig is missing");

    // Signed by someone else.
    let dir = lab.release("0.3.0");
    new_key(&lab.dir.join("other"));
    let other = lab.dir.join("other");
    make::release(&dir, "0.3.0", &platform(), vec![], &other).unwrap();
    lab.assert_refused(&dir, wrong);
}

#[test]
fn changed_files_are_refused() {
    let lab = Lab::new("files");
    lab.install("0.2.0").unwrap();
    let dir = lab.release("0.3.0");
    let notes = dir.join("files/notes.txt");
    for bad in ["Notes", "note", "notes and more", ""] {
        fs::write(&notes, bad).unwrap();
        lab.assert_refused(&dir, "notes.txt does not match");
    }
    fs::remove_file(&notes).unwrap();
    lab.assert_refused(&dir, "notes.txt is missing");
}

#[test]
fn other_platforms_and_bad_manifests_are_refused() {
    let lab = Lab::new("manifest");
    lab.install("0.2.0").unwrap();
    let dir = lab.release_for("0.3.0", "plan9-mips");
    lab.assert_refused(&dir, "the release is for plan9-mips");

    // Rightly signed, but still not allowed.
    for bad in ["../x", "/etc/x", "a//b", "a/../../b", ".hidden", "", "a\\b"] {
        let dir = lab.release("0.3.0");
        lab.resign(&dir, |m| m.files[0].path = bad.into());
        lab.assert_refused(&dir, "is not allowed");
    }
    let dir = lab.release("0.3.0");
    lab.resign(&dir, |m| m.files.push(m.files[0].clone()));
    lab.assert_refused(&dir, "creating App.app/bin/run");
    lab.resign(&dir, |m| m.files.clear());
    lab.assert_refused(&dir, "no files");
    lab.resign(&dir, |m| m.format = 2);
    lab.assert_refused(&dir, "format 2 is not known");
    let dir = lab.release("0.3.0");
    lab.resign(&dir, |m| m.version = v("0.3.0+b"));
    lab.assert_refused(&dir, "build data");
}

#[test]
fn versions_that_are_not_newer_are_refused() {
    let lab = Lab::new("older");
    // Before the first update, the running program (0.1.0) counts.
    for old in ["0.0.9", "0.1.0", "0.1.0-beta"] {
        let e = lab.install(old).unwrap_err().to_string();
        assert!(e.contains("not newer"), "{e}");
    }
    let old = lab.release("0.1.5");
    lab.updater().install(from_folder(&old), fine).unwrap();
    lab.install("0.2.0").unwrap();
    // The very release that was accepted once is refused now.
    let e = lab.updater().install(from_folder(&old), fine).unwrap_err();
    assert!(e.to_string().contains("not newer"), "{e}");
    let same = lab.release("0.2.0");
    let e = lab.updater().install(from_folder(&same), fine).unwrap_err();
    assert!(e.to_string().contains("not newer"), "{e}");
    lab.assert_clean("0.2.0", &["0.1.5", "0.2.0"]);

    // After going back, a release between the two is still an old one.
    lab.updater().rollback().unwrap();
    let e = lab.install("0.1.9").unwrap_err().to_string();
    assert!(e.contains("older than 0.2.0"), "{e}");
    lab.assert_clean("0.1.5", &["0.1.5"]);
}

#[test]
fn a_version_that_does_not_start_is_dropped() {
    let lab = Lab::new("start");
    lab.install("0.2.0").unwrap();
    let dir = lab.release("0.3.0");
    let result = lab.updater().install(from_folder(&dir), |files| {
        // The check sees the new files while the link still has the old ones.
        let new = fs::read_to_string(files.join("App.app/bin/run"))?;
        assert_eq!(new, "program 0.3.0");
        assert_eq!(lab.runs(), "program 0.2.0");
        bail!("it crashed")
    });
    let e = format!("{:#}", result.unwrap_err());
    assert!(e.contains("did not start: it crashed"), "{e}");
    lab.assert_clean("0.2.0", &["0.2.0"]);
    // The same release may be tried again.
    lab.install("0.3.0").unwrap();
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);
}

#[test]
fn rollback_returns_to_the_previous_version() {
    let lab = Lab::new("rollback");
    assert!(lab.updater().rollback().is_err());
    lab.install("0.2.0").unwrap();
    assert!(lab.updater().rollback().is_err());
    lab.install("0.3.0").unwrap();

    // A damaged previous version is not used.
    let file = lab.dir.join("root/versions/0.2.0/files/notes.txt");
    fs::write(&file, "jello").unwrap();
    assert!(lab.updater().rollback().is_err());
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);
    fs::write(&file, "notes").unwrap();

    assert_eq!(lab.updater().rollback().unwrap(), v("0.2.0"));
    lab.updater().recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);
}

/// Sends a few bytes, then dies without any clean-up.
struct Dies(bool);

impl Read for Dies {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        assert!(!self.0, "killed while copying");
        self.0 = true;
        buf[..3].copy_from_slice(b"not");
        Ok(3)
    }
}

#[test]
fn a_kill_before_the_switch_keeps_the_old_version() {
    let lab = Lab::new("kill-early");
    lab.install("0.2.0").unwrap();
    let dir = lab.release("0.3.0");
    let up = lab.updater();
    let versions = lab.dir.join("root/versions");

    // While a file is copied. A panic skips the clean-up, like a kill.
    let mut folder = from_folder(&dir);
    let half = |name: &str| match name {
        "files/notes.txt" => Ok(Box::new(Dies(false)) as Box<dyn Read>),
        _ => folder(name),
    };
    assert!(catch_unwind(AssertUnwindSafe(|| up.install(half, fine))).is_err());
    assert_eq!(names(&versions), [".incoming", "0.2.0"]);
    assert_eq!(lab.runs(), "program 0.2.0");
    up.recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);

    // During the start check.
    let dies = |_: &Path| -> Result<()> { panic!("killed in the start check") };
    assert!(catch_unwind(AssertUnwindSafe(|| up.install(from_folder(&dir), dies))).is_err());
    assert_eq!(names(&versions), ["0.2.0", "0.3.0"]);
    assert_eq!(lab.runs(), "program 0.2.0");
    up.recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);

    // While the new state is written.
    fs::create_dir(versions.join("0.3.0")).unwrap();
    fs::write(lab.dir.join("root/.state-new"), "{\"curr").unwrap();
    assert_eq!(lab.runs(), "program 0.2.0");
    up.recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);

    // An update also cleans up by itself.
    fs::create_dir_all(versions.join(".incoming/files/App.app")).unwrap();
    lab.install("0.3.0").unwrap();
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);
}

#[test]
fn a_kill_after_the_switch_is_finished() {
    let lab = Lab::new("kill-late");
    lab.install("0.2.0").unwrap();
    let up = lab.updater();
    let mut open = from_folder(&lab.release("0.3.0"));
    let (m, raw, sig) = up.read(&mut open).unwrap();
    up.stage(&m, &raw, &sig, &mut open).unwrap();
    up.write_state(&State {
        current: v("0.3.0"),
        previous: Some(v("0.2.0")),
        newest: v("0.3.0"),
    })
    .unwrap();
    // Killed between the state and the link: the link still works.
    symlink(link_target(&v("0.3.0")), lab.dir.join("root/.current-new")).unwrap();
    assert_eq!(lab.runs(), "program 0.2.0");
    up.recover().unwrap();
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);

    // Killed in a rollback, at the same place.
    up.write_state(&State {
        current: v("0.2.0"),
        previous: None,
        newest: v("0.3.0"),
    })
    .unwrap();
    assert_eq!(lab.runs(), "program 0.3.0");
    up.recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);
}

#[test]
fn a_kill_in_the_first_update_leaves_nothing() {
    let lab = Lab::new("kill-first");
    let up = lab.updater();
    let dies = |_: &Path| -> Result<()> { panic!("killed in the start check") };
    let dir = lab.release("0.2.0");
    assert!(catch_unwind(AssertUnwindSafe(|| up.install(from_folder(&dir), dies))).is_err());
    fs::create_dir(lab.dir.join("root/versions/not-ours")).unwrap();
    up.recover().unwrap();
    assert_eq!(names(&lab.dir.join("root/versions")), ["not-ours"]);
    assert_eq!(up.state().unwrap(), None);
}

/// Runs this test again as another process, which is killed in its start check.
#[test]
fn a_really_killed_process_frees_the_lock() {
    let name = "tests::a_really_killed_process_frees_the_lock";
    if let Some(dir) = std::env::var_os("UPDATE_TEST_DIES_IN") {
        let dir = PathBuf::from(dir);
        let public = fs::read(dir.join("public")).unwrap();
        let up = Updater::with_key(&dir.join("root"), "0.1.0", public.try_into().unwrap());
        let release = from_folder(&dir.join("release-0.3.0"));
        let _ = up.unwrap().install(release, |_| std::process::abort());
        return;
    }
    let lab = Lab::new("process");
    lab.install("0.2.0").unwrap();
    lab.release("0.3.0");
    fs::write(lab.dir.join("public"), lab.public).unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact"])
        .env("UPDATE_TEST_DIES_IN", &lab.dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(names(&lab.dir.join("root/versions")), ["0.2.0", "0.3.0"]);
    lab.updater().recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);
}

#[test]
fn an_error_after_the_deciding_step_does_not_undo_it() {
    let lab = Lab::new("late-error");
    lab.install("0.2.0").unwrap();
    // A folder in the place of the new link makes the last step fail.
    let block = lab.dir.join("root/.current-new");
    let result = lab
        .updater()
        .install(from_folder(&lab.release("0.3.0")), |_| {
            Ok(fs::create_dir(&block)?)
        });
    assert!(result.is_err());
    assert_eq!(lab.runs(), "program 0.2.0");
    fs::remove_dir(&block).unwrap();
    lab.updater().recover().unwrap();
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);
}

#[test]
fn only_one_update_runs_at_a_time() {
    let lab = Lab::new("lock");
    let dir = lab.release("0.2.0");
    lab.updater()
        .install(from_folder(&dir), |_| {
            let e = lab.updater().recover().unwrap_err().to_string();
            assert_eq!(e, "another update is running");
            Ok(())
        })
        .unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);
}

#[test]
fn a_lost_or_damaged_state_removes_nothing() {
    let lab = Lab::new("state");
    lab.install("0.2.0").unwrap();
    let state = lab.dir.join("root/state.json");
    fs::write(&state, "{").unwrap();
    assert!(lab.updater().recover().is_err());
    fs::remove_file(&state).unwrap();
    assert!(lab.updater().recover().is_err());
    assert_eq!(lab.runs(), "program 0.2.0");
}

#[test]
fn making_a_release_refuses_links_and_a_key_inside() {
    let lab = Lab::new("make");
    let dir = lab.release("0.2.0");
    let make = |key: &Path| make::release(&dir, "0.2.0", "any", vec![], key).map(|_| ());
    fs::copy(lab.dir.join("key"), dir.join("files/key")).unwrap();
    let e = make(&dir.join("files/key")).unwrap_err().to_string();
    assert!(e.contains("inside the release folder"), "{e}");
    symlink("/etc/hosts", dir.join("files/link")).unwrap();
    let e = make(&lab.dir.join("key")).unwrap_err().to_string();
    assert!(e.contains("not a normal file"), "{e}");
}

#[test]
fn without_a_built_in_key_nothing_can_be_installed() {
    assert!(RELEASE_KEY.is_some() || Updater::new(Path::new("/nowhere"), "0.1.0").is_err());
}

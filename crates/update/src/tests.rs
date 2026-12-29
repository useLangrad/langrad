use super::*;
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{
    os::unix::fs::{PermissionsExt, symlink},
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

const NOW: i64 = 1_800_000_000;

/// The yes of a user to exactly this release.
fn yes(dir: &Path) -> String {
    approval(&fs::read(dir.join(MANIFEST)).unwrap())
}

fn state(current: &str, previous: Option<&str>, newest: &str) -> State {
    State {
        current: Some(v(current)),
        previous: previous.map(v),
        newest: v(newest),
        trial: Trial::Passed,
        left: None,
        last: None,
    }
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
        self.running("0.1.0", true, false)
    }

    /// The updater as a program of this version sees it.
    fn running(&self, version: &str, by_hand: bool, inside: bool) -> Updater {
        let root = self.dir.join("root");
        Updater::with_key(&self.dir, &root, by_hand, inside, version, self.public).unwrap()
    }

    fn put(&self, dir: &Path, starts: impl FnOnce(&Path) -> Result<()>) -> Result<Version> {
        self.updater()
            .install(from_folder(dir), &yes(dir), starts, NOW)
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
        self.put(&self.release(version), fine)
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
        assert_eq!(
            self.updater().state().unwrap().unwrap().current,
            Some(v(current))
        );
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
        let e = self.put(dir, started).unwrap_err();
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
    lab.put(&old, fine).unwrap();
    lab.install("0.2.0").unwrap();
    // The very release that was accepted once is refused now.
    let e = lab.put(&old, fine).unwrap_err();
    assert!(e.to_string().contains("not newer"), "{e}");
    let same = lab.release("0.2.0");
    let e = lab.put(&same, fine).unwrap_err();
    assert!(e.to_string().contains("not newer"), "{e}");
    lab.assert_clean("0.2.0", &["0.1.5", "0.2.0"]);

    // After going back, a release between the two is still an old one.
    lab.updater().go_back(NOW).unwrap();
    let e = lab.install("0.1.9").unwrap_err().to_string();
    assert!(e.contains("older than 0.2.0"), "{e}");
    lab.assert_clean("0.1.5", &["0.1.5"]);
}

#[test]
fn a_version_that_does_not_start_is_dropped() {
    let lab = Lab::new("start");
    lab.install("0.2.0").unwrap();
    let dir = lab.release("0.3.0");
    let result = lab.put(&dir, |files| {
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
fn going_back_returns_to_the_previous_version() {
    let lab = Lab::new("back");
    assert!(lab.updater().go_back(NOW).is_err());
    assert_eq!(lab.updater().back().unwrap(), None);
    lab.install("0.2.0").unwrap();
    // An installer made the first version: there is nothing before it.
    let installed = lab.running("0.2.0", false, true);
    let e = installed.go_back(NOW).unwrap_err().to_string();
    assert!(e.contains("no earlier version"), "{e}");
    assert_eq!(installed.back().unwrap(), None);
    lab.install("0.3.0").unwrap();
    assert_eq!(installed.back().unwrap(), Some(Some(v("0.2.0"))));

    // A damaged previous version is not used.
    let file = lab.dir.join("root/versions/0.2.0/files/notes.txt");
    fs::write(&file, "jello").unwrap();
    assert!(lab.updater().go_back(NOW).is_err());
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);
    fs::write(&file, "notes").unwrap();

    lab.updater().go_back(NOW).unwrap();
    lab.updater().recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);
    assert_eq!(
        lab.updater().state().unwrap().unwrap().left,
        Some(v("0.3.0"))
    );

    // Before the first update there was the program put there by hand.
    assert_eq!(lab.updater().back().unwrap(), Some(None));
    lab.updater().go_back(NOW).unwrap();
    assert_eq!(lab.updater().next(NOW).unwrap(), Next::Own);
    assert!(lab.dir.join("root/current").symlink_metadata().is_err());
    assert!(names(&lab.dir.join("root/versions")).is_empty());
    // And from there it is possible to update again.
    lab.install("0.3.0").unwrap();
    lab.assert_clean("0.3.0", &["0.3.0"]);
}

#[test]
fn only_the_release_the_user_saw_is_installed() {
    let lab = Lab::new("yes");
    let seen = lab.release("0.2.0");
    let offer = lab.updater().look(from_folder(&seen)).unwrap().unwrap();
    assert_eq!((offer.version, offer.bytes), (v("0.2.0"), 18));
    let install = |dir: &Path, yes: &str| {
        let started = |_: &Path| -> Result<()> { panic!("started without a yes") };
        let e = lab.updater().install(from_folder(dir), yes, started, NOW);
        format!("{:#}", e.unwrap_err())
    };
    // The place offers something else by now, also rightly signed.
    let other = lab.release("0.3.0");
    for yes in [offer.approval.as_str(), ""] {
        assert!(install(&other, yes).contains("not approved"));
    }
    assert_eq!(lab.updater().state().unwrap(), None);
    lab.put(&seen, fine).unwrap();

    // Not newer: nothing to offer.
    assert_eq!(lab.updater().look(from_folder(&seen)).unwrap(), None);
    // What is new and which libraries changed.
    fs::write(other.join("changes.txt"), "Faster \"answers\"\n").unwrap();
    let parts = make::contents("| b | 1 | MIT |\n| a | 2 | MIT |");
    make::release(&other, "0.3.0", &platform(), parts, &lab.dir.join("key")).unwrap();
    let offer = lab.updater().look(from_folder(&other)).unwrap().unwrap();
    assert_eq!(offer.changes, "Faster \"answers\"");
    assert_eq!(offer.parts, ["a 1 -> 2", "b none -> 1"]);
}

fn note(up: &Updater) -> String {
    up.state().unwrap().unwrap().last.unwrap().note
}

#[test]
fn a_new_version_has_to_report_that_it_works() {
    let lab = Lab::new("trial");
    let up = lab.updater();
    assert_eq!(up.next(NOW).unwrap(), Next::Own);
    lab.install("0.2.0").unwrap();
    let release = |version: &str, trial| Next::Release {
        files: lab.dir.join("root/versions").join(version).join("files"),
        version: v(version),
        trial,
    };
    assert_eq!(up.next(NOW).unwrap(), release("0.2.0", true));
    // Another version cannot report for it.
    up.works().unwrap();
    assert_eq!(up.state().unwrap().unwrap().trial, Trial::Started);
    lab.running("0.2.0", true, true).works().unwrap();
    for _ in 0..2 {
        assert_eq!(up.next(NOW).unwrap(), release("0.2.0", false));
    }

    // 0.3.0 is started and the computer is switched off, or it hangs.
    lab.install("0.3.0").unwrap();
    assert_eq!(up.next(NOW).unwrap(), release("0.3.0", true));
    assert_eq!(up.next(NOW).unwrap(), release("0.2.0", false));
    assert_eq!(
        note(&up),
        "Version 0.3.0 did not start properly, so version 0.2.0 is used again"
    );

    // An installed version that is damaged later is left as well.
    fs::write(lab.dir.join("root/current/notes.txt"), "jello").unwrap();
    assert_eq!(up.next(NOW).unwrap(), Next::Own);
    assert!(note(&up).contains("damaged, so the version you installed yourself"));
}

#[test]
fn a_version_in_the_folder_of_the_installer() {
    let lab = Lab::new("inside");
    lab.install("0.2.0").unwrap();
    // As the installers write it
    let file = lab.dir.join("root/state.json");
    let simple = r#"{ "current": "0.2.0", "previous": null, "newest": "0.2.0" }"#;
    fs::write(&file, simple).unwrap();
    let old = lab.running("0.2.0", false, true);
    assert_eq!(old.next(NOW).unwrap(), Next::Own);
    // Damaged and nothing to go back to: it still runs, and says so.
    let notes = lab.dir.join("root/versions/0.2.0/files/notes.txt");
    fs::write(&notes, "jello").unwrap();
    assert_eq!(old.next(NOW).unwrap(), Next::Own);
    assert!(note(&old).contains("install Langrad again"));
    fs::write(&notes, "notes").unwrap();

    let dir = lab.release("0.3.0");
    old.install(from_folder(&dir), &yes(&dir), fine, NOW)
        .unwrap();
    let new = lab.running("0.3.0", false, true);
    // The new version was started by itself, without the old one watching.
    assert_eq!(new.next(NOW).unwrap(), Next::Own);
    let back = new.next(NOW).unwrap();
    assert!(matches!(back, Next::Release { version, trial: false, .. } if version == v("0.2.0")));
    assert_eq!(old.next(NOW).unwrap(), Next::Own);
    // The installers read these lines with sed.
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\n  \"current\": \"0.2.0\",\n"), "{text}");
    assert!(text.contains("\n  \"newest\": \"0.3.0\",\n"), "{text}");
}

#[test]
fn finds_the_folder_it_is_installed_in() {
    let lab = Lab::new("where");
    lab.install("0.2.0").unwrap();
    let root = lab.dir.join("root");
    let run = root.join("versions/0.2.0/files/App.app/bin/run");
    assert_eq!(installed_in(&run), Some(root.clone()));
    assert_eq!(installed_in(&root.join("versions/x/files/run")), None);
    assert_eq!(installed_in(Path::new("/Applications/Langrad.app/x")), None);
    // Without a state it only looks similar.
    fs::remove_file(root.join("state.json")).unwrap();
    assert_eq!(installed_in(&run), None);
}

/// A place on this computer that serves the files of a folder.
fn serve(dir: PathBuf) -> String {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/new", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let mut stream = stream.unwrap();
            let mut asked = Vec::new();
            let mut byte = [0];
            while !asked.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                asked.push(byte[0]);
            }
            let asked = String::from_utf8(asked).unwrap();
            let name = asked
                .split(' ')
                .nth(1)
                .unwrap_or("/")
                .trim_start_matches("/new/");
            let (code, body) = match fs::read(dir.join(name)) {
                Ok(body) => ("200 OK", body),
                Err(_) => ("404 Not Found", vec![]),
            };
            let head = format!(
                "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    address
}

/// Pack a release like the ones that are published.
fn publish(dir: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    let name = |end: &str| to.join(format!("langrad-{}.{end}", platform()));
    fs::copy(dir.join(MANIFEST), name("json")).unwrap();
    fs::copy(dir.join(SIGNATURE), name("sig")).unwrap();
    let out = std::process::Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .arg("-czf")
        .arg(name("tar.gz"))
        .arg("-C")
        .arg(dir)
        .args([MANIFEST, SIGNATURE, "files"])
        .status()
        .unwrap();
    assert!(out.success());
}

#[test]
fn downloads_a_release() {
    let lab = Lab::new("web");
    let place = lab.dir.join("place");
    let address = serve(place.clone());
    let scratch = lab.dir.join("scratch");
    let up = lab.updater();
    let open = || from_web(&address, &scratch, |_| ()).unwrap();
    let e = format!("{:#}", up.look(open()).unwrap_err());
    assert!(
        e.contains("nothing that Langrad can install by itself"),
        "{e}"
    );
    let nobody = from_web("http://127.0.0.1:1/x", &scratch, |_| ()).unwrap();
    let e = format!("{:#}", up.look(nobody).unwrap_err());
    assert!(e.contains("updates cannot be reached"), "{e}");

    publish(&lab.release("0.2.0"), &place);
    let offer = up.look(open()).unwrap().unwrap();
    assert!(!scratch.exists(), "looking downloads only the list");
    let (count, seen) = std::sync::mpsc::channel();
    let got = from_web(&address, &scratch, move |n| count.send(n).unwrap()).unwrap();
    up.install(got, &offer.approval, fine, NOW).unwrap();
    let archive = place.join(format!("langrad-{}.tar.gz", platform()));
    let size = fs::metadata(&archive).unwrap().len();
    // The last bytes of an archive may not be needed.
    let read: u64 = seen.iter().sum();
    assert!(read > 0 && read <= size, "{read} of {size}");
    lab.assert_clean("0.2.0", &["0.2.0"]);
    assert!(!scratch.exists());

    // A cut and a swapped archive.
    let dir = lab.release("0.3.0");
    publish(&dir, &place);
    let raw = fs::read(&archive).unwrap();
    fs::write(&archive, &raw[..raw.len() / 2]).unwrap();
    let e = up.install(open(), &yes(&dir), fine, NOW).unwrap_err();
    assert!(
        format!("{e:#}").contains("not complete or damaged"),
        "{e:#}"
    );
    fs::write(dir.join("files/notes.txt"), "Notes").unwrap();
    publish(&dir, &place);
    let e = up.install(open(), &yes(&dir), fine, NOW).unwrap_err();
    assert!(format!("{e:#}").contains("does not match"), "{e:#}");
    lab.assert_clean("0.2.0", &["0.2.0"]);
    assert!(!scratch.exists());

    for bad in ["http://example.com/x", "file:///etc", "ftp://127.0.0.1:1/"] {
        assert!(from_web(bad, &scratch, |_| ()).is_err(), "{bad}");
    }
}

#[test]
fn an_archive_cannot_write_outside() {
    let lab = Lab::new("archive");
    let mut archive = tar::Builder::new(Vec::new());
    let mut add = |name: &str, kind: tar::EntryType| {
        let mut h = tar::Header::new_gnu();
        // `set_path` refuses such names, so they are written directly.
        h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_entry_type(kind);
        h.set_size(if kind.is_file() { 3 } else { 0 });
        h.set_link_name("/etc").unwrap();
        h.set_cksum();
        let body: &[u8] = if kind.is_file() { b"bad" } else { b"" };
        archive.append(&h, body).unwrap();
    };
    add("files/../../outside", tar::EntryType::Regular);
    add("/tmp/langrad-outside", tar::EntryType::Regular);
    add("files/link", tar::EntryType::Symlink);
    add("files/link/hosts", tar::EntryType::Regular);
    add("files/.hidden", tar::EntryType::Regular);
    let raw = archive.into_inner().unwrap();
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(&raw).unwrap();
    let to = lab.dir.join("a/b");
    unpack(&packed.finish().unwrap()[..], &to).unwrap();
    // `files/link` is a normal folder here, because the link was left out.
    assert_eq!(names(&to.join("files")), ["link"]);
    assert_eq!(names(&to.join("files/link")), ["hosts"]);
    assert_eq!(names(&lab.dir), ["a", "key"]);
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
    assert!(catch_unwind(AssertUnwindSafe(|| up.install(half, &yes(&dir), fine, NOW))).is_err());
    assert_eq!(names(&versions), [".incoming", "0.2.0"]);
    assert_eq!(lab.runs(), "program 0.2.0");
    up.recover().unwrap();
    lab.assert_clean("0.2.0", &["0.2.0"]);

    // During the start check.
    let dies = |_: &Path| -> Result<()> { panic!("killed in the start check") };
    assert!(catch_unwind(AssertUnwindSafe(|| lab.put(&dir, dies))).is_err());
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
    up.write_state(&state("0.3.0", Some("0.2.0"), "0.3.0"))
        .unwrap();
    // Killed between the state and the link: the link still works.
    symlink(link_target(&v("0.3.0")), lab.dir.join("root/.current-new")).unwrap();
    assert_eq!(lab.runs(), "program 0.2.0");
    up.recover().unwrap();
    lab.assert_clean("0.3.0", &["0.2.0", "0.3.0"]);

    // Killed in a rollback, at the same place.
    up.write_state(&state("0.2.0", None, "0.3.0")).unwrap();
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
    assert!(catch_unwind(AssertUnwindSafe(|| lab.put(&dir, dies))).is_err());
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
        let (root, key) = (dir.join("root"), public.try_into().unwrap());
        let up = Updater::with_key(&dir, &root, true, false, "0.1.0", key).unwrap();
        let release = dir.join("release-0.3.0");
        let dies = |_: &Path| std::process::abort();
        let _ = up.install(from_folder(&release), &yes(&release), dies, NOW);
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
    let result = lab.put(&lab.release("0.3.0"), |_| Ok(fs::create_dir(&block)?));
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
    lab.put(&dir, |_| {
        let e = lab.updater().recover().unwrap_err().to_string();
        assert_eq!(e, "another update is running");
        // Starting Langrad meanwhile is possible.
        lab.updater().settle(NOW)?;
        lab.updater().works()?;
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
    if RELEASE_KEY.is_none() {
        let e = Updater::new(Path::new("/nowhere"), "0.1.0").err().unwrap();
        assert!(
            e.to_string()
                .contains("cannot look for updates by itself yet")
        );
    }
    if ADDRESS.is_none() {
        assert!(Updater::address().is_err());
    }
    let hex = "00ff10".to_string() + &"0".repeat(58);
    assert_eq!(key_from_hex(hex.as_bytes())[..3], [0, 255, 16]);
}

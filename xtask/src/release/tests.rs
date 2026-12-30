use super::*;
use ring::rand::SystemRandom;
use std::{
    path::PathBuf,
    process::{Command, Output, Stdio},
};

fn root() -> PathBuf {
    crate::root()
}

/// The start of a program for each system, enough to be recognised.
fn fake_program(platform: &str) -> Vec<u8> {
    let mut p = vec![0; 256];
    match platform {
        // One file for both kinds of Mac
        "macos-aarch64" | "macos-x86_64" => {
            p[..12].copy_from_slice(b"\xca\xfe\xba\xbe\0\0\0\x02\x01\0\0\x07");
            p[28..32].copy_from_slice(b"\x01\0\0\x0c");
        }
        "windows-x86_64" => {
            p[..2].copy_from_slice(b"MZ");
            p[0x3c] = 128;
            p[128..134].copy_from_slice(b"PE\0\0\x64\x86");
        }
        _ => {
            p[..6].copy_from_slice(b"\x7fELF\x02\x01");
            p[18] = 62;
        }
    }
    p
}

/// A folder that is removed at the end, with a throwaway key.
struct Lab {
    dir: PathBuf,
    pair: Ed25519KeyPair,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Lab {
    fn new(name: &str) -> Self {
        // The space is on purpose.
        let dir = std::env::temp_dir().join(format!("langrad {name} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // Windows writes whole paths in a form that PowerShell cannot join.
        #[cfg(not(windows))]
        let dir = dir.canonicalize().unwrap();
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        fs::write(dir.join("key"), key.as_ref()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
        Self { dir, pair }
    }

    fn programs(&self, platform: &str) -> PathBuf {
        let dir = self.dir.join(format!("programs-{platform}"));
        let (at, end) = match platform.split('-').next().unwrap() {
            "macos" => (dir.join("Langrad.app/Contents/MacOS"), ""),
            "windows" => (dir.clone(), ".exe"),
            _ => (dir.clone(), ""),
        };
        fs::create_dir_all(&at).unwrap();
        for name in ["langrad", "langrad-window"] {
            fs::write(at.join(format!("{name}{end}")), fake_program(platform)).unwrap();
        }
        dir
    }
}

#[test]
fn only_plain_versions_are_released() {
    for good in ["0.1.0", "1.2.3", "10.20.30"] {
        plain_version(good).unwrap();
    }
    for bad in [
        "1.2",
        "1.2.3.4",
        "v1.2.3",
        "1.02.3",
        "1.2.3-beta",
        "1.2.",
        "1.2.3 ",
        "1.2.1234567890",
    ] {
        assert!(plain_version(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_program_for_another_system_is_not_packed() {
    let lab = Lab::new("wrong");
    let out = lab.dir.join("out");
    for p in PLATFORMS {
        assert!(built_for(&fake_program(p)).contains(&p));
    }
    for bad in [
        &b"MZ"[..],
        b"#!/bin/sh\n",
        b"\xca\xfe\xba\xbe\0\0\0\xff",
        b"",
    ] {
        assert!(built_for(bad).is_empty());
    }
    // A program for one kind of Mac only
    let mut arm = b"\xcf\xfa\xed\xfe\x0c\0\0\x01".to_vec();
    assert_eq!(built_for(&arm), ["macos-aarch64"]);
    arm[4] = 7;
    assert_eq!(built_for(&arm), ["macos-x86_64"]);
    // This very program
    let own = fs::read(std::env::current_exe().unwrap()).unwrap();
    assert_eq!(built_for(&own), [own_platform()]);

    let programs = lab.programs("linux-x86_64");
    fs::write(programs.join("langrad"), &arm).unwrap();
    let e = package(&root(), "linux-x86_64", &programs, &out).unwrap_err();
    assert!(e.to_string().contains("built for macos-x86_64"), "{e}");
    assert!(package(&root(), "linux-riscv", &programs, &out).is_err());
    assert!(package(&root(), "windows-x86_64", &programs, &out).is_err());
    assert!(!out.exists());
    // An earlier result is never mixed with a new one.
    let programs = lab.programs("linux-x86_64");
    package(&root(), "linux-x86_64", &programs, &out).unwrap();
    assert!(package(&root(), "linux-x86_64", &programs, &out).is_err());
}

#[test]
fn scripts_get_the_key_once() {
    scripts_are_clean(&root()).unwrap();
    assert!(with_key("install.sh", "\nKEY=\"\"\n\nKEY=\"\"\n", "aa").is_err());
    assert!(with_key("install.sh", "\nKEY=\"old\"\n", "aa").is_err());
    assert!(with_key("install.sh", "\nKEY=\"\"\n", "a\"; rm x").is_err());
    assert_eq!(
        with_key("install.ps1", "a\r\n$Key = \"\"\r\n", "aa=").unwrap(),
        "a\n$Key = \"aa=\"\n"
    );
}

#[test]
fn ssh_keygen_accepts_our_signature_and_nothing_else() {
    let lab = Lab::new("sshsig");
    let key = STANDARD.encode(public(&lab.pair));
    fs::write(
        lab.dir.join("signers"),
        format!("{NAMESPACE} ssh-ed25519 {key}\n"),
    )
    .unwrap();
    fs::write(lab.dir.join("sig"), sshsig(&lab.pair, b"hello\n")).unwrap();
    for (message, fine) in [("hello\n", true), ("hello", false)] {
        fs::write(lab.dir.join("message"), message).unwrap();
        let out = Command::new("ssh-keygen")
            .current_dir(&lab.dir)
            .args([
                "-Y", "verify", "-f", "signers", "-I", NAMESPACE, "-n", NAMESPACE, "-s", "sig",
            ])
            .stdin(fs::File::open(lab.dir.join("message")).unwrap())
            .output()
            .expect("these tests need ssh-keygen from OpenSSH");
        assert_eq!(
            out.status.success(),
            fine,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn signing_makes_a_complete_release() {
    let lab = Lab::new("sign");
    let out = lab.dir.join("out");
    let version = crate::parts::version(&root()).unwrap();
    for p in PLATFORMS {
        package(&root(), p, &lab.programs(p), &out).unwrap();
    }
    let key = lab.dir.join("key");
    let stray = out.join("unsigned/amiga");
    fs::create_dir(&stray).unwrap();
    assert!(sign_as(&root(), &out, &key, &version).is_err());
    assert!(!out.join("release").exists());
    fs::remove_dir(stray).unwrap();
    // An installer may not take the name of a file that is made here.
    let downloads = out.join("downloads");
    fs::create_dir(&downloads).unwrap();
    fs::write(downloads.join("install.sh"), "x").unwrap();
    assert!(sign_as(&root(), &out, &key, &version).is_err());
    fs::remove_file(downloads.join("install.sh")).unwrap();
    fs::write(downloads.join("Langrad-mac.dmg"), "test").unwrap();
    fs::copy(&key, out.join("key")).unwrap();
    let e = sign_as(&root(), &out, &out.join("key"), &version).unwrap_err();
    assert!(e.to_string().contains("private key is inside"), "{e}");
    fs::remove_file(out.join("key")).unwrap();
    assert!(sign_as(&root(), &out, &key, "1.0.0-rc1").is_err());

    fs::write(out.join("changes.txt"), "New: a test").unwrap();
    assert_eq!(sign_as(&root(), &out, &key, &version).unwrap().len(), 4);
    let list = fs::read_to_string(out.join("release/langrad-linux-x86_64.json")).unwrap();
    assert!(list.contains("New: a test"));
    let list = fs::read_to_string(out.join("release/langrad-files.txt")).unwrap();
    // Four platforms with three files each, two scripts and the installer.
    assert_eq!(list.lines().count(), 4 * 3 + 2 + 1);
    for line in list.lines() {
        let (digest, name) = line.split_once("  ").unwrap();
        let data = fs::read(out.join("release").join(name))
            .or_else(|_| fs::read(downloads.join(name)))
            .unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(data)), digest);
    }
    assert!(
        sign_as(&root(), &out, &key, &version).is_err(),
        "a second time"
    );
}

/// The rest installs for real, into a home folder made for the test.
struct Home<'a> {
    lab: &'a Lab,
    home: PathBuf,
}

#[cfg(unix)]
const PLACE: &str = ".local/share/langrad";
#[cfg(windows)]
const PLACE: &str = r"AppData\Local\Programs\Langrad\app";

fn own_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn program() -> &'static str {
    match std::env::consts::OS {
        "macos" => "Langrad.app/Contents/MacOS/langrad",
        "windows" => "langrad.exe",
        _ => "langrad",
    }
}

/// TEST PROGRAM: says its version, and writes down that nights were switched off.
#[cfg(unix)]
fn test_program(version: &str) -> Vec<u8> {
    format!(
        "#!/bin/sh\ncase $1 in\n--version) echo 'langrad {version}' ;;\nnights) echo \"$2 $3\" >>\"$HOME/nights.txt\" ;;\nesac\n"
    )
    .into_bytes()
}

/// TEST PROGRAM, compiled because Windows only starts real programs.
#[cfg(windows)]
fn test_program(version: &str) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("langrad-prog-{}-{version}", std::process::id()));
    let (source, exe) = (dir.join("p.rs"), dir.join("p.exe"));
    if !exe.exists() {
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            &source,
            format!("fn main() {{ println!(\"langrad {version}\"); }}"),
        )
        .unwrap();
        let done = Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap();
        assert!(done.success());
    }
    fs::read(exe).unwrap()
}

fn test_manifest(dir: &Path, version: &str, platform: &str, key: &Path) {
    let parts = update::make::contents("| Library | Version | Licence |\n| a | 1 | MIT |");
    update::make::release(dir, version, platform, parts, key).unwrap();
}

impl Lab {
    /// A signed release with a test program that says `says`.
    fn release_that(&self, version: &str, platform: &str, says: &str) -> PathBuf {
        let (made, out) = (
            self.dir.join("made"),
            self.dir
                .join(format!("release {version} {platform} {says}")),
        );
        for d in [&made, &out] {
            if d.exists() {
                fs::remove_dir_all(d).unwrap();
            }
            fs::create_dir_all(d).unwrap();
        }
        let to = made.join("files").join(program());
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(&to, test_program(says)).unwrap();
        set_mode(&to, 0o755).unwrap();
        fs::write(made.join("files/rights.md"), "test").unwrap();
        test_manifest(&made, version, platform, &self.dir.join("key"));
        let mut files = Vec::new();
        walk(&made, "", &mut files).unwrap();
        pack(
            &out.join(format!("langrad-{}.tar.gz", own_platform())),
            &files,
        )
        .unwrap();
        finish(&root(), &out, &out.join("none"), &self.pair).unwrap();
        out
    }

    fn release(&self, version: &str) -> PathBuf {
        self.release_that(version, &own_platform(), version)
    }

    fn home(&self, name: &str) -> Home<'_> {
        let home = self.dir.join(name);
        fs::create_dir_all(&home).unwrap();
        Home { lab: self, home }
    }

    /// Any release made here carries the scripts with the test key.
    fn script(&self) -> PathBuf {
        let dir = self.dir.join("scripts");
        if !dir.exists() {
            fs::create_dir(&dir).unwrap();
            finish(&root(), &dir, &dir.join("none"), &self.pair).unwrap();
        }
        dir.join(if cfg!(windows) {
            "install.ps1"
        } else {
            "install.sh"
        })
    }
}

impl Home<'_> {
    fn command(&self, script: &Path, args: &[&str]) -> Command {
        let mut c;
        if cfg!(windows) {
            c = Command::new("powershell");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        } else {
            c = Command::new("sh");
        }
        c.arg(script).args(args);
        c.env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("LOCALAPPDATA", self.home.join("AppData/Local"))
            .env("APPDATA", self.home.join("AppData/Roaming"))
            .env_remove("LANGRAD_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("SUDO_USER")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(&self.lab.script(), args).output().unwrap()
    }

    fn from(&self, place: &Path) -> Output {
        self.run(&[
            if cfg!(windows) { "-From" } else { "--from" },
            place.to_str().unwrap(),
        ])
    }

    fn installs(&self, place: &Path, says: &str) {
        let out = self.from(place);
        assert!(out.status.success(), "{}", text(&out));
        assert!(text(&out).contains(says), "{}", text(&out));
    }

    fn refuses(&self, place: &Path, says: &str) {
        let before = self.files();
        let out = self.from(place);
        assert!(!out.status.success(), "it was accepted: {}", text(&out));
        assert!(
            text(&out).contains(says),
            "wanted {says:?} in {}",
            text(&out)
        );
        assert_eq!(self.files(), before, "something was changed");
    }

    /// What someone who starts the program gets.
    fn version(&self) -> String {
        let out = Command::new(self.home.join(PLACE).join("current").join(program()))
            .arg("--version")
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().into()
    }

    fn versions(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.home.join(PLACE).join("versions"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Every file, link and folder that has something in it. An empty
    /// `versions` folder and the lock may stay after a refused first install.
    fn files(&self) -> Vec<String> {
        fn look(dir: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).into_iter().flatten() {
                let e = e.unwrap();
                if e.file_type().unwrap().is_dir() {
                    look(&e.path(), out);
                } else if e.file_name() != ".lock"
                    // PowerShell's own notes about how it starts.
                    && !e.file_name().to_string_lossy().starts_with("StartupProfileData")
                {
                    out.push(e.path().display().to_string());
                }
            }
        }
        let mut out = Vec::new();
        look(&self.home, &mut out);
        out.sort();
        out
    }
}

/// PowerShell breaks long messages into lines, so spaces are not compared.
fn text(out: &Output) -> String {
    let all = [&out.stdout[..], &out.stderr[..]].concat();
    let all = String::from_utf8_lossy(&all).into_owned();
    if cfg!(windows) {
        all.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        all
    }
}

#[test]
fn installs_updates_repeats_and_repairs() {
    let lab = Lab::new("normal");
    let h = lab.home("me & you");
    let (one, two) = (lab.release("0.1.0"), lab.release("0.2.0"));
    h.installs(&one, "0.1.0 is installed");
    assert_eq!(h.version(), "langrad 0.1.0");
    h.installs(&one, "already installed and complete");
    h.installs(&two, "updated from 0.1.0 to 0.2.0");
    assert_eq!(h.version(), "langrad 0.2.0");
    assert_eq!(h.versions(), ["0.1.0", "0.2.0"]);
    h.refuses(&one, "older than the installed 0.2.0");
    h.installs(&lab.release("0.10.0"), "updated from 0.2.0 to 0.10.0");
    // Only the version before is kept. The next run removes the others.
    let out = h.from(&lab.release("0.10.0"));
    assert!(text(&out).contains("already installed"), "{}", text(&out));
    assert_eq!(h.versions(), ["0.10.0", "0.2.0"], "{}", text(&out));
    // A damaged file is put right.
    let file = h.home.join(PLACE).join("current/rights.md");
    fs::write(&file, "damaged").unwrap();
    h.installs(&lab.release("0.10.0"), "repaired");
    assert_eq!(fs::read_to_string(&file).unwrap(), "test");
}

#[test]
fn bad_releases_change_nothing() {
    let lab = Lab::new("bad");
    let archive = format!("langrad-{}.tar.gz", own_platform());
    for name in ["new", "old"] {
        let h = lab.home(name);
        if name == "old" {
            h.installs(&lab.release("0.1.0"), "is installed");
        }
        h.refuses(&lab.dir.join("nowhere"), "does not exist");
        fs::create_dir_all(lab.dir.join("empty")).unwrap();
        h.refuses(&lab.dir.join("empty"), "there is no signed release");

        let bad = lab.release("0.2.0");
        fs::remove_file(bad.join("langrad-files.txt.sshsig")).unwrap();
        h.refuses(&bad, "is not signed");

        let bad = lab.release("0.2.0");
        let sums = fs::read_to_string(bad.join("langrad-files.txt")).unwrap();
        fs::write(bad.join("langrad-files.txt"), sums.replacen('a', "b", 1)).unwrap();
        h.refuses(&bad, "signature is wrong");

        // Signed by somebody else.
        let bad = lab.release("0.2.0");
        let other = Lab::new(&format!("other-{name}"));
        fs::write(
            bad.join("langrad-files.txt.sshsig"),
            sshsig(&other.pair, sums.as_bytes()),
        )
        .unwrap();
        h.refuses(&bad, "signature is wrong");

        let bad = lab.release("0.2.0");
        let whole = fs::read(bad.join(&archive)).unwrap();
        let mut changed = whole.clone();
        let middle = changed.len() / 2;
        changed[middle] ^= 1;
        fs::write(bad.join(&archive), changed).unwrap();
        h.refuses(&bad, "damaged or was changed");
        fs::write(bad.join(&archive), &whole[..middle]).unwrap();
        h.refuses(&bad, "damaged or was changed");
        // A whole archive of another release, under the list of this one.
        fs::copy(lab.release("0.3.0").join(&archive), bad.join(&archive)).unwrap();
        h.refuses(&bad, "damaged or was changed");
        fs::remove_file(bad.join(&archive)).unwrap();
        h.refuses(&bad, "could not be downloaded");

        // Rightly signed, but wrong inside.
        h.refuses(
            &lab.release_that("0.2.0", "plan9-mips", "0.2.0"),
            "is for plan9-mips",
        );
        h.refuses(
            &lab.release_that("0.2.0", &own_platform(), "0.3.0"),
            "does not start",
        );
        let bad = lab.release("0.2.0");
        let sums = fs::read_to_string(bad.join("langrad-files.txt")).unwrap();
        let sums = sums.replace(&archive, "langrad-other.tar.gz");
        fs::write(
            bad.join("langrad-files.txt.sshsig"),
            sshsig(&lab.pair, sums.as_bytes()),
        )
        .unwrap();
        fs::write(bad.join("langrad-files.txt"), sums).unwrap();
        h.refuses(&bad, "has nothing for");
        if name == "old" {
            assert_eq!(h.version(), "langrad 0.1.0");
        }
    }
}

#[test]
fn the_script_in_the_repository_has_no_key_and_refuses() {
    let lab = Lab::new("nokey");
    let h = lab.home("home");
    let name = if cfg!(windows) {
        "install.ps1"
    } else {
        "install.sh"
    };
    let out = h.command(&root().join(name), &[]).output().unwrap();
    assert!(!out.status.success());
    assert!(text(&out).contains("no release key"), "{}", text(&out));
    assert!(h.files().is_empty());
}

#[test]
fn uninstalling_keeps_the_data_unless_asked() {
    let lab = Lab::new("remove");
    let h = lab.home("home");
    let flags: [&str; 2] = if cfg!(windows) {
        ["-Uninstall", "-DeleteData"]
    } else {
        ["--uninstall", "--delete-data"]
    };
    let data = h.home.join(".langrad").join("workers.db");
    fs::create_dir_all(data.parent().unwrap()).unwrap();
    fs::write(&data, "mine").unwrap();
    // Without an installed program this is fine too.
    assert!(h.run(&flags[..1]).status.success());
    assert!(!h.run(&flags[1..]).status.success());
    h.installs(&lab.release("0.1.0"), "is installed");
    let out = h.run(&flags[..1]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(h.files(), [data.display().to_string()]);
    assert!(!h.home.join(PLACE).exists());
    // Neither our start at login nor that of another program is mixed up.
    #[cfg(unix)]
    {
        let login = h.home.join(if cfg!(target_os = "macos") {
            "Library/LaunchAgents/sh.accuard.langrad.login.plist"
        } else {
            ".config/autostart/langrad.desktop"
        });
        fs::create_dir_all(login.parent().unwrap()).unwrap();
        for (program, stays) in [
            ("/opt/langrad-window", true),
            ("/me/.local/share/langrad/current/langrad-window", false),
        ] {
            fs::write(&login, program).unwrap();
            assert!(h.run(&flags[..1]).status.success());
            assert_eq!(login.exists(), stays);
        }
    }
    // A file of somebody else in our folder stays.
    h.installs(&lab.release("0.1.0"), "is installed");
    let note = h.home.join(PLACE).join("note.txt");
    fs::write(&note, "x").unwrap();
    let out = h.run(&flags);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(h.files(), [note.display().to_string()]);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        io::Read,
        os::unix::fs::symlink,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[test]
    fn the_updater_continues_what_the_script_installed() {
        let lab = Lab::new("continue");
        let h = lab.home("home");
        h.installs(&lab.release("0.1.0"), "is installed");
        h.installs(&lab.release("0.2.0"), "updated");
        let state = || -> update::State {
            serde_json::from_slice(&fs::read(h.home.join(PLACE).join("state.json")).unwrap())
                .unwrap()
        };
        let v = |s: &str| Some(s.parse().unwrap());
        let s = state();
        assert_eq!(
            (s.current, s.previous, s.trial),
            (v("0.2.0"), v("0.1.0"), update::Trial::New)
        );
        // After going back, the updater writes this. 0.2.0 may come again, 0.1.5 may not.
        fs::write(
            h.home.join(PLACE).join("state.json"),
            serde_json::to_vec_pretty(&update::State {
                current: v("0.1.0"),
                previous: None,
                newest: v("0.2.0").unwrap(),
                trial: update::Trial::Passed,
                left: v("0.2.0"),
                last: Some(update::Event {
                    at: 1,
                    note: "test".into(),
                }),
            })
            .unwrap(),
        )
        .unwrap();
        // The first run also finishes what the change of state left open.
        h.installs(&lab.release("0.1.0"), "already installed");
        assert_eq!(h.version(), "langrad 0.1.0");
        h.refuses(&lab.release("0.1.5"), "older than 0.2.0");
        h.installs(&lab.release("0.2.0"), "updated from 0.1.0 to 0.2.0");
        assert_eq!(
            state().left,
            v("0.2.0"),
            "the databases still have to go back"
        );
    }

    #[test]
    fn links_and_programs_of_others_are_not_replaced() {
        let lab = Lab::new("others");
        let h = lab.home("home");
        let bin = h.home.join(".local/bin/langrad");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, "somebody's program").unwrap();
        h.refuses(&lab.release("0.1.0"), "is not from this script");
        fs::remove_file(&bin).unwrap();
        symlink("/usr/bin/true", &bin).unwrap();
        h.refuses(&lab.release("0.1.0"), "is not from this script");
        assert!(h.run(&["--uninstall"]).status.success());
        assert_eq!(fs::read_link(&bin).unwrap(), Path::new("/usr/bin/true"));
    }

    #[test]
    fn data_behind_a_link_is_not_erased() {
        let lab = Lab::new("datalink");
        let h = lab.home("home");
        let far = lab.dir.join("far");
        fs::create_dir(&far).unwrap();
        fs::write(far.join("workers.db"), "mine").unwrap();
        symlink(&far, h.home.join(".langrad")).unwrap();
        let out = h.run(&["--uninstall", "--delete-data"]);
        assert!(!out.status.success() && text(&out).contains("is a link"));
        assert!(far.join("workers.db").exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn planned_nights_are_switched_off_first() {
        let lab = Lab::new("nights");
        let h = lab.home("home");
        h.installs(&lab.release("0.1.0"), "is installed");
        let plans = h.home.join("Library/LaunchAgents");
        fs::create_dir_all(&plans).unwrap();
        fs::write(plans.join("langrad.night.dev.plist"), "TEST").unwrap();
        assert!(h.run(&["--uninstall"]).status.success());
        assert_eq!(
            fs::read_to_string(h.home.join("nights.txt")).unwrap(),
            "off dev\n"
        );
    }

    #[test]
    fn wrong_words_are_refused() {
        let lab = Lab::new("words");
        let h = lab.home("home");
        for (args, says) in [
            (&["--force"][..], "unknown option"),
            (&["--from"][..], "needs a folder"),
            (
                &["--from", "http://example.org/x"][..],
                "must start with https",
            ),
            (&["--version", "1.0"][..], "is not a version"),
            (&["--delete-data"][..], "only together"),
        ] {
            let out = h.run(args);
            assert!(
                !out.status.success() && text(&out).contains(says),
                "{args:?}: {}",
                text(&out)
            );
        }
        let place = lab.release("0.1.0");
        let out = h.run(&["--version", "0.3.0", "--from", place.to_str().unwrap()]);
        assert!(
            text(&out).contains("asked for version 0.3.0"),
            "{}",
            text(&out)
        );
        let out = h
            .command(&lab.script(), &[])
            .env("SUDO_USER", "me")
            .output()
            .unwrap();
        assert!(text(&out).contains("without sudo"));
        assert!(h.files().is_empty());
    }

    #[test]
    fn two_at_once_leave_one_whole_version() {
        let lab = Lab::new("two");
        let h = lab.home("home");
        let place = lab.release("0.1.0");
        let args = ["--from", place.to_str().unwrap()];
        let all: Vec<_> = (0..4)
            .map(|_| {
                h.command(&lab.script(), &args)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        let mut fine = 0;
        for child in all {
            let out = child.wait_with_output().unwrap();
            fine += usize::from(out.status.success());
            assert!(
                out.status.success() || text(&out).contains("another update is running"),
                "{}",
                text(&out)
            );
        }
        assert!(fine > 0);
        assert_eq!(h.version(), "langrad 0.1.0");
        assert_eq!(h.versions(), ["0.1.0"]);
        // The lock really holds, whoever has it.
        let lock = fs::File::create(h.home.join(PLACE).join(".lock")).unwrap();
        lock.lock().unwrap();
        h.refuses(&place, "another update is running");
    }

    /// Kills the script at its first, second, third... use of `tool`, and looks
    /// at what is left each time.
    fn killed_at_every(tool: &str) {
        let lab = Lab::new(&format!("kill-{tool}"));
        let (one, two) = (lab.release("0.1.0"), lab.release("0.2.0"));
        let bin = lab.dir.join("tools");
        fs::create_dir(&bin).unwrap();
        let real = ["/bin", "/usr/bin"]
            .iter()
            .map(|d| Path::new(d).join(tool))
            .find(|p| p.exists())
            .unwrap();
        let count = lab.dir.join("count");
        let fake = format!(
            "#!/bin/sh\nn=$(($(cat '{0}') - 1)); echo $n >'{0}'\n[ $n != 0 ] || {{ kill -9 $PPID; exit 1; }}\nexec {1} \"$@\"\n",
            count.display(),
            real.display()
        );
        fs::write(bin.join(tool), fake).unwrap();
        set_mode(&bin.join(tool), 0o755).unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        for at in 1..40 {
            let h = lab.home(&format!("home-{at}"));
            h.installs(&one, "is installed");
            fs::write(&count, at.to_string()).unwrap();
            let out = h
                .command(&lab.script(), &["--from", two.to_str().unwrap()])
                .env("PATH", &path)
                .output()
                .unwrap();
            // The old or the new one works at every moment.
            assert!(
                ["langrad 0.1.0", "langrad 0.2.0"].contains(&h.version().as_str()),
                "kill {at}"
            );
            if out.status.success() {
                assert_eq!(h.version(), "langrad 0.2.0");
                assert!(at > 1, "{tool} was never used");
                return;
            }
            let again = h.from(&two);
            assert!(again.status.success(), "kill {at}: {}", text(&again));
            assert_eq!(h.version(), "langrad 0.2.0", "kill {at}");
            assert_eq!(h.versions(), ["0.1.0", "0.2.0"], "kill {at}");
        }
        panic!("the script never got to its end");
    }

    #[test]
    fn a_kill_at_any_move_is_repaired() {
        killed_at_every("mv");
    }

    #[test]
    fn a_kill_at_any_link_is_repaired() {
        killed_at_every("ln");
    }

    #[test]
    fn a_kill_at_any_removal_is_repaired() {
        killed_at_every("rm");
    }

    /// Serves a folder on this computer. Files called `cut` in the list end early.
    fn serve(dir: PathBuf, cut: Arc<AtomicUsize>) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.server_addr());
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let name = request.url().trim_start_matches('/').to_string();
                match fs::read(dir.join(&name)) {
                    Ok(data) => {
                        let size = data.len();
                        let sent = if name.ends_with(".gz") {
                            size - cut.load(Ordering::SeqCst).min(size)
                        } else {
                            size
                        };
                        // Says the full size, then stops before the end.
                        let _ = request.respond(tiny_http::Response::new(
                            200.into(),
                            Vec::new(),
                            std::io::Cursor::new(data).take(sent as u64),
                            Some(size),
                            None,
                        ));
                    }
                    Err(_) => {
                        let _ = request.respond(tiny_http::Response::empty(404));
                    }
                }
            }
        });
        address
    }

    #[test]
    fn downloads_from_a_server_and_refuses_half_a_file() {
        let lab = Lab::new("server");
        let h = lab.home("home");
        let cut = Arc::new(AtomicUsize::new(100));
        let address = serve(lab.release("0.1.0"), cut.clone());
        h.refuses(
            Path::new(&format!("{address}/none")),
            "there is no signed release",
        );
        h.refuses(Path::new(&address), "Nothing was installed");
        cut.store(0, Ordering::SeqCst);
        h.installs(Path::new(&address), "0.1.0 is installed");
        assert_eq!(h.version(), "langrad 0.1.0");
    }

    #[test]
    fn half_a_script_does_nothing() {
        let lab = Lab::new("half");
        let h = lab.home("home");
        let whole = fs::read_to_string(lab.script()).unwrap();
        let script = lab.dir.join("half.sh");
        for part in 1..20 {
            fs::write(&script, &whole[..whole.len() * part / 20]).unwrap();
            let _ = h
                .command(&script, &["--from", lab.dir.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(h.files().is_empty(), "{part}");
        }
    }
}

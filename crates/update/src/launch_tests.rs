use super::*;
use crate::{from_folder, make, platform};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::os::unix::fs::PermissionsExt;

const HERE: &str = "launch::tests::acts_as_an_installed_version";

fn now() -> i64 {
    1_800_000_000
}

struct Lab {
    dir: PathBuf,
    key: [u8; 32],
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Lab {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("launch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        fs::write(dir.join("key"), key.as_ref()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
        let key = pair.public_key().as_ref().try_into().unwrap();
        fs::write(dir.join("public"), key).unwrap();
        Self { dir, key }
    }

    fn updater(&self) -> Updater {
        updater(&self.dir, "0.1.0", false, self.key)
    }

    /// Install a version whose window is this test program, acting as `role`.
    fn install(&self, version: &str, role: &str) {
        let release = self.dir.join(format!("release-{version}"));
        let window = window_program(&release.join("files"));
        fs::create_dir_all(window.parent().unwrap()).unwrap();
        let script = format!(
            "#!/bin/sh\nexport LAUNCH_ROLE='{role}' LAUNCH_VERSION={version} LAUNCH_ARGS=\"$*\"\n\
             exec '{}' --exact {HERE} --nocapture\n",
            std::env::current_exe().unwrap().display()
        );
        fs::write(&window, script).unwrap();
        fs::set_permissions(&window, fs::Permissions::from_mode(0o755)).unwrap();
        make::release(
            &release,
            version,
            &platform(),
            vec![],
            &self.dir.join("key"),
        )
        .unwrap();
        let yes = crate::approval(&fs::read(release.join("release.json")).unwrap());
        self.updater()
            .install(from_folder(&release), &yes, |_| Ok(()), now())
            .unwrap();
    }

    fn launch(&self, options: &[&str]) -> Launch {
        let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
        let patience = Patience {
            again: Duration::from_secs(20),
            trial: Duration::from_secs(20),
            start: Duration::from_secs(20),
        };
        launch(&self.dir, Some(&self.updater()), &options, &patience, now).unwrap()
    }

    fn log(&self) -> String {
        fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }

    /// Let the version with the window end, and wait for it.
    fn close(&self) {
        fs::write(self.dir.join("close"), "").unwrap();
        assert!(
            window_lock(&self.dir, Duration::from_secs(20))
                .unwrap()
                .is_some()
        );
        fs::remove_file(self.dir.join("close")).unwrap();
    }

    fn note(&self) -> String {
        let state = self.updater().state().unwrap().unwrap();
        state.last.unwrap().note
    }
}

fn updater(dir: &Path, version: &str, inside: bool, key: [u8; 32]) -> Updater {
    Updater::with_key(dir, &dir.join("updates"), true, inside, version, key).unwrap()
}

/// Not a test by itself: the installed versions of the other tests run this.
#[test]
fn acts_as_an_installed_version() {
    let (Ok(role), Ok(version)) = (
        std::env::var("LAUNCH_ROLE"),
        std::env::var("LAUNCH_VERSION"),
    ) else {
        return;
    };
    let home = crate::home().unwrap();
    let key = fs::read(home.join("public")).unwrap().try_into().unwrap();
    let args = std::env::var("LAUNCH_ARGS").unwrap();
    let mut log = fs::read_to_string(home.join("log")).unwrap_or_default();
    log += &format!("{version} {role} {args}\n");
    fs::write(home.join("log"), log).unwrap();
    assert!(std::env::var_os(BASE).is_some());
    match role.as_str() {
        "crashes" => std::process::abort(),
        "hangs" => std::thread::sleep(Duration::from_secs(600)),
        "is closed early" => std::process::exit(0),
        _ => {
            let window = window_lock(&home, Duration::from_secs(10))
                .unwrap()
                .unwrap();
            updater(&home, &version, true, key).works().unwrap();
            while !home.join("close").exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(window);
        }
    }
}

#[test]
fn without_updates_the_program_shows_its_own_window_once() {
    let lab = Lab::new("own");
    let first = launch(&lab.dir, None, &[], &Patience::default(), now).unwrap();
    assert!(matches!(first, Launch::Here(_)));
    assert!(!asked_to_show(&lab.dir));
    assert!(matches!(lab.launch(&[]), Launch::Elsewhere));
    assert!(asked_to_show(&lab.dir) && !asked_to_show(&lab.dir));
    // A restart waits until the first one has ended.
    let ends = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(first);
    });
    assert!(matches!(lab.launch(&[AGAIN]), Launch::Here(_)));
    ends.join().unwrap();
}

#[test]
fn hands_over_to_a_version_that_works() {
    let lab = Lab::new("works");
    lab.install("0.2.0", "works");
    assert!(matches!(lab.launch(&[HIDDEN, "--else"]), Launch::Elsewhere));
    let state = lab.updater().state().unwrap().unwrap();
    assert_eq!(state.trial, Trial::Passed);
    assert_eq!(lab.log(), "0.2.0 works --started --hidden\n");
    // A second start only shows the window.
    assert!(matches!(lab.launch(&[]), Launch::Elsewhere));
    assert!(asked_to_show(&lab.dir));
    lab.close();
    assert!(matches!(lab.launch(&[]), Launch::Elsewhere));
    assert_eq!(lab.log().lines().count(), 2);
    lab.close();
}

#[test]
fn goes_back_by_itself_from_a_version_that_crashes() {
    let lab = Lab::new("crashes");
    lab.install("0.2.0", "works");
    lab.launch(&[]);
    lab.close();
    lab.install("0.3.0", "crashes");
    assert!(matches!(lab.launch(&[]), Launch::Elsewhere));
    let log = lab.log();
    let last: Vec<_> = log.lines().skip(1).collect();
    assert_eq!(last, ["0.3.0 crashes --started", "0.2.0 works --started"]);
    assert_eq!(
        lab.note(),
        "Version 0.3.0 ended with an error when it started, so version 0.2.0 is used again"
    );
    lab.close();
}

#[test]
fn goes_back_to_the_program_put_there_by_hand() {
    let lab = Lab::new("hangs");
    lab.install("0.2.0", "hangs");
    let patience = Patience {
        trial: Duration::from_secs(3),
        ..Patience::default()
    };
    let now_here = launch(&lab.dir, Some(&lab.updater()), &[], &patience, now).unwrap();
    assert!(matches!(now_here, Launch::Here(_)));
    assert!(lab.note().contains("did not report that it works"));
}

#[test]
fn a_version_closed_early_gets_another_chance() {
    let lab = Lab::new("early");
    lab.install("0.2.0", "is closed early");
    for n in 1..3 {
        assert!(matches!(lab.launch(&[]), Launch::Elsewhere));
        assert_eq!(lab.log().lines().count(), n);
    }
    assert_eq!(lab.updater().state().unwrap().unwrap().trial, Trial::New);
}

#[test]
fn a_program_that_is_not_langrad_does_not_pass() {
    let lab = Lab::new("starts");
    let files = lab.dir.join("files");
    let window = window_program(&files);
    fs::create_dir_all(window.parent().unwrap()).unwrap();
    let write = |path: &Path, text: &str| {
        fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    let try_it = |n: u32| {
        let scratch = lab.dir.join(format!("scratch{n}"));
        let e = starts(&files, "0.2.0", &scratch, Duration::from_secs(5));
        format!("{:#}", e.unwrap_err())
    };
    assert!(try_it(1).contains("starting langrad-window"));
    write(&window, "echo langrad-window 0.2.0");
    let engine = engine_program(&window);
    write(&engine, "echo langrad 0.1.9");
    assert!(try_it(2).contains("not version 0.2.0"));
    write(
        &engine,
        "[ \"$1\" = --version ] && echo langrad 0.2.0 || exit 1",
    );
    assert!(try_it(3).contains("does not open its page"));
    write(
        &engine,
        "[ \"$1\" = --version ] && echo langrad 0.2.0 || echo at http://127.0.0.1:1/#k",
    );
    assert!(try_it(4).contains("does not answer"));
}

#[test]
fn a_planned_program_outlives_its_version() {
    let root = std::env::temp_dir().join(format!("langrad-lasting-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let files = root.join("versions/1.2.3/files");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(root.join("state.json"), "{}").unwrap();
    std::fs::write(files.join("langrad"), "").unwrap();
    let lasting = lasting(&files.join("langrad"));
    let other = root.join("langrad");
    let same = super::lasting(&other);
    std::fs::remove_dir_all(&root).unwrap();
    assert!(lasting.ends_with("current/langrad"), "{lasting:?}");
    assert_eq!(same, other);
}

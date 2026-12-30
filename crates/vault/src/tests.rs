use super::*;
use learn::{Corrections, New, chats::Chats, chats::Exchange, versions::Workers};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    sync::atomic::{AtomicU32, Ordering},
};

const PASS: &str = "test only: four plain words";
const PASS2: &str = "test only: other plain words";

/// A folder for one test with `a`, `b` (homes) and `cloud` in it.
struct Place(PathBuf);

impl Place {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("vault-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("cloud")).unwrap();
        fs::create_dir_all(p.join("a")).unwrap();
        Self(p)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn dir(&self) -> PathBuf {
        self.at("cloud").join(FOLDER)
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir().join(format!("{id}{END}"))
    }

    /// Everything in the test folder but the backup and lock files
    fn names(&self) -> Vec<String> {
        let mut all: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        all.sort();
        all
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn say(home: &Path, text: &str) {
    Chats::open(home).unwrap().remember("dev", text).unwrap();
}

fn notes(home: &Path) -> Vec<String> {
    let notes = Chats::open(home).unwrap().notes().unwrap();
    let mut all: Vec<_> = notes.into_iter().map(|n| n.text).collect();
    all.sort();
    all
}

fn fill(home: &Path) {
    say(home, "note one");
    let mut chats = Chats::open(home).unwrap();
    let e = Exchange {
        question: "test question".into(),
        answer: "test answer".into(),
    };
    chats.start("dev", &e).unwrap();
    let c = New {
        prompt: "What is 2 + 2?".into(),
        wrong: "5".into(),
        right: "4".into(),
        ..New::default()
    };
    Corrections::open(home).unwrap().add(&c).unwrap();
    let mut w = Workers::open(home).unwrap();
    w.create("dev", "tiny").unwrap();
    let trained = home.join("trained");
    // Longer than two chunks
    fs::write(&trained, vec![7; 2 * crypt::CHUNK + 5]).unwrap();
    w.add("dev", &trained, "test add-on").unwrap();
    w.keep("dev", 1).unwrap();
    fs::write(home.join("language"), "de").unwrap();
    fs::write(home.join("activity.db"), "stays here").unwrap();
    let model = home.join("models/tiny");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("weights"), "stays here").unwrap();
    fs::write(
        model.join("manifest.json"),
        r#"{"name":"tiny","license":"test","source":"test source","revision":"r1",
            "files":[{"path":"weights","size":10,"sha256":"aa"}]}"#,
    )
    .unwrap();
}

/// Home `a` with data and a backup that has one snapshot
fn setup() -> (Place, Vault, String, Zeroizing<String>) {
    let p = Place::new();
    fill(&p.at("a"));
    let code = create(&p.at("a"), &p.at("cloud"), PASS, "first", 100).unwrap();
    let mut v = Vault::open(&p.at("a")).unwrap();
    let id = v.snapshot(200).unwrap().id;
    (p, v, id, code)
}

fn error<T>(r: Result<T>) -> String {
    format!("{:#}", r.err().expect("this must be refused"))
}

fn change(path: &Path, at: i64) {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let from = if at < 0 {
        SeekFrom::End(at)
    } else {
        SeekFrom::Start(at as u64)
    };
    let mut b = [0];
    f.seek(from).unwrap();
    f.read_exact(&mut b).unwrap();
    f.seek(from).unwrap();
    f.write_all(&[b[0] ^ 1]).unwrap();
}

/// Where the encrypted chunks begin
fn body_start(raw: &[u8]) -> usize {
    let mark = b"LANGRAD BACKUP 1\n".len();
    mark + 4 + u32::from_be_bytes(raw[mark..mark + 4].try_into().unwrap()) as usize
}

fn copy_all(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

#[test]
fn everything_comes_back_on_a_second_computer() {
    let (p, v, id, code) = setup();
    let before = v.history().unwrap();
    assert_eq!(before.snapshots.len(), 1);
    assert_eq!(before.newest, std::slice::from_ref(&id));
    assert!(!before.is_conflict());
    let info = &before.snapshots[0].info;
    assert_eq!((info.time, info.number, info.files), (200, 1, 6));
    assert_eq!(info.models[0].name, "tiny");
    assert_eq!(info.models[0].files[0].sha256, "aa");

    for (secret, to) in [
        (Secret::Passphrase(PASS), "b"),
        (
            Secret::Recovery(&code.to_lowercase().replace('-', " ")),
            "c",
        ),
    ] {
        let to = p.at(to);
        let done = restore(&p.at("cloud"), &secret, &id, &to).unwrap();
        assert_eq!(done.files.len(), 6);
        assert_eq!(notes(&to), ["note one"]);
        assert_eq!(Chats::open(&to).unwrap().list("").unwrap().len(), 1);
        assert_eq!(Corrections::open(&to).unwrap().list().unwrap().len(), 1);
        let active = Workers::open(&to).unwrap().active("dev").unwrap();
        assert_eq!((active.number, active.damaged), (1, vec![]));
        assert_eq!(fs::read_to_string(to.join("language")).unwrap(), "de");
        assert!(!to.join("models").exists(), "models are not backed up");
        assert!(!to.join("activity.db").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&to), 0o700);
            assert_eq!(mode(&to.join("workers/dev")), 0o700);
            assert_eq!(mode(&to.join("workers/dev/1.safetensors")), 0o600);
        }
    }
    assert_eq!(p.names(), ["a", "b", "c", "cloud"], "nothing left over");
}

#[test]
fn nothing_readable_is_in_the_backup() {
    let (p, _v, id, code) = setup();
    for e in fs::read_dir(p.dir()).unwrap() {
        let raw = fs::read(e.unwrap().path()).unwrap();
        let has = |s: &str| raw.windows(s.len()).any(|w| w == s.as_bytes());
        for secret in ["note one", "test question", "first", "tiny", "SQLite", PASS] {
            assert!(!has(secret), "{secret}");
        }
        assert!(!has(&code));
    }
    assert!(p.file(&id).exists());
}

#[test]
fn the_store_opens_without_a_backup_and_keeps_one() {
    let p = Place::new();
    let empty = p.at("empty");
    open_store(&empty).unwrap();
    open_store(&empty).unwrap();
    assert!(empty.join("vault.db").exists());
    assert!(!Vault::is_set_up(&empty).unwrap());

    let (p, v, ..) = setup();
    let (home, folder) = (v.home.clone(), v.folder().unwrap());
    drop(v);
    open_store(&home).unwrap();
    assert_eq!(Vault::open(&home).unwrap().folder().unwrap(), folder);
    drop(p);
}

#[test]
fn nothing_happens_before_it_is_set_up() {
    let p = Place::new();
    assert!(!Vault::is_set_up(&p.at("a")).unwrap());
    assert!(!p.at("a").join("vault.db").exists());
    assert!(error(Vault::open(&p.at("a"))).contains("no backup is set up"));
    let make = |home: &str, folder: &str, pass: &str| {
        create(&p.at(home), &p.at(folder), pass, "test", 1).map(|_| ())
    };
    assert!(error(make("a", "cloud", "short")).contains("at least 12"));
    assert!(error(make("a", "cloud", "aaaaaaaaaaaaaaaa")).contains("repeats"));
    assert!(error(make("a", "nowhere", PASS)).contains("not found"));
    assert!(error(make("a", "a", PASS)).contains("outside"));
    assert!(!p.dir().exists());
    make("a", "cloud", PASS).unwrap();
    assert!(error(make("a", "cloud", PASS)).contains("already has a backup"));
    fs::create_dir(p.at("b")).unwrap();
    assert!(error(make("b", "cloud", PASS)).contains("already a backup in this folder"));
    let mut v = Vault::open(&p.at("a")).unwrap();
    assert!(error(v.snapshot(2)).contains("nothing to back up"));
}

#[test]
fn a_wrong_secret_writes_nothing() {
    let (p, _v, id, code) = setup();
    let cloud = p.at("cloud");
    let mut typo = code.to_string();
    let last = if typo.ends_with('0') { "1" } else { "0" };
    typo.replace_range(typo.len() - 1.., last);
    let other = crypt::new_recovery_code().unwrap();
    for (secret, why) in [
        (
            Secret::Passphrase("a wrong passphrase"),
            "passphrase is wrong",
        ),
        (Secret::Recovery(&typo), "typing mistake"),
        (Secret::Recovery("1234"), "9 groups"),
        (Secret::Recovery(&other), "not the newest"),
    ] {
        assert!(error(restore(&cloud, &secret, &id, &p.at("b"))).contains(why));
        assert!(error(look(&cloud, &secret)).contains(why));
        assert!(error(enrol(&p.at("b"), &cloud, &secret, "second", 1)).contains(why));
    }
    assert_eq!(p.names(), ["a", "cloud"]);
}

#[test]
fn changed_data_is_refused_and_nothing_is_written() {
    let (p, v, id, _) = setup();
    let file = p.file(&id);
    let good = fs::read(&file).unwrap();
    let start = body_start(&good);
    let chunk = crypt::CHUNK + 16;
    let refuse = |raw: &[u8], what: &str| {
        fs::write(&file, raw).unwrap();
        for r in [
            v.restore(&id, &p.at("b"), true),
            restore(&p.at("cloud"), &Secret::Passphrase(PASS), &id, &p.at("b")),
        ] {
            assert!(r.is_err(), "{what}");
        }
        assert!(v.check(&id).is_err(), "{what}");
        assert_eq!(p.names(), ["a", "cloud"], "{what}");
    };
    for at in [
        0,
        18,
        30,
        start / 2,
        start - 3,
        start,
        start + chunk,
        good.len() - 1,
    ] {
        let mut raw = good.clone();
        raw[at] ^= 1;
        refuse(&raw, &format!("byte {at} of {}", good.len()));
    }
    refuse(&good[..good.len() - 1], "one byte short");
    refuse(&good[..start + chunk], "cut off after a chunk");
    refuse(&good[..start], "no contents");
    refuse(&good[..start - 1], "half a header");
    refuse(&[], "empty");
    refuse(&[&good[..], b"x"].concat(), "added byte");
    refuse(
        &[&good[..], &good[start..start + chunk]].concat(),
        "added chunk",
    );
    let (a, b) = (start + chunk, start + 2 * chunk);
    let moved = [&good[..start], &good[a..b], &good[start..a], &good[b..]].concat();
    refuse(&moved, "exchanged chunks");
    refuse(&[&good[..start], &good[a..]].concat(), "left out chunk");
    // A length that would need far too much memory
    let mut raw = good.clone();
    raw[17..21].fill(0xff);
    refuse(&raw, "huge header");
    fs::write(&file, &good).unwrap();
    v.restore(&id, &p.at("b"), false).unwrap();
}

#[test]
fn snapshots_cannot_be_exchanged() {
    let (p, mut v, one, _) = setup();
    say(&p.at("a"), "note two");
    let two = v.snapshot(300).unwrap().id;
    let (raw1, raw2) = (
        fs::read(p.file(&one)).unwrap(),
        fs::read(p.file(&two)).unwrap(),
    );
    // The older one in place of the newer
    fs::write(p.file(&two), &raw1).unwrap();
    assert!(error(v.restore(&two, &p.at("b"), true)).contains("exchanged"));
    // The older contents behind the newer header
    let mixed = [&raw2[..body_start(&raw2)], &raw1[body_start(&raw1)..]].concat();
    fs::write(p.file(&two), mixed).unwrap();
    assert!(v.restore(&two, &p.at("b"), true).is_err());
    // The older one with only its id changed
    let mut text = raw1.clone();
    let at = raw1.windows(32).position(|w| w == one.as_bytes()).unwrap();
    text[at..at + 32].copy_from_slice(two.as_bytes());
    fs::write(p.file(&two), text).unwrap();
    assert!(v.restore(&two, &p.at("b"), true).is_err());
    let h = v.history().unwrap();
    assert_eq!((h.snapshots.len(), h.refused.len()), (1, 1));
    // From another backup
    let (q, _w, other, _) = setup();
    fs::copy(q.file(&other), p.file(&other)).unwrap();
    assert!(v.restore(&other, &p.at("b"), true).is_err());
    assert!(!p.at("b").exists());
}

#[test]
fn an_older_folder_is_noticed() {
    let (p, mut v, one, _) = setup();
    copy_all(&p.dir(), &p.at("old"));
    say(&p.at("a"), "note two");
    let two = v.snapshot(300).unwrap().id;
    copy_all(&p.at("old"), &p.dir());
    let h = v.history().unwrap();
    assert_eq!((h.snapshots.len(), h.missing), (1, vec![two.clone()]));
    let refused = error(v.restore(&one, &p.at("b"), false));
    assert!(refused.contains("older copy"), "{refused}");
    assert!(!p.at("b").exists());
    v.restore(&one, &p.at("b"), true).unwrap();
    // An older key file is refused in every way.
    say(&p.at("a"), "note three");
    let three = v.snapshot(400).unwrap();
    assert_eq!(three.info.number, 3, "numbers are not used again");
    v.delete(&one).unwrap();
    copy_all(&p.at("old"), &p.dir());
    assert!(error(v.history()).contains("older than"));
    assert!(error(v.snapshot(500)).contains("older than"));
    assert!(error(v.restore(&one, &p.at("c"), true)).contains("older than"));
    let again = enrol(
        &p.at("a"),
        &p.at("cloud"),
        &Secret::Passphrase(PASS),
        "x",
        1,
    );
    assert!(error(again).contains("older than"));
}

#[test]
fn a_changed_key_file_is_refused() {
    let (p, v, id, _) = setup();
    let path = p.dir().join("keys.json");
    let good = fs::read_to_string(&path).unwrap();
    let ring: serde_json::Value = serde_json::from_str(&good).unwrap();
    for (field, value) in [
        ("rounds", serde_json::json!(1)),
        ("rounds", serde_json::json!(4_000_000_000_u32)),
        ("rounds", serde_json::json!(600_001)),
        ("salt", serde_json::json!("00")),
        ("vault", serde_json::json!("0".repeat(32))),
        ("generation", serde_json::json!(2)),
        ("by_passphrase", ring["by_recovery"].clone()),
    ] {
        let mut bad = ring.clone();
        bad[field] = value;
        fs::write(&path, bad.to_string()).unwrap();
        let r = restore(&p.at("cloud"), &Secret::Passphrase(PASS), &id, &p.at("b"));
        assert!(r.is_err(), "{field}");
    }
    for (field, value) in [
        ("revision", serde_json::json!(9)),
        ("body", ring["by_recovery"].clone()),
    ] {
        let mut bad = ring.clone();
        bad[field] = value;
        fs::write(&path, bad.to_string()).unwrap();
        assert!(error(v.history()).contains("changed or damaged"), "{field}");
    }
    assert!(!p.at("b").exists());
    // Losing one of the two files is harmless.
    fs::remove_file(&path).unwrap();
    assert_eq!(v.history().unwrap().snapshots.len(), 1);
    fs::write(&path, &good[..50]).unwrap();
    assert_eq!(v.history().unwrap().snapshots.len(), 1);
}

#[test]
fn restoring_never_touches_what_exists() {
    let (p, v, id, _) = setup();
    let to = p.at("b");
    fs::create_dir(&to).unwrap();
    assert!(error(v.restore(&id, &to, false)).contains("already exists"));
    fs::remove_dir(&to).unwrap();
    fs::write(&to, "mine").unwrap();
    assert!(v.restore(&id, &to, false).is_err());
    assert_eq!(fs::read_to_string(&to).unwrap(), "mine");
    assert!(v.restore(&id, &p.at("a"), false).is_err());
    assert!(v.restore(&id, &p.at("no/where"), false).is_err());
    assert!(v.restore(&id, &p.dir().join("x"), false).is_err());
    assert!(v.restore(&id, &p.at("x").join(".."), false).is_err());
    #[cfg(unix)]
    {
        // A link that leads nowhere yet
        std::os::unix::fs::symlink(p.at("target"), p.at("link")).unwrap();
        assert!(v.restore(&id, &p.at("link"), false).is_err());
        assert!(!p.at("target").exists());
    }
    for bad in ["", "../a", "keys", &id[..31], &id.to_uppercase()] {
        assert!(v.restore(bad, &p.at("c"), false).is_err(), "{bad:?}");
    }
    assert!(!p.at("c").exists());
}

#[test]
fn hostile_names_and_lists_are_refused() {
    let p = Place::new();
    let key = crypt::new_key().unwrap();
    let id = crypt::new_id().unwrap();
    let info = Info {
        number: 1,
        time: 1,
        device: id.clone(),
        parents: vec![],
        files: 1,
        bytes: 1,
        content: String::new(),
        models: vec![],
        skipped: vec![],
    };
    let entry = |path: &str| {
        let (size, sha256) = home::digest(&b"x"[..]).unwrap();
        let e = Entry {
            path: path.into(),
            size,
            sha256,
        };
        (e, home::Bytes::Memory(Zeroizing::new(b"x".to_vec())))
    };
    let attempt = |paths: &[&str]| {
        let all = home::Collected {
            files: paths.iter().map(|n| entry(n)).collect(),
            ..Default::default()
        };
        let path = p.at("made");
        let out = File::create(&path).unwrap();
        file::write(out, (&id, &id, 1), &key, &info, &all).unwrap();
        file::Snapshot::open(File::open(&path).unwrap())
            .unwrap()
            .read(&key, |_| Ok(None))
    };
    attempt(&["chats.db", "workers/dev/1.safetensors"]).unwrap();
    for bad in [
        "../chats.db",
        "/chats.db",
        "./chats.db",
        "chats.db/",
        "a/../chats.db",
        "..",
        "",
        "vault.db",
        "models/x",
        "workers/../1.safetensors",
        "workers//1.safetensors",
        "workers/dev/0.safetensors",
        "workers/dev/01.safetensors",
        "workers/dev/.safetensors",
        "workers/dev/..safetensors",
        "workers/dev/1.safetensors/x",
        "workers/dev/reports/x.json",
        "workers\\dev\\1.safetensors",
        "chats.db\0",
    ] {
        assert!(error(attempt(&[bad])).contains("not allowed"), "{bad:?}");
    }
    assert!(error(attempt(&["chats.db", "chats.db"])).contains("twice"));
}

#[test]
#[cfg(unix)]
fn links_are_not_followed() {
    use std::os::unix::fs::symlink;
    let (p, mut v, id, _) = setup();
    fs::write(p.at("outside"), "not part of it").unwrap();
    fs::remove_file(p.at("a/language")).unwrap();
    symlink(p.at("outside"), p.at("a/language")).unwrap();
    assert!(error(v.snapshot(300)).contains("link"));
    fs::remove_file(p.at("a/language")).unwrap();
    fs::rename(p.file(&id), p.at("moved")).unwrap();
    symlink(p.at("moved"), p.file(&id)).unwrap();
    assert!(error(v.restore(&id, &p.at("b"), true)).contains("link"));
    assert!(!p.at("b").exists());
}

#[test]
fn changes_on_two_computers_are_both_kept() {
    let (p, mut a, base, _) = setup();
    let cloud = p.at("cloud");
    restore(&cloud, &Secret::Passphrase(PASS), &base, &p.at("b")).unwrap();
    let mut b = enrol(&p.at("b"), &cloud, &Secret::Passphrase(PASS), "second", 250).unwrap();
    assert_eq!(b.devices().unwrap().len(), 2);
    say(&p.at("a"), "from a");
    say(&p.at("b"), "from b");
    let from_a = a.snapshot(300).unwrap();
    let from_b = b.snapshot(301).unwrap();
    assert_eq!(from_a.info.parents, std::slice::from_ref(&base));
    assert_eq!(from_b.info.parents, std::slice::from_ref(&base));
    assert_eq!(from_b.device_name, "second");
    let h = a.history().unwrap();
    assert!(h.is_conflict());
    assert_eq!(h.newest, [from_b.id.clone(), from_a.id.clone()]);
    a.restore(&from_a.id, &p.at("ra"), false).unwrap();
    a.restore(&from_b.id, &p.at("rb"), false).unwrap();
    assert_eq!(notes(&p.at("ra")), ["from a", "note one"]);
    assert_eq!(notes(&p.at("rb")), ["from b", "note one"]);

    // The person takes over what they want and settles it.
    say(&p.at("a"), "from b");
    assert!(error(a.settle(&base)).contains("newest"));
    a.settle(&from_b.id).unwrap();
    a.settle(&from_b.id).unwrap();
    let both = a.snapshot(400).unwrap();
    assert_eq!(both.info.parents.len(), 2);
    let h = b.history().unwrap();
    assert_eq!(h.newest, std::slice::from_ref(&both.id));
    // Without news no further snapshot is made.
    assert_eq!(a.snapshot(500).unwrap(), both);
    assert_eq!(a.history().unwrap().snapshots.len(), 4);
}

#[test]
fn a_removed_computer_is_shut_out() {
    let (p, mut a, first, code) = setup();
    let cloud = p.at("cloud");
    restore(&cloud, &Secret::Passphrase(PASS), &first, &p.at("b")).unwrap();
    let mut b = enrol(&p.at("b"), &cloud, &Secret::Passphrase(PASS), "second", 250).unwrap();
    say(&p.at("b"), "from b");
    let from_b = b.snapshot(260).unwrap().id;
    let gone = b.device().unwrap();
    let me = a.device().unwrap();

    let pass = Secret::Passphrase(PASS);
    assert!(error(a.remove_device(&pass, &gone, PASS, 300)).contains("different"));
    assert!(error(a.remove_device(&pass, &me, PASS2, 300)).contains("you are using"));
    let wrong = Secret::Passphrase("a wrong passphrase");
    assert!(error(a.remove_device(&wrong, &gone, PASS2, 300)).contains("wrong"));
    assert!(error(a.remove_device(&pass, "nobody", PASS2, 300)).contains("not on the list"));
    let new_code = a.remove_device(&pass, &gone, PASS2, 300).unwrap();
    let again = a.remove_device(&Secret::Passphrase(PASS2), &gone, PASS, 301);
    assert!(error(again).contains("already removed"));

    assert!(error(b.history()).contains("removed"));
    assert!(error(b.snapshot(310)).contains("removed"));
    assert!(error(b.restore(&first, &p.at("c"), true)).contains("removed"));
    for old in [Secret::Passphrase(PASS), Secret::Recovery(&code)] {
        assert!(enrol(&p.at("b"), &cloud, &old, "second", 320).is_err());
    }

    // It still knows the old key and can write to the folder.
    let old_key = here(&b.db).unwrap().unwrap().key;
    let vault = here(&b.db).unwrap().unwrap().vault;
    let all = home::collect(&p.at("b")).unwrap();
    let make = |id: &str, info: &Info, generation| {
        let _ = fs::remove_file(p.file(id));
        let out = File::create(p.file(id)).unwrap();
        file::write(out, (&vault, id, generation), &old_key, info, &all).unwrap();
    };
    let info = a.history().unwrap().snapshots[0].info.clone();
    let forged = crypt::new_id().unwrap();
    for generation in [1, 2] {
        make(&forged, &info, generation);
        assert!(a.restore(&forged, &p.at("c"), true).is_err());
        assert_eq!(a.history().unwrap().refused.len(), 1);
    }
    let good = fs::read(p.file(&from_b)).unwrap();
    make(&from_b, &info, 1);
    assert!(error(a.restore(&from_b, &p.at("c"), true)).contains("was changed"));
    fs::write(p.file(&from_b), good).unwrap();

    // What was made before stays usable, with the new passphrase or code.
    say(&p.at("a"), "after");
    let after = a.snapshot(400).unwrap().id;
    let new = Secret::Passphrase(PASS2);
    restore(&cloud, &new, &first, &p.at("c")).unwrap();
    restore(&cloud, &Secret::Recovery(&new_code), &from_b, &p.at("d")).unwrap();
    restore(&cloud, &new, &after, &p.at("e")).unwrap();
    assert_eq!(notes(&p.at("e")), ["after", "note one"]);
    // Whoever knows the new passphrase may join, but as a new computer.
    let b = enrol(&p.at("b"), &cloud, &new, "second", 500).unwrap();
    assert_ne!(b.device().unwrap(), gone);
    assert!(REMOVAL_NOTE.contains("cannot take back"));
}

#[test]
fn a_new_passphrase_is_entered_once_on_other_computers() {
    let (p, mut a, id, code) = setup();
    let cloud = p.at("cloud");
    let b = enrol(&p.at("b"), &cloud, &Secret::Recovery(&code), "second", 250).unwrap();
    let was = b.device().unwrap();
    a.change_passphrase(&Secret::Recovery(&code), PASS2)
        .unwrap();
    assert!(error(b.history()).contains("enter the new passphrase"));
    let b = enrol(
        &p.at("b"),
        &cloud,
        &Secret::Passphrase(PASS2),
        "second",
        300,
    )
    .unwrap();
    assert_eq!(b.device().unwrap(), was);
    assert_eq!(b.devices().unwrap().len(), 2);
    b.check(&id).unwrap();
    // A second change keeps what is two keys old.
    a.change_passphrase(&Secret::Passphrase(PASS2), PASS)
        .unwrap();
    a.restore(&id, &p.at("c"), false).unwrap();
    b.leave().unwrap();
    assert!(!Vault::is_set_up(&p.at("b")).unwrap());
}

#[test]
fn deleting_is_final_and_keeps_the_line() {
    let (p, mut v, one, _) = setup();
    say(&p.at("a"), "two");
    let two = v.snapshot(300).unwrap().id;
    say(&p.at("a"), "three");
    let three = v.snapshot(400).unwrap().id;
    let raw = fs::read(p.file(&two)).unwrap();
    v.delete(&two).unwrap();
    v.delete(&two).unwrap();
    assert!(!p.file(&two).exists());
    let h = v.history().unwrap();
    assert_eq!(
        h.newest,
        std::slice::from_ref(&three),
        "one continues three through two"
    );
    assert_eq!((h.snapshots.len(), h.missing.len()), (2, 0));
    // A sync program that brings it back changes nothing.
    fs::write(p.file(&two), raw).unwrap();
    assert_eq!(v.history().unwrap(), h);
    assert!(error(v.restore(&two, &p.at("b"), true)).contains("deleted"));
    v.delete(&three).unwrap();
    assert_eq!(v.history().unwrap().newest, [one]);
    assert!(error(v.delete(&crypt::new_id().unwrap())).contains("no such"));
    // The deleted one is not returned as unchanged.
    let four = v.snapshot(500).unwrap();
    assert_eq!(four.info.number, 4);
}

#[test]
fn a_stop_between_steps_is_repaired() {
    let (p, mut v, one, _) = setup();
    let device = v.device().unwrap();
    // Stopped while writing: a partial file is left.
    let partial = p.dir().join(format!("{device}.partial"));
    fs::write(&partial, "half").unwrap();
    // Stopped after the file was named, before it was noted here.
    say(&p.at("a"), "two");
    let two = v.snapshot(300).unwrap().id;
    assert!(!partial.exists());
    v.db.execute("DELETE FROM seen WHERE id = ?1", [&two])
        .unwrap();
    v.db.execute("UPDATE base SET id = ?1", [&one]).unwrap();
    say(&p.at("a"), "three");
    let three = v.snapshot(400).unwrap();
    assert_eq!(three.info.number, 3);
    assert!(three.info.parents.contains(&two));
    assert!(!v.history().unwrap().is_conflict());
    // Stopped after the key file was written, before this computer noted it.
    let known = here(&v.db).unwrap().unwrap();
    v.change_passphrase(&Secret::Passphrase(PASS), PASS2)
        .unwrap();
    v.db.execute(
        "UPDATE here SET key = ?1, generation = ?2, revision = ?3",
        params![&known.key[..], known.generation, known.revision],
    )
    .unwrap();
    assert!(error(v.history()).contains("new passphrase"));
    let v = enrol(
        &p.at("a"),
        &p.at("cloud"),
        &Secret::Passphrase(PASS2),
        "x",
        1,
    )
    .unwrap();
    assert_eq!(v.device().unwrap(), device);
    // A killed restore left readable data; the next one erases it.
    let left = p.at(&format!(".b.restoring-{}", crypt::new_id().unwrap()));
    fs::create_dir(&left).unwrap();
    v.restore(&one, &p.at("b"), false).unwrap();
    assert!(!left.exists());
}

#[test]
fn a_database_in_use_is_copied_whole() {
    let (p, mut v, _, _) = setup();
    let home = p.at("a");
    let db = learn::open_private(
        &home.join("watch.db"),
        &["CREATE TABLE pair (a INTEGER, b INTEGER); INSERT INTO pair VALUES (0, 0);"],
    )
    .unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let db = Connection::open(home.join("watch.db")).unwrap();
            db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
            while !stop.load(Ordering::Relaxed) {
                db.execute_batch(
                    "BEGIN IMMEDIATE; UPDATE pair SET a = a + 1;
                     UPDATE pair SET b = b + 1; COMMIT;",
                )
                .unwrap();
            }
        });
        for n in 0..5 {
            let id = v.snapshot(300 + n).unwrap().id;
            let to = p.at(&format!("r{n}"));
            v.restore(&id, &to, false).unwrap();
            let copy = Connection::open(to.join("watch.db")).unwrap();
            let same: bool = copy
                .query_row("SELECT a = b FROM pair", [], |r| r.get(0))
                .unwrap();
            assert!(same);
        }
        stop.store(true, Ordering::Relaxed);
    });
    // What is not finished is not in the snapshot.
    db.execute_batch("BEGIN IMMEDIATE; UPDATE pair SET a = -1;")
        .unwrap();
    let id = v.snapshot(400).unwrap().id;
    db.execute_batch("ROLLBACK").unwrap();
    v.restore(&id, &p.at("r"), false).unwrap();
    let copy = Connection::open(p.at("r").join("watch.db")).unwrap();
    let a: i64 = copy
        .query_row("SELECT a FROM pair", [], |r| r.get(0))
        .unwrap();
    assert!(a >= 0);
}

#[test]
fn damaged_data_does_not_become_a_backup() {
    let (p, mut v, _, _) = setup();
    let add_on = p.at("a/workers/dev/1.safetensors");
    change(&add_on, 9);
    let s = v.snapshot(300).unwrap();
    assert_eq!(s.info.skipped, ["workers/dev/1.safetensors"]);
    // The first page, which every reader needs
    let mut f = fs::OpenOptions::new()
        .write(true)
        .open(p.at("a/chats.db"))
        .unwrap();
    f.seek(SeekFrom::Start(100)).unwrap();
    f.write_all(&[0xff; 200]).unwrap();
    drop(f);
    assert!(error(v.snapshot(400)).contains("chats.db"));
    assert_eq!(v.history().unwrap().snapshots.len(), 2);
}

#[test]
fn a_damaged_last_snapshot_is_made_again() {
    let (p, mut v, one, _) = setup();
    assert_eq!(v.snapshot(300).unwrap().id, one);
    change(&p.file(&one), -30);
    let two = v.snapshot(400).unwrap();
    assert_ne!(two.id, one);
    v.check(&two.id).unwrap();
}

#[test]
fn two_programs_do_not_disturb_each_other() {
    let (p, v, one, _) = setup();
    drop(v);
    let held = lock(&p.dir()).unwrap();
    let mut v = Vault::open(&p.at("a")).unwrap();
    assert!(error(v.snapshot(1)).contains("try again"));
    assert!(error(v.delete(&one)).contains("try again"));
    drop(held);
    say(&p.at("a"), "two");
    let made: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4)
            .map(|n| {
                let home = p.at("a");
                s.spawn(move || Vault::open(&home).unwrap().snapshot(300 + n))
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let ids: BTreeSet<_> = made.iter().flatten().map(|s| s.id.clone()).collect();
    assert_eq!(ids.len(), 1, "all that ran made or found the same one");
    assert_eq!(v.history().unwrap().snapshots.len(), 2);
    // Several restores to one name: exactly one folder, whole.
    let done: usize = std::thread::scope(|s| {
        let all: Vec<_> = (0..3)
            .map(|_| {
                let (home, to, one) = (p.at("a"), p.at("b"), one.clone());
                s.spawn(move || Vault::open(&home).unwrap().restore(&one, &to, false))
            })
            .collect();
        all.into_iter()
            .map(|t| usize::from(t.join().unwrap().is_ok()))
            .sum()
    });
    assert_eq!(done, 1);
    assert_eq!(notes(&p.at("b")), ["note one"]);
    assert_eq!(p.names(), ["a", "b", "cloud"]);
}

#[test]
fn recovery_codes_forgive_only_look_alikes() {
    let code = crypt::new_recovery_code().unwrap();
    assert_eq!(code.len(), 44);
    let plain = crypt::read_recovery_code(&code).unwrap();
    let typed = plain.replace('0', "o").replace('1', "l");
    assert_eq!(crypt::read_recovery_code(&typed).unwrap(), plain);
    assert_ne!(*crypt::new_recovery_code().unwrap(), *code);
}

#[test]
fn the_passphrase_is_slow_to_try() {
    let rounds = crypt::measured_rounds();
    assert!(rounds >= 600_000);
    println!("{rounds} rounds in a second on this computer");
    assert!(crypt::from_passphrase(PASS, "00", 599_999).is_err());
}

#[test]
fn snapshots_are_made_by_themselves() {
    const HOUR: i64 = 3600;
    let (p, mut v, ..) = setup();
    let count = |v: &Vault| v.history().unwrap().snapshots.len();
    let start = 1_000_000;
    let before = count(&v);
    assert_eq!(v.tick(start).unwrap(), None);
    assert_eq!((count(&v), v.timer().unwrap()), (before, None));
    assert!(error(v.set_timer(Some(0), start)).contains("1 to 720"));

    v.set_timer(Some(24), start).unwrap();
    say(&v.home, "one more");
    v.tick(start).unwrap();
    assert_eq!(count(&v), before + 1);
    // Not before its time, and nothing new when nothing changed.
    say(&v.home, "and another");
    v.tick(start + 23 * HOUR).unwrap();
    assert_eq!(count(&v), before + 1);
    v.tick(start + 24 * HOUR).unwrap();
    v.tick(start + 48 * HOUR).unwrap();
    assert_eq!(count(&v), before + 2);

    // The disk is away: told once, tried every hour, made when it is back.
    let (cloud, away) = (p.at("cloud"), p.at("away"));
    fs::rename(&cloud, &away).unwrap();
    say(&v.home, "a third");
    let late = start + 72 * HOUR;
    assert!(v.tick(late).unwrap().unwrap().contains("not found"));
    assert_eq!(v.tick(late + 60).unwrap(), None);
    assert_eq!(v.timer().unwrap().unwrap().next, late + HOUR);
    assert_eq!(v.tick(late + HOUR).unwrap(), None);
    assert!(v.timer().unwrap().unwrap().error.is_some());
    fs::rename(&away, &cloud).unwrap();
    v.tick(late + 2 * HOUR).unwrap();
    assert_eq!(count(&v), before + 3);
    assert_eq!(v.timer().unwrap().unwrap().error, None);

    // The clock was years ahead and is right again.
    say(&v.home, "a fourth");
    v.set_timer(Some(24), start + 90_000 * HOUR).unwrap();
    v.tick(start + 100 * HOUR).unwrap();
    assert_eq!(count(&v), before + 4);
    v.set_timer(None, 0).unwrap();
    assert_eq!(v.timer().unwrap(), None);
}

#[test]
fn skills_come_back_as_text_and_nothing_else_of_them() {
    let (p, mut v, _, _) = setup();
    let skill = p.at("a/skills/short-letters");
    fs::create_dir_all(skill.join("scripts")).unwrap();
    fs::write(skill.join("SKILL.md"), "---\nname: short-letters\n---\n").unwrap();
    fs::write(skill.join("langrad.json"), "{}").unwrap();
    fs::write(skill.join("scripts/run.sh"), "not kept").unwrap();
    fs::write(p.at("a/skill-chats.json"), r#"{"1":["short-letters"]}"#).unwrap();
    // No skill: a file is missing, the name is not one, or it is a link.
    fs::create_dir_all(p.at("a/skills/half")).unwrap();
    fs::write(p.at("a/skills/half/SKILL.md"), "x").unwrap();
    fs::create_dir_all(p.at("a/skills/Not A Skill")).unwrap();
    fs::write(p.at("a/skills/Not A Skill/SKILL.md"), "x").unwrap();
    fs::write(p.at("outside"), "not part of it").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        fs::create_dir_all(p.at("a/skills/linked")).unwrap();
        symlink(p.at("outside"), p.at("a/skills/linked/SKILL.md")).unwrap();
        fs::write(p.at("a/skills/linked/langrad.json"), "{}").unwrap();
    }
    let s = v.snapshot(300).unwrap();
    assert_eq!(s.info.files, 9);
    #[cfg(unix)]
    assert_eq!(s.info.skipped, ["skills/half", "skills/linked"]);
    let to = p.at("b");
    v.restore(&s.id, &to, false).unwrap();
    let back = |name: &str| fs::read_to_string(to.join(name)).unwrap();
    assert_eq!(
        back("skills/short-letters/SKILL.md"),
        "---\nname: short-letters\n---\n"
    );
    assert_eq!(back("skills/short-letters/langrad.json"), "{}");
    assert_eq!(back("skill-chats.json"), r#"{"1":["short-letters"]}"#);
    let mut kept: Vec<_> = fs::read_dir(to.join("skills"))
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    kept.sort();
    assert_eq!(kept, ["short-letters"]);
    assert!(!to.join("skills/short-letters/scripts").exists());
    for name in [
        "skills/../language/SKILL.md",
        "skills/a/scripts/run.sh",
        "skills/a/run.sh",
        "skills/A/SKILL.md",
        "skills/a--b/SKILL.md",
        "skills/-a/SKILL.md",
        "skills//SKILL.md",
        "skills/a/SKILL.md/x",
    ] {
        assert!(!home::is_allowed(name), "{name}");
    }
    assert!(home::is_allowed("skills/a-1/langrad.json"));
}

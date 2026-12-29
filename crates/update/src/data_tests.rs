use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

const NOW: i64 = 1_800_000_000;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("langrad-data-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Opens like the rest of Langrad does: every step changes the tables once.
fn steps(path: &Path, steps: &[&str]) -> Result<()> {
    let mut db = Connection::open(path)?;
    let tx = db.transaction()?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(version <= steps.len() as i64, "made by a newer version");
    for step in &steps[version as usize..] {
        tx.execute_batch(step)?;
    }
    tx.pragma_update(None, "user_version", steps.len() as i64)?;
    Ok(tx.commit()?)
}

const CHATS: [&str; 2] = [
    "CREATE TABLE chats (text TEXT)",
    "ALTER TABLE chats ADD COLUMN star INTEGER NOT NULL DEFAULT 7",
];
const NOTES: &str = "CREATE TABLE notes (text TEXT)";

fn store(name: &'static str, open: fn(&Path) -> Result<()>) -> Store {
    Store {
        name,
        what: "test data",
        guarded: false,
        open,
    }
}

/// Two databases as version 0.1.0 knows them
fn old() -> [Store; 2] {
    [
        store("chats.db", |h| steps(&h.join("chats.db"), &CHATS[..1])),
        store("notes.db", |h| steps(&h.join("notes.db"), &[NOTES])),
    ]
}

/// Version 0.2.0 changes the chats and leaves the notes.
fn new() -> [Store; 2] {
    let [_, notes] = old();
    [
        store("chats.db", |h| steps(&h.join("chats.db"), &CHATS)),
        notes,
    ]
}

/// Changes the chats, and then fails on the notes.
fn broken() -> [Store; 2] {
    let [chats, _] = new();
    [
        chats,
        store("notes.db", |h| {
            steps(&h.join("notes.db"), &[NOTES, "ALTER TABLE nothing ADD x"])
                .or_else(|e| if empty(h) { fine_notes(h) } else { Err(e) })
        }),
    ]
}

/// The empty databases, from which the known versions are read
fn empty(home: &Path) -> bool {
    home.ends_with(".empty-databases")
}

fn fine_notes(home: &Path) -> Result<()> {
    let _ = fs::remove_file(home.join("notes.db"));
    steps(&home.join("notes.db"), &[NOTES, "CREATE TABLE more (x)"])
}

fn sql(home: &Home, name: &str, text: &str) {
    let db = Connection::open(home.0.join(name)).unwrap();
    db.execute_batch(text).unwrap();
}

fn texts(home: &Home, name: &str) -> Vec<String> {
    let db = Connection::open(home.0.join(name)).unwrap();
    let table = name.trim_end_matches(".db");
    let mut q = db
        .prepare(&format!("SELECT text FROM {table} ORDER BY rowid"))
        .unwrap();
    let all = q.query_map([], |r| r.get(0)).unwrap();
    all.map(Result::unwrap).collect()
}

fn version(home: &Home, name: &str) -> i64 {
    match look(&home.0.join(name)).unwrap() {
        Look::Fine(v) => v,
        other => panic!("{other:?}"),
    }
}

fn ready(home: &Home, program: &str, stores: &[Store], now: i64) {
    let r = prepare(&home.0, program, "build", stores, true, now).unwrap();
    assert_eq!(r.state, Health::Ready, "{}", r.note);
}

/// A user of 0.1.0 with one chat and one note
fn used(name: &str) -> Home {
    let home = Home::new(name);
    ready(&home, "0.1.0", &old(), NOW);
    for s in old() {
        (s.open)(&home.0).unwrap();
    }
    sql(&home, "chats.db", "INSERT INTO chats VALUES ('old chat')");
    sql(&home, "notes.db", "INSERT INTO notes VALUES ('old note')");
    home
}

#[test]
fn a_migration_copies_first_and_keeps_everything() {
    let home = used("migrate");
    ready(&home, "0.1.0", &old(), NOW);
    assert!(copies(&home.0).unwrap().is_empty(), "nothing changes yet");

    ready(&home, "0.2.0", &new(), NOW + 1);
    assert_eq!(version(&home, "chats.db"), 2);
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);
    let all = copies(&home.0).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].program, "0.1.0");
    assert_eq!(all[0].before.as_deref(), Some("0.2.0"));
    let kept: Vec<_> = all[0].files.iter().map(|f| (&*f.name, f.version)).collect();
    assert_eq!(kept, [("chats.db", Some(1)), ("notes.db", Some(1))]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = home.0.join("copies").join(&all[0].id);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join("chats.db")), 0o600);
    }
    // Starting again does nothing more.
    for check in [true, false] {
        prepare(&home.0, "0.2.0", "build", &new(), check, NOW + 2).unwrap();
        assert_eq!(copies(&home.0).unwrap().len(), 1);
    }
}

#[test]
fn a_failed_migration_changes_nothing() {
    let home = used("failed");
    for n in 0..2 {
        let r = prepare(&home.0, "0.2.0", "b", &broken(), true, NOW + n).unwrap();
        assert_eq!(r.state, Health::Failed);
        assert!(r.note.contains("Go back"), "{}", r.note);
        // The first database was changed already and is as before again.
        assert_eq!(version(&home, "chats.db"), 1);
        assert_eq!(texts(&home, "chats.db"), ["old chat"]);
        assert!(copies(&home.0).unwrap().is_empty(), "no copies pile up");
        assert!(!home.0.join(UNFINISHED).exists());
    }
    ready(&home, "0.1.0", &old(), NOW + 3);
    assert_eq!(texts(&home, "notes.db"), ["old note"]);
}

#[test]
fn an_older_version_refuses_newer_data() {
    let home = used("newer");
    ready(&home, "0.2.0", &new(), NOW);
    sql(
        &home,
        "chats.db",
        "INSERT INTO chats (text) VALUES ('new chat')",
    );
    let r = prepare(&home.0, "0.1.0", "b", &old(), false, NOW + 1).unwrap();
    assert_eq!(r.state, Health::Newer);
    assert_eq!(r.databases, ["chats.db"]);
    assert!(r.note.contains("version 0.2.0") && r.note.contains("Start the newer version"));
    assert_eq!(texts(&home, "chats.db"), ["old chat", "new chat"]);
    ready(&home, "0.2.0", &new(), NOW + 2);
    assert_eq!(copies(&home.0).unwrap().len(), 1);
}

#[test]
fn two_versions_that_read_the_same_do_not_copy_in_turn() {
    let home = used("turns");
    ready(&home, "0.1.1", &old(), NOW);
    for n in 0..3 {
        ready(&home, "0.1.0", &old(), NOW + n);
        ready(&home, "0.1.1", &old(), NOW + n);
    }
    assert_eq!(copies(&home.0).unwrap().len(), 1);
}

#[test]
fn going_back_keeps_what_the_old_version_can_read() {
    let home = used("back");
    assert!(would_take_back(&home.0, "0.2.0").unwrap().is_none());
    // Nothing was changed by that version, so nothing is taken back.
    take_back(&home.0, "0.2.0", NOW).unwrap();
    ready(&home, "0.2.0", &new(), NOW + 1);
    sql(
        &home,
        "chats.db",
        "INSERT INTO chats (text) VALUES ('new chat')",
    );
    sql(&home, "notes.db", "INSERT INTO notes VALUES ('new note')");
    let would = would_take_back(&home.0, "0.2.0").unwrap().unwrap();
    assert_eq!(would, (NOW + 1, vec!["chats.db".to_string()]));

    for n in 0..2 {
        take_back(&home.0, "0.2.0", NOW + 5 + n).unwrap();
        assert_eq!(texts(&home, "chats.db"), ["old chat"]);
        assert_eq!(texts(&home, "notes.db"), ["old note", "new note"]);
        // The new chat is not lost.
        let kept = &copies(&home.0).unwrap()[0];
        assert_eq!((kept.kind, kept.at), (Kind::Replaced, NOW + 5));
        assert_eq!(kept.files.len(), 1);
    }
    ready(&home, "0.1.0", &old(), NOW + 8);
    let count = copies(&home.0).unwrap().len();

    // Updating again makes a new copy, and the kept chats can be put back.
    ready(&home, "0.2.0", &new(), NOW + 9);
    let all = copies(&home.0).unwrap();
    assert_eq!(all.len(), count + 1);
    let kept = all.iter().find(|c| c.kind == Kind::Replaced).unwrap();
    let put = |yes: &str, only: Option<&str>| {
        restore(&home.0, &kept.id, yes, only, "0.2.0", &new(), NOW + 10)
    };
    assert!(
        put("", None)
            .unwrap_err()
            .to_string()
            .contains("not approved")
    );
    assert!(put(&kept.approval(), Some("notes.db")).is_err());
    assert!(put(&kept.approval(), Some("../x")).is_err());
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);
    put(&kept.approval(), Some("chats.db")).unwrap();
    assert_eq!(texts(&home, "chats.db"), ["old chat", "new chat"]);
}

#[test]
fn a_copy_of_a_newer_version_is_not_put_back() {
    let home = used("restore-newer");
    ready(&home, "0.2.0", &new(), NOW);
    let copy = copy_now(&home.0, "0.2.0", &new(), NOW + 1).unwrap();
    take_back(&home.0, "0.2.0", NOW + 2).unwrap();
    assert!(!reader(&home.0, &old()).unwrap()(&copy));
    assert!(reader(&home.0, &new()).unwrap()(&copy));
    let yes = copy.approval();
    let e = restore(&home.0, &copy.id, &yes, None, "0.1.0", &old(), NOW).unwrap_err();
    assert!(e.to_string().contains("cannot read this copy"));
    assert_eq!(version(&home, "chats.db"), 1);
}

#[test]
fn an_older_copy_is_updated_when_it_is_put_back() {
    let home = used("restore-older");
    let copy = copy_now(&home.0, "0.1.0", &old(), NOW).unwrap();
    ready(&home, "0.2.0", &new(), NOW + 1);
    let yes = copy.approval();
    restore(&home.0, &copy.id, &yes, None, "0.2.0", &new(), NOW + 2).unwrap();
    assert_eq!(version(&home, "chats.db"), 2);
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);
}

#[test]
fn permissions_come_back_only_if_named() {
    let home = used("guarded");
    let [chats, notes] = old();
    let stores = [
        chats,
        Store {
            guarded: true,
            ..notes
        },
    ];
    let copy = copy_now(&home.0, "0.1.0", &stores, NOW).unwrap();
    // Taken back after the copy was made
    sql(&home, "notes.db", "DELETE FROM notes");
    sql(&home, "chats.db", "DELETE FROM chats");
    let put = |only| {
        let yes = copy.approval();
        restore(&home.0, &copy.id, &yes, only, "0.1.0", &stores, NOW + 1).unwrap();
    };
    put(None);
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);
    assert!(texts(&home, "notes.db").is_empty());
    put(Some("notes.db"));
    assert_eq!(texts(&home, "notes.db"), ["old note"]);
}

/// Overwrite the middle of the file, where the tables are.
fn damage(home: &Home, name: &str) {
    let path = home.0.join(name);
    let mut raw = fs::read(&path).unwrap();
    let from = raw.len() / 2;
    raw[from..].fill(0x5a);
    fs::write(path, raw).unwrap();
}

#[test]
fn a_damaged_database_is_reported_and_never_deleted() {
    for whole in [false, true] {
        let home = used(&format!("damaged-{whole}"));
        let good = copy_now(&home.0, "0.1.0", &old(), NOW).unwrap();
        if whole {
            fs::write(
                home.0.join("chats.db"),
                "this is not a database, not at all",
            )
            .unwrap();
        } else {
            damage(&home, "chats.db");
        }
        let raw = fs::read(home.0.join("chats.db")).unwrap();
        // Also while a new version updates the other database.
        for (program, stores) in [("0.1.0", old()), ("0.2.0", new())] {
            let r = prepare(&home.0, program, "build", &stores, true, NOW).unwrap();
            assert_eq!(r.state, Health::Damaged, "{}", r.note);
            assert_eq!(r.databases, ["chats.db"]);
            assert_eq!(fs::read(home.0.join("chats.db")).unwrap(), raw);
        }
        assert_eq!(damaged(&home.0, &old()).unwrap().len(), 1);

        let empty = |name| start_empty(&home.0, name, "0.2.0", &new(), NOW + 1);
        assert!(
            empty("notes.db")
                .unwrap_err()
                .to_string()
                .contains("not damaged")
        );
        assert!(empty("../chats.db").is_err());
        empty("chats.db").unwrap();
        assert!(texts(&home, "chats.db").is_empty());
        // The damaged file itself is still there.
        let kept = &copies(&home.0).unwrap()[0];
        assert_eq!(kept.files[0].version, None);
        let path = home.0.join("copies").join(&kept.id).join("chats.db");
        assert_eq!(fs::read(path).unwrap(), raw);
        assert!(!reader(&home.0, &new()).unwrap()(kept));

        // The other choice: damage it again and put the good copy back.
        fs::write(home.0.join("chats.db"), "broken again, broken again").unwrap();
        let yes = good.approval();
        restore(
            &home.0,
            &good.id,
            &yes,
            Some("chats.db"),
            "0.2.0",
            &new(),
            NOW + 2,
        )
        .unwrap();
        assert_eq!(texts(&home, "chats.db"), ["old chat"]);
        ready(&home, "0.2.0", &new(), NOW + 3);
    }
}

#[test]
fn a_changed_copy_is_not_put_back() {
    let home = used("bad-copy");
    let copy = copy_now(&home.0, "0.1.0", &old(), NOW).unwrap();
    let path = home.0.join("copies").join(&copy.id).join("notes.db");
    let mut raw = fs::read(&path).unwrap();
    *raw.last_mut().unwrap() ^= 1;
    fs::write(path, raw).unwrap();
    sql(&home, "chats.db", "INSERT INTO chats VALUES ('later')");
    let yes = copy.approval();
    let e = restore(&home.0, &copy.id, &yes, None, "0.1.0", &old(), NOW).unwrap_err();
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    assert_eq!(texts(&home, "chats.db"), ["old chat", "later"]);

    // A list that names files elsewhere is not even shown.
    let list = home.0.join("copies").join(&copy.id).join(COPY);
    let text = fs::read_to_string(&list).unwrap();
    fs::write(&list, text.replace("notes.db", "../notes.db")).unwrap();
    assert!(copies(&home.0).unwrap().iter().all(|c| c.id != copy.id));
    for id in ["..", "../copies", "", "1/2", "999"] {
        assert!(forget(&home.0, id).is_err(), "{id}");
    }
}

/// Runs this test again as another process, which is killed in the middle of
/// updating the databases.
#[test]
fn a_kill_in_a_migration_is_finished() {
    let name = "data::tests::a_kill_in_a_migration_is_finished";
    if let Some(dir) = std::env::var_os("DATA_TEST_DIES_IN") {
        let [chats, _] = new();
        let dies = store("notes.db", |h| {
            if empty(h) {
                return steps(&h.join("notes.db"), &[NOTES]);
            }
            std::process::abort()
        });
        let _ = prepare(Path::new(&dir), "0.2.0", "b", &[chats, dies], true, NOW);
        return;
    }
    let home = used("kill");
    let die = || {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact"])
            .env("DATA_TEST_DIES_IN", &home.0)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(version(&home, "chats.db"), 2);
    };
    // The same version goes on, and still has the copy from before.
    die();
    ready(&home, "0.2.0", &new(), NOW + 1);
    let all = copies(&home.0).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].files[0].version, Some(1));
    take_back(&home.0, "0.2.0", NOW + 2).unwrap();
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);

    // Or the user starts the old version: everything is as before.
    ready(&home, "0.1.0", &old(), NOW + 3);
    die();
    ready(&home, "0.1.0", &old(), NOW + 4);
    assert_eq!(version(&home, "chats.db"), 1);
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);
}

#[test]
fn a_kill_while_putting_back_is_finished() {
    let home = used("kill-back");
    let copy = copy_now(&home.0, "0.1.0", &old(), NOW).unwrap();
    sql(&home, "chats.db", "INSERT INTO chats VALUES ('later')");
    sql(&home, "notes.db", "INSERT INTO notes VALUES ('later')");
    // As `replace` leaves it after the first of two databases
    put_back(&home.0, &copy, &["chats.db".into()]).unwrap();
    let u = Unfinished {
        copy: copy.id.clone(),
        updating: None,
        names: vec!["chats.db".into(), "notes.db".into()],
    };
    save(&home.0.join(UNFINISHED), &u).unwrap();
    assert!(
        forget(&home.0, &copy.id)
            .unwrap_err()
            .to_string()
            .contains("still needed")
    );
    ready(&home, "0.1.0", &old(), NOW + 1);
    assert_eq!(texts(&home, "notes.db"), ["old note"]);
    forget(&home.0, &copy.id).unwrap();
    assert!(copies(&home.0).unwrap().is_empty());
}

#[test]
fn copies_are_consistent_while_others_write() {
    let home = used("writers");
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut db = Connection::open(home.0.join("chats.db")).unwrap();
            db.busy_timeout(Duration::from_secs(10)).unwrap();
            while !stop.load(Ordering::Relaxed) {
                // Always two together
                let tx = db.transaction().unwrap();
                for _ in 0..2 {
                    tx.execute("INSERT INTO chats VALUES (hex(randomblob(4000)))", [])
                        .unwrap();
                }
                tx.commit().unwrap();
            }
        });
        for n in 0..5 {
            let copy = copy_now(&home.0, "0.1.0", &old(), NOW + n).unwrap();
            let path = home.0.join("copies").join(&copy.id).join("chats.db");
            assert_eq!(look(&path).unwrap(), Look::Fine(1));
            let db = Connection::open(path).unwrap();
            let count: i64 = db
                .query_row("SELECT count(*) FROM chats", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count % 2, 1, "one old chat and pairs");
        }
        stop.store(true, Ordering::Relaxed);
    });
}

#[test]
fn two_starts_at_once_migrate_once() {
    let home = used("twice");
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| ready(&home, "0.2.0", &new(), NOW));
        }
    });
    assert_eq!(copies(&home.0).unwrap().len(), 1);
    assert_eq!(texts(&home, "chats.db"), ["old chat"]);
}

#[test]
fn old_copies_are_erased_but_not_the_needed_one() {
    let home = used("old");
    ready(&home, "0.2.0", &new(), NOW);
    let by_hand = copy_now(&home.0, "0.2.0", &new(), NOW).unwrap();
    let later = NOW + KEEP_SECONDS + 1;
    ready(&home, "0.2.0", &new(), later);
    assert_eq!(copies(&home.0).unwrap().len(), 2, "going back needs it");
    ready(&home, "0.3.0", &new(), later);
    let all = copies(&home.0).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].before.as_deref(), Some("0.3.0"));
    assert_eq!(all[1].id, by_hand.id);
}

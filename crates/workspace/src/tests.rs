//! All names, texts and files here are made up for the tests.

use super::*;
use learn::{
    Corrections, New,
    chats::{Chats, Exchange},
    versions::Workers,
};
use std::{fs, io::Read, path::PathBuf};

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("workspace-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("home")).unwrap();
        fs::create_dir_all(p.join("files")).unwrap();
        Self(p.canonicalize().unwrap())
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
    fn files(&self) -> PathBuf {
        self.0.join("files")
    }
    fn open(&self) -> (Projects, String) {
        let p = Projects::open(&self.home(), 1).unwrap();
        let me = p.here().unwrap();
        (p, me)
    }
    fn chat(&self, question: &str, answer: &str) -> i64 {
        let first = Exchange {
            question: question.into(),
            answer: answer.into(),
        };
        Chats::open(&self.home())
            .unwrap()
            .start("", &first)
            .unwrap()
    }
    fn note(&self, text: &str) -> i64 {
        Chats::open(&self.home())
            .unwrap()
            .remember("", text)
            .unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn find(words: &str) -> Query {
    Query {
        words: words.into(),
        ..Query::default()
    }
}

fn error<T>(r: Result<T>) -> String {
    match r {
        Ok(_) => panic!("this should be refused"),
        Err(e) => format!("{e:#}"),
    }
}

fn count(p: &Projects, table: &str) -> i64 {
    p.db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// A project with one of everything.
fn full(h: &Home, p: &mut Projects, me: &str) -> String {
    let id = p.create(me, "Harbour", "Test data", 10).unwrap();
    let chat = h.chat("How deep is the harbour?", "Nine metres.");
    let note = h.note("measures in metres");
    let mut w = Workers::open(&h.home()).unwrap();
    w.create("dev", "tiny").unwrap();
    let trained = h.files().join("trained");
    fs::write(&trained, [0u8, 159, 146, 150, 7]).unwrap();
    w.add("dev", &trained, "first").unwrap();
    w.keep("dev", 1).unwrap();
    let (correction, _) = Corrections::open(&h.home())
        .unwrap()
        .add(&New {
            prompt: "What is a pier?".into(),
            wrong: "A fish".into(),
            right: "A walkway over water".into(),
            ..New::default()
        })
        .unwrap();
    fs::create_dir_all(h.home().join("changes")).unwrap();
    let change = serde_json::json!({
        "id": 1, "workspace": h.files(), "goal": "repair the crane", "worker": "dev",
        "files": [{"file": "src/lib.rs", "before": "fn a() {}", "after": "fn b() {}"}],
        "repairs": [{"file": "src/lib.rs", "function": "b", "question": "why?"}],
        "fixed": ["t"], "remaining": [], "steps": [{"any": 1}], "state": "proposed"});
    fs::write(h.home().join("changes/1.json"), change.to_string()).unwrap();
    for (kind, reference) in [
        (Kind::Chat, chat.to_string()),
        (Kind::Note, note.to_string()),
        (Kind::Worker, "dev".into()),
        (Kind::Version, "dev:1".into()),
        (Kind::Correction, correction.to_string()),
        (Kind::Change, "1".into()),
    ] {
        p.link(me, &id, kind, &reference, 11).unwrap();
    }
    p.add_file(me, &id, "plans/map.bin", &[0, 255, 1, 254], 12)
        .unwrap();
    let file = p
        .add_file(me, &id, "readme.txt", b"hello pier", 12)
        .unwrap();
    p.set_rights(me, &id, &file, "CC0", 12).unwrap();
    fs::create_dir_all(h.files().join("sub")).unwrap();
    fs::write(h.files().join("sub/tide.txt"), "high at noon").unwrap();
    let folder = p.allow_folder(me, &id, &h.files(), 12).unwrap();
    p.link_file(me, &id, &folder, "sub/tide.txt", 12).unwrap();
    let task = p
        .add_task(me, &id, "Paint the pier", "blue", "dev", 13)
        .unwrap();
    let doing = TaskChange {
        state: Some(TaskState::Doing),
        ..TaskChange::default()
    };
    p.change_task(me, &id, &task, 1, &doing, 14).unwrap();
    p.add_note(me, &id, "", "the pier is wooden", 14).unwrap();
    id
}

fn export(p: &Projects, me: &str, id: &str) -> (Vec<u8>, Saved) {
    let mut out = Vec::new();
    let saved = p.export(me, id, &mut out, 20).unwrap();
    assert_eq!(saved.bytes, out.len() as u64);
    assert_eq!(saved.sha256, content::digest(&out));
    (out, saved)
}

#[test]
fn a_restricted_member_never_learns_of_a_private_project() {
    let h = Home::new("hidden");
    let (mut p, me) = h.open();
    let open = p.create(&me, "Open", "", 2).unwrap();
    p.add_file(&me, &open, "a.txt", b"boats and more boats", 2)
        .unwrap();
    p.add_file(&me, &open, "b.txt", b"harbour with one of the boats", 2)
        .unwrap();
    let bob = p.add_person(&me, "Bob", None, 3).unwrap();
    p.share(&me, &open, &bob, Role::Viewer, 3).unwrap();
    let before = p.search(&bob, &find("boats")).unwrap();
    assert_eq!(before.total, 2);

    let hidden = full(&h, &mut p, &me);
    p.add_file(&me, &hidden, "x.txt", b"zebrafish boats boats harbour", 4)
        .unwrap();
    let item = p.show(&me, &hidden).unwrap().items[0].id.clone();

    // The owner finds everything; Bob finds nothing, and nothing changed.
    assert_eq!(p.search(&me, &find("zebrafish")).unwrap().total, 1);
    assert!(p.search(&me, &find("pier")).unwrap().total >= 4);
    for words in ["zebrafish", "pier", "Harbour Test", "nine metres", "crane"] {
        let f = p.search(&bob, &find(words)).unwrap();
        assert_eq!((f.hits.len(), f.total, f.partial), (0, 0, false), "{words}");
        assert!(!f.suggestions.iter().any(|s| s.starts_with("zebra")));
    }
    assert_eq!(p.search(&bob, &find("boats")).unwrap(), before);
    assert!(p.suggest(&bob, "zeb").unwrap().is_empty());
    assert_eq!(p.suggest(&me, "zeb").unwrap(), ["zebrafish"]);
    assert_eq!(p.list(&bob).unwrap().len(), 1);

    // A hidden project and one that never existed are refused in the same words.
    let never = "0".repeat(32);
    let ask = |p: &mut Projects, id: &str| -> Vec<String> {
        let mut only = find("zebrafish");
        only.project = Some(id.into());
        let mut from_archive: &[u8] = b"";
        let all = vec![
            error(p.search(&bob, &only)),
            error(p.show(&bob, id)),
            error(p.read(&bob, id, &item)),
            error(p.bytes(&bob, id, &item)),
            error(p.rename(&bob, id, "x", None, 5)),
            error(p.archive(&bob, id, true, 5)),
            error(p.removal(&bob, id)),
            error(p.delete(&bob, id, "x")),
            error(p.share(&bob, id, &bob, Role::Owner, 5)),
            error(p.unshare(&bob, id, &bob, 5)),
            error(p.link(&bob, id, Kind::Chat, "1", 5)),
            error(p.remove(&bob, id, &item, 5)),
            error(p.set_rights(&bob, id, &item, "x", 5)),
            error(p.add_file(&bob, id, "x.txt", b"x", 5)),
            error(p.allow_folder(&bob, id, &h.files(), 5)),
            error(p.forget_folder(&bob, id, "x", 5)),
            error(p.link_file(&bob, id, "x", "x", 5)),
            error(p.add_task(&bob, id, "x", "", "", 5)),
            error(p.change_task(&bob, id, &item, 1, &TaskChange::default(), 5)),
            error(p.add_note(&bob, id, "", "x", 5)),
            error(p.memory(&bob, Some(id), "")),
            error(p.continue_chat(&bob, id, &item, 5)),
            error(p.export(&bob, id, &mut Vec::new(), 5)),
            error(p.compare(&bob, &open, id)),
            error(p.compare_archive(&bob, id, &mut from_archive)),
        ];
        all.iter().map(|e| e.replace(id, "ID")).collect()
    };
    let (real, fake) = (ask(&mut p, &hidden), ask(&mut p, &never));
    assert_eq!(real, fake);
    assert!(
        real.iter().all(|e| e == "there is no project ID"),
        "{real:?}"
    );
    // Not through the project they do see either.
    assert_eq!(
        error(p.read(&bob, &open, &item)),
        format!("this project has no item {item}")
    );
    // An own project may have the same name, without a hint.
    p.create(&bob, "Harbour", "", 6).unwrap();
    assert_eq!(p.project_of_chat(&bob, 1).unwrap(), None);
    // Nothing about it in the record of actions either.
    let raw = fs::read(h.home().join("activity.db")).unwrap_or_default();
    assert!(!String::from_utf8_lossy(&raw).contains("Harbour"));
}

#[test]
fn an_archive_restores_exactly() {
    let h = Home::new("restore");
    let (mut p, me) = h.open();
    let id = full(&h, &mut p, &me);
    let (bytes, saved) = export(&p, &me, &id);
    assert_eq!(saved.entries, 12, "eleven things and one trained file");
    // Links to a folder and the members are not in it, and that is said.
    assert_eq!(saved.left_out.len(), 2, "{:?}", saved.left_out);
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains(h.0.to_str().unwrap()), "a private path");
    assert!(text.contains("Made from the model tiny.") && text.contains("CC0"));

    // Another computer.
    let other = Home::new("restore-other");
    let (mut q, you) = other.open();
    for name in ["Harbour", "Harbour (2)"] {
        let r = q.restore(&you, &mut &bytes[..], None, 30).unwrap();
        assert_eq!((r.name.as_str(), r.entries), (name, 12));
        assert_eq!(r.left_out, saved.left_out);
        let same = q.compare_archive(&you, &r.id, &mut &bytes[..]).unwrap();
        assert!(same.same && same.checked == 12, "{same:?}");
    }
    let r = &q.list(&you).unwrap()[0];
    assert_eq!((r.about.as_str(), r.role), ("Test data", Role::Owner));
    let items = q.show(&you, &r.id).unwrap().items;
    assert_eq!(items.len(), 11);
    assert!(items.iter().all(|i| !i.missing && i.reference.is_none()));
    let get = |title: &str| items.iter().find(|i| i.title == title).unwrap();
    assert_eq!(
        q.bytes(&you, &r.id, &get("plans/map.bin").id).unwrap(),
        [0, 255, 1, 254]
    );
    assert_eq!(
        q.bytes(&you, &r.id, &get("dev, version 1").id).unwrap(),
        [0, 159, 146, 150, 7]
    );
    assert_eq!(get("readme.txt").rights, "CC0");
    let task = get("Paint the pier").task.clone().unwrap();
    assert_eq!(
        (task.state, task.created, task.changed, task.detail.as_str()),
        (TaskState::Doing, 13, 14, "blue")
    );
    assert_eq!(q.search(&you, &find("nine metres")).unwrap().total, 2);
    // Nothing of it reached this computer's own chats, notes or training.
    assert!(q.memory(&you, None, "").unwrap().is_empty());
    assert_eq!(q.memory(&you, Some(&r.id), "").unwrap().len(), 2);
    assert!(
        Chats::open(&other.home())
            .unwrap()
            .list("")
            .unwrap()
            .is_empty()
    );
    assert!(
        Corrections::open(&other.home())
            .unwrap()
            .list()
            .unwrap()
            .is_empty()
    );

    // Saving the restored project again gives the same entries.
    let again = export(&q, &you, &r.id).0;
    assert!(p.compare_archive(&me, &id, &mut &again[..]).unwrap().same);
    // On the same computer it is compared directly, and a difference is seen.
    let new = p.restore(&me, &mut &bytes[..], Some("Copy"), 31).unwrap();
    assert!(p.compare(&me, &id, &new.id).unwrap().same);
    p.add_note(&me, &new.id, "", "something else", 32).unwrap();
    let c = p.compare(&me, &id, &new.id).unwrap();
    assert_eq!(c.differences, ["notes/3.json is only in the second"]);
}

fn pack(version: &str, manifest: &serde_json::Value, rest: &[u8]) -> Vec<u8> {
    let m = manifest.to_string();
    let mut out = format!(
        "LANGRAD PROJECT {version} {} {}\n{m}",
        m.len(),
        content::digest(m.as_bytes())
    )
    .into_bytes();
    out.extend(rest);
    out
}

fn manifest(entries: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"version": 1, "app": "0", "made": 1, "name": "Bad", "about": "",
        "entries": entries, "left_out": []})
}

#[test]
fn bad_archives_leave_nothing_behind() {
    let h = Home::new("bad");
    let (mut p, me) = h.open();
    let id = full(&h, &mut p, &me);
    let good = export(&p, &me, &id).0;
    let state =
        |p: &Projects| ["projects", "members", "items", "contents", "tasks"].map(|t| count(p, t));
    let before = state(&p);
    let refuse = |p: &mut Projects, bytes: &[u8]| -> String {
        let e = error(p.restore(&me, &mut &bytes[..], None, 40));
        assert_eq!(state(p), before, "{e}");
        e
    };
    // One changed byte, or a missing end, anywhere.
    for at in (0..good.len()).step_by(good.len() / 60) {
        let mut bad = good.clone();
        bad[at] ^= 1;
        refuse(&mut p, &bad);
        refuse(&mut p, &good[..at]);
    }
    let cut = refuse(&mut p, &good[..good.len() - 1]);
    assert!(cut.contains("cut off"), "{cut}");
    let mut long = good.clone();
    long.push(b'x');
    assert!(refuse(&mut p, &long).contains("after its end"));

    let entry = |path: &str, kind: &str, bytes: &[u8]| {
        serde_json::json!({"path": path, "kind": kind, "bytes": bytes.len(),
            "sha256": content::digest(bytes), "rights": ""})
    };
    let none = manifest(serde_json::json!([]));
    assert!(refuse(&mut p, &pack("2", &none, b"")).contains("update the app"));
    assert!(refuse(&mut p, b"PK\x03\x04").contains("not a project archive"));
    assert!(refuse(&mut p, &vec![b'a'; 5000]).contains("not a project archive"));
    let huge = format!("LANGRAD PROJECT 1 99999999999 {}\n", "0".repeat(64));
    assert!(refuse(&mut p, huge.as_bytes()).contains("too large"));

    for path in [
        "files/../../escape",
        "../escape",
        "/etc/escape",
        "files//x",
        "files/./x",
        "files/a\\..\\b",
        "files/C:x",
        "files/a\nb",
        "files/",
        "",
    ] {
        let m = manifest(serde_json::json!([entry(path, "file", b"x")]));
        let e = refuse(&mut p, &pack("1", &m, b"x"));
        assert!(e.contains("not a safe file name"), "{path:?}: {e}");
    }
    let m = manifest(serde_json::json!([entry("chats/x", "file", b"x")]));
    assert!(refuse(&mut p, &pack("1", &m, b"x")).contains("wrong place"));
    let twice = [
        entry("files/x", "file", b"x"),
        entry("files/x", "file", b"x"),
    ];
    assert!(
        refuse(
            &mut p,
            &pack("1", &manifest(serde_json::json!(twice)), b"xx")
        )
        .contains("twice")
    );
    let mut big = entry("files/x", "file", b"x");
    big["bytes"] = serde_json::json!(17 << 20);
    let e = refuse(
        &mut p,
        &pack("1", &manifest(serde_json::json!([big])), b"x"),
    );
    assert!(e.contains("larger than 16 MB"), "{e}");
    let many: Vec<_> = (0..33)
        .map(|n| {
            let mut e = entry(&format!("files/{n}"), "file", b"x");
            e["bytes"] = serde_json::json!(16 << 20);
            e
        })
        .collect();
    let e = refuse(&mut p, &pack("1", &manifest(serde_json::json!(many)), b"x"));
    assert!(e.contains("more than 512 MB"), "{e}");

    // Content that is not what it says, or not in the usual form.
    let note = br#"{"worker":"","text":"x"}"#;
    for (path, kind, bytes) in [
        ("notes/1.json", "note", &b"{}"[..]),
        (
            "notes/1.json",
            "note",
            br#"{"worker":"","text":"x","more":1}"#,
        ),
        ("notes/2.json", "note", note),
        (
            "chats/1.json",
            "chat",
            br#"{"worker":"","created":1,"exchanges":[]}"#,
        ),
        ("versions/1.safetensors", "version", b"x"),
        (
            "tasks/1.json",
            "task",
            br#"{"detail":"","title":"x","state":"todo","worker":"","created":1,"changed":1}"#,
        ),
    ] {
        let m = manifest(serde_json::json!([entry(path, kind, bytes)]));
        refuse(&mut p, &pack("1", &m, bytes));
    }
    // The same note in its place is fine.
    let m = manifest(serde_json::json!([{"path": "notes/1.json", "kind": "note",
        "bytes": note.len(), "sha256": content::digest(note), "rights": "mine"}]));
    p.restore(&me, &mut &pack("1", &m, note)[..], None, 41)
        .unwrap();
}

/// Stops in the middle, like a disk that was pulled out.
struct Broken<'a>(&'a [u8]);
impl Read for Broken<'_> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        if self.0.is_empty() {
            return Err(std::io::Error::other("gone"));
        }
        self.0.read(to)
    }
}

#[test]
fn a_stop_in_the_middle_changes_nothing() {
    let h = Home::new("stop");
    let (mut p, me) = h.open();
    let id = full(&h, &mut p, &me);
    let good = export(&p, &me, &id).0;
    let items = count(&p, "items");
    assert!(
        p.restore(&me, &mut Broken(&good[..good.len() - 3]), None, 9)
            .is_err()
    );
    assert_eq!((count(&p, "projects"), count(&p, "items")), (1, items));

    // Two files are written when a restored chat goes on. If the second write
    // fails, the first must not stay.
    let r = p.restore(&me, &mut &good[..], None, 9).unwrap();
    let chat = p.show(&me, &r.id).unwrap().items[0].clone();
    let saved = || Chats::open(&h.home()).unwrap().list("").unwrap().len();
    assert_eq!((chat.kind, saved()), (Kind::Chat, 1));
    p.db.execute_batch(
        "CREATE TEMP TRIGGER fail BEFORE UPDATE OF reference ON main.items
         BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
    )
    .unwrap();
    assert!(p.continue_chat(&me, &r.id, &chat.id, 10).is_err());
    assert_eq!(saved(), 1);
    p.db.execute_batch("DROP TRIGGER fail").unwrap();
    let number = p.continue_chat(&me, &r.id, &chat.id, 10).unwrap();
    assert_eq!(p.continue_chat(&me, &r.id, &chat.id, 10).unwrap(), number);
    assert_eq!(saved(), 2);
    let (_, said) = Chats::open(&h.home()).unwrap().get(number).unwrap();
    assert_eq!(said[0].answer, "Nine metres.");
    assert_eq!(p.project_of_chat(&me, number).unwrap(), Some(r.id.clone()));
    assert!(p.compare(&me, &id, &r.id).unwrap().same);
}

#[test]
fn roles_decide_what_a_member_can_do() {
    let h = Home::new("roles");
    let (mut p, me) = h.open();
    let id = full(&h, &mut p, &me);
    let chat = h.chat("private words", "yes").to_string();
    let [v, e, o] = [Role::Viewer, Role::Editor, Role::Owner].map(|role| {
        let who = p.add_person(&me, role.name(), None, 2).unwrap();
        p.share(&me, &id, &who, role, 2).unwrap();
        who
    });
    let file = p.show(&v, &id).unwrap().items[6].clone();
    assert_eq!(file.title, "plans/map.bin");
    assert!(
        p.show(&v, &id).unwrap().folders.is_empty(),
        "a private path"
    );
    assert_eq!(p.show(&me, &id).unwrap().folders.len(), 1);
    p.read(&v, &id, &file.id).unwrap();
    assert!(p.search(&v, &find("pier")).unwrap().total > 0);
    let note = |p: &mut Projects, who: &str| p.add_note(who, &id, "", "a note", 3);
    assert!(error(note(&mut p, &v)).contains("needs editor"));
    assert!(error(p.export(&v, &id, &mut Vec::new(), 3)).contains("needs editor"));
    assert!(error(p.remove(&v, &id, &file.id, 3)).contains("needs editor"));
    note(&mut p, &e).unwrap();
    export(&p, &e, &id);
    for who in [&v, &e] {
        assert!(error(p.rename(who, &id, "x", None, 3)).contains("needs owner"));
        assert!(error(p.archive(who, &id, true, 3)).contains("needs owner"));
        assert!(error(p.removal(who, &id)).contains("needs owner"));
        assert!(error(p.share(who, &id, who, Role::Owner, 3)).contains("needs owner"));
        assert!(error(p.unshare(who, &id, &o, 3)).contains("needs owner"));
    }
    p.rename(&o, &id, "Port", None, 3).unwrap();
    // Not even an owner reaches things on this computer that were not shared.
    let here = "only the person whose computer this is can do that";
    assert_eq!(error(p.link(&o, &id, Kind::Chat, &chat, 3)), here);
    assert_eq!(error(p.link(&o, &id, Kind::Chat, "999", 3)), here);
    assert_eq!(error(p.allow_folder(&o, &id, &h.files(), 3)), here);
    let folder = p.show(&me, &id).unwrap().folders[0].id.clone();
    assert_eq!(error(p.link_file(&o, &id, &folder, "trained", 3)), here);
    assert_eq!(error(p.own_notes(&o)), here);
    assert_eq!(error(p.add_person(&o, "x", None, 3)), here);
    assert_eq!(error(p.block(&o, &me, true)), here);
    // The notes for all chats are private too.
    h.note("allergic to nuts");
    assert!(p.memory(&o, None, "").unwrap().is_empty());
    assert!(
        p.memory(&o, Some(&id), "")
            .unwrap()
            .iter()
            .all(|n| n.project.is_some())
    );

    // An archived project is only looked at.
    p.archive(&o, &id, true, 4).unwrap();
    p.archive(&o, &id, true, 5).unwrap();
    assert!(error(note(&mut p, &e)).contains("archived"));
    assert_eq!(p.search(&v, &find("wooden")).unwrap().total, 0);
    let mut q = find("wooden");
    q.archived = true;
    assert!(p.search(&v, &q).unwrap().hits[0].archived);
    p.archive(&o, &id, false, 6).unwrap();
    note(&mut p, &e).unwrap();
}

#[test]
fn access_ends_at_once_and_an_owner_stays() {
    let h = Home::new("owners");
    let (mut p, me) = h.open();
    let id = p.create(&me, "Shared", "", 1).unwrap();
    p.add_file(&me, &id, "a.txt", b"lighthouse", 1).unwrap();
    let bob = p.add_person(&me, "Bob", Some("phone-1"), 1).unwrap();
    assert_eq!(p.add_person(&me, "Bobby", Some("phone-1"), 2).unwrap(), bob);
    assert!(p.add_person(&me, "x", Some("a b"), 2).is_err());
    assert!(error(p.share(&me, &id, "nobody", Role::Viewer, 2)).contains("no member"));
    assert!(error(p.unshare(&me, &id, &me, 2)).contains("needs an owner"));
    assert!(error(p.share(&me, &id, &me, Role::Editor, 2)).contains("needs an owner"));

    p.share(&me, &id, &bob, Role::Viewer, 2).unwrap();
    // Already open, as in a program that keeps running for Bob.
    let theirs = Projects::open(&h.home(), 3).unwrap();
    assert_eq!(theirs.search(&bob, &find("lighthouse")).unwrap().total, 1);
    p.unshare(&me, &id, &bob, 3).unwrap();
    assert_eq!(theirs.search(&bob, &find("lighthouse")).unwrap().total, 0);
    assert!(theirs.show(&bob, &id).is_err() && theirs.list(&bob).unwrap().is_empty());
    assert!(error(p.unshare(&me, &id, &bob, 3)).contains("not in this project"));

    p.share(&me, &id, &bob, Role::Owner, 4).unwrap();
    p.block(&me, &bob, true).unwrap();
    assert!(error(theirs.search(&bob, &find("lighthouse"))).contains("no access"));
    assert!(theirs.list(&bob).is_err() && theirs.show(&bob, &id).is_err());
    // A blocked owner does not count as the one who stays.
    assert!(error(p.unshare(&me, &id, &me, 5)).contains("needs an owner"));
    p.block(&me, &bob, false).unwrap();
    p.unshare(&me, &id, &me, 5).unwrap();
    assert!(p.show(&me, &id).is_err(), "the last to leave still sees it");
    assert_eq!(theirs.list(&bob).unwrap().len(), 1);
    assert!(p.block(&me, &me, true).is_err() && p.block(&me, "x", true).is_err());
    assert!(p.create("stranger", "x", "", 6).is_err() && p.list("").is_err());
    // People see only those they share something with.
    p.add_person(&me, "Carol", None, 6).unwrap();
    assert_eq!(p.people(&me).unwrap().len(), 3);
    assert_eq!(p.people(&bob).unwrap().len(), 1);
}

#[test]
fn notes_stay_in_their_project() {
    let h = Home::new("scope");
    // Notes and chats from before there were projects work as before.
    let (all, mine) = (h.note("speaks French"), h.note("the code word is heron"));
    let only_dev = Chats::open(&h.home())
        .unwrap()
        .remember("dev", "short")
        .unwrap();
    let chat = h.chat("old chat", "yes");
    let (mut p, me) = h.open();
    let texts = |p: &Projects, project: Option<&str>, worker: &str| -> Vec<String> {
        let all = p.memory(&me, project, worker).unwrap();
        all.into_iter().map(|n| n.text).collect()
    };
    assert_eq!(texts(&p, None, "").len(), 2);
    assert_eq!(p.project_of_chat(&me, chat).unwrap(), None);
    let a = p.create(&me, "A", "", 1).unwrap();
    let b = p.create(&me, "B", "", 1).unwrap();
    let first = p.link(&me, &a, Kind::Note, &mine.to_string(), 2).unwrap();
    assert_eq!(
        p.link(&me, &a, Kind::Note, &mine.to_string(), 2).unwrap(),
        first
    );
    p.add_note(&me, &a, "dev", "only dev in A", 2).unwrap();
    let heron = "the code word is heron";
    assert_eq!(texts(&p, Some(&a), ""), ["speaks French", heron]);
    assert_eq!(
        texts(&p, Some(&a), "dev"),
        ["speaks French", "short", heron, "only dev in A"]
    );
    assert_eq!(texts(&p, Some(&b), ""), ["speaks French"]);
    assert_eq!(texts(&p, None, ""), ["speaks French"]);
    // Linking moves a note and a chat.
    p.link(&me, &b, Kind::Note, &mine.to_string(), 3).unwrap();
    p.link(&me, &a, Kind::Chat, &chat.to_string(), 3).unwrap();
    p.link(&me, &b, Kind::Chat, &format!("0{chat}"), 3).unwrap();
    assert_eq!(p.project_of_chat(&me, chat).unwrap(), Some(b.clone()));
    assert_eq!(texts(&p, Some(&a), ""), ["speaks French"]);
    assert_eq!(texts(&p, Some(&b), ""), ["speaks French", heron]);
    // Deleting the project does not make its note one for all chats.
    let r = p.removal(&me, &b).unwrap();
    p.delete(&me, &b, &r.approval).unwrap();
    assert_eq!(texts(&p, None, ""), ["speaks French"]);
    let scopes: Vec<_> = p.own_notes(&me).unwrap();
    let scope = |id: i64| scopes.iter().find(|n| n.note == id).unwrap().scope.as_str();
    assert_eq!(
        (scope(all), scope(mine), scope(only_dev)),
        ("all", "none", "all")
    );
    p.note_for_all(&me, mine, 4).unwrap();
    assert_eq!(texts(&p, None, ""), ["speaks French", heron]);
    // An erased original is gone here too.
    p.link(&me, &a, Kind::Note, &mine.to_string(), 5).unwrap();
    Chats::open(&h.home()).unwrap().forget_note(mine).unwrap();
    assert_eq!(texts(&p, Some(&a), ""), ["speaks French"]);
    assert_eq!(p.search(&me, &find("heron")).unwrap().total, 0);
    assert!(p.show(&me, &a).unwrap().items[1].missing);
    assert!(p.note_for_all(&me, 99, 5).is_err());
}

#[test]
fn tasks_follow_their_states() {
    let h = Home::new("tasks");
    let (mut p, me) = h.open();
    let id = p.create(&me, "T", "", 1).unwrap();
    let t = p.add_task(&me, &id, "Sweep", "", "", 1).unwrap();
    let mut to = |revision, state| {
        let change = TaskChange {
            state: Some(state),
            ..TaskChange::default()
        };
        p.change_task(&me, &id, &t, revision, &change, 2)
    };
    assert!(error(to(1, TaskState::Blocked)).contains("todo cannot become blocked"));
    assert_eq!(to(1, TaskState::Doing).unwrap(), 2);
    assert!(error(to(1, TaskState::Done)).contains("changed this task"));
    assert_eq!(to(2, TaskState::Done).unwrap(), 3);
    assert!(error(to(3, TaskState::Todo)).contains("done cannot become todo"));
    assert_eq!(to(3, TaskState::Doing).unwrap(), 4);
    let words = TaskChange {
        title: Some("Sweep password=hunter2222".into()),
        ..TaskChange::default()
    };
    p.change_task(&me, &id, &t, 4, &words, 3).unwrap();
    let now = p.show(&me, &id).unwrap().items[0].task.clone().unwrap();
    assert_eq!((now.state, now.revision), (TaskState::Doing, 5));
    assert_eq!(now.title, "Sweep password=[removed secret]");
    assert!(p.add_task(&me, &id, " ", "", "", 1).is_err());
    assert!(p.add_task(&me, &id, &"x".repeat(201), "", "", 1).is_err());
    let f = p.add_file(&me, &id, "a", b"x", 1).unwrap();
    assert!(p.change_task(&me, &id, &f, 1, &words, 3).is_err());
}

#[test]
fn files_stay_inside_their_folder() {
    let h = Home::new("files");
    let (mut p, me) = h.open();
    let id = p.create(&me, "F", "", 1).unwrap();
    let dir = h.files().join("project");
    fs::create_dir_all(dir.join("in")).unwrap();
    fs::write(dir.join("in/a.txt"), "seagull").unwrap();
    fs::write(dir.join(".env"), "x").unwrap();
    fs::write(h.files().join("outside.txt"), "outside").unwrap();
    let folder = p.allow_folder(&me, &id, &dir, 1).unwrap();
    assert_eq!(p.allow_folder(&me, &id, &dir, 1).unwrap(), folder);
    let link = |p: &mut Projects, path: &str| p.link_file(&me, &id, &folder, path, 2);
    let a = link(&mut p, "in/a.txt").unwrap();
    assert_eq!(link(&mut p, "in/a.txt").unwrap(), a);
    for bad in [
        "../outside.txt",
        "/etc/hosts",
        "in",
        "in/../in/a.txt",
        "none",
        ".env",
        "",
    ] {
        assert!(link(&mut p, bad).is_err(), "{bad:?}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(h.files().join("outside.txt"), dir.join("way")).unwrap();
        std::os::unix::fs::symlink(h.files(), dir.join("up")).unwrap();
        assert!(error(link(&mut p, "way")).contains("link"));
        assert!(error(link(&mut p, "up/outside.txt")).contains("link"));
        assert!(read_file(&dir.join("way")).is_err());
        // Swapped for a link after it was attached: not read any more.
        fs::remove_file(dir.join("in/a.txt")).unwrap();
        std::os::unix::fs::symlink(h.files().join("outside.txt"), dir.join("in/a.txt")).unwrap();
        assert!(p.read(&me, &id, &a).is_err());
        assert_eq!(p.search(&me, &find("outside")).unwrap().total, 0);
        assert!(p.show(&me, &id).unwrap().items[0].missing);
        fs::remove_file(dir.join("in/a.txt")).unwrap();
    }
    // Referenced, not copied: the newest text counts.
    fs::write(dir.join("in/a.txt"), "albatross").unwrap();
    assert_eq!(p.read(&me, &id, &a).unwrap().content["text"], "albatross");
    assert_eq!(p.search(&me, &find("albatross")).unwrap().total, 1);
    // Too large, stored or linked.
    let big = fs::File::create(dir.join("big")).unwrap();
    big.set_len(FILE_LIMIT + 1).unwrap();
    assert!(error(link(&mut p, "big")).contains("larger than 16 MB"));
    assert!(read_file(&dir.join("big")).is_err());
    let much = vec![0; FILE_LIMIT as usize + 1];
    assert!(p.add_file(&me, &id, "big", &much, 2).is_err());
    // Stored copies.
    let s = p.add_file(&me, &id, "s.txt", b"one", 2).unwrap();
    assert_eq!(p.add_file(&me, &id, "s.txt", b"one", 3).unwrap(), s);
    assert!(error(p.add_file(&me, &id, "s.txt", b"two", 3)).contains("another file"));
    for bad in [
        "../x",
        "/x",
        "a//b",
        "a\\b",
        "c:x",
        "",
        "server.pem",
        ".ssh/x",
    ] {
        assert!(p.add_file(&me, &id, bad, b"x", 3).is_err(), "{bad:?}");
    }
    // Folders that hold more than a project.
    let user = std::env::home_dir().unwrap();
    for bad in [PathBuf::from("/"), user, h.home(), h.0.clone(), "x".into()] {
        assert!(p.allow_folder(&me, &id, &bad, 3).is_err(), "{bad:?}");
    }
    p.forget_folder(&me, &id, &folder, 4).unwrap();
    assert_eq!(p.show(&me, &id).unwrap().items.len(), 1);
    assert!(dir.join("in/a.txt").exists());
    assert!(p.remove(&me, &id, &s, 5).unwrap(), "the only copy");
    let raw = fs::read(h.home().join("projects.db")).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("albatross"));
}

#[test]
fn archives_leave_secrets_out_and_say_so() {
    let h = Home::new("secrets");
    let (mut p, me) = h.open();
    let id = p.create(&me, "S", "", 1).unwrap();
    // Corrections do not clean the command, and stored files stay as they are.
    let (c, _) = Corrections::open(&h.home())
        .unwrap()
        .add(&New {
            prompt: "q".into(),
            right: "r".into(),
            command: "run --password=hunter2222".into(),
            ..New::default()
        })
        .unwrap();
    p.link(&me, &id, Kind::Correction, &c.to_string(), 1)
        .unwrap();
    p.add_file(&me, &id, "conf.txt", b"api_key = \"abcd12345678\"", 1)
        .unwrap();
    p.add_file(&me, &id, "fine.txt", b"nothing special", 1)
        .unwrap();
    let chat = h.chat("gone soon", "yes");
    p.link(&me, &id, Kind::Chat, &chat.to_string(), 1).unwrap();
    Chats::open(&h.home()).unwrap().forget(chat).unwrap();
    let (bytes, saved) = export(&p, &me, &id);
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("hunter2222") && !text.contains("abcd12345678"));
    assert_eq!(saved.entries, 2);
    let said = saved.left_out.join("\n");
    assert!(said.contains("correction 1: 1 possible"), "{said}");
    assert!(said.contains("file conf.txt: it seems to hold"), "{said}");
    assert!(
        said.contains("chat 1: the original no longer exists"),
        "{said}"
    );
    let r = p.restore(&me, &mut &bytes[..], None, 2).unwrap();
    assert_eq!(r.left_out, saved.left_out);
    assert!(p.compare(&me, &id, &r.id).unwrap().same);
}

#[test]
fn deleting_needs_approval_and_keeps_originals() {
    let h = Home::new("delete");
    let (mut p, me) = h.open();
    let id = full(&h, &mut p, &me);
    let look = p.removal(&me, &id).unwrap();
    assert_eq!((look.items, look.copies), (11, 4));
    assert!(p.delete(&me, &id, "").is_err());
    assert!(p.delete(&me, &id, "0000000000000000").is_err());
    // Approved for what was there, not for what came later.
    p.add_note(&me, &id, "", "new", 20).unwrap();
    assert!(p.delete(&me, &id, &look.approval).is_err());
    assert_eq!(count(&p, "projects"), 1);
    let look = p.removal(&me, &id).unwrap();
    p.delete(&me, &id, &look.approval).unwrap();
    assert!(error(p.delete(&me, &id, &look.approval)).contains("no project"));
    for table in [
        "projects", "members", "items", "contents", "tasks", "folders",
    ] {
        assert_eq!(count(&p, table), 0, "{table}");
    }
    let raw = fs::read(h.home().join("projects.db")).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("hello pier"));
    assert_eq!(Chats::open(&h.home()).unwrap().list("").unwrap().len(), 1);
    assert_eq!(
        Workers::open(&h.home())
            .unwrap()
            .active("dev")
            .unwrap()
            .number,
        1
    );
    assert!(h.files().join("sub/tide.txt").exists());
}

#[test]
fn search_takes_any_text_and_filters() {
    let h = Home::new("search");
    let (mut p, me) = h.open();
    let a = p.create(&me, "Alpha", "first things", 1).unwrap();
    let b = p.create(&me, "Beta", "", 1).unwrap();
    p.add_file(&me, &a, "a.txt", "Über Größe und எனது தமிழ்".as_bytes(), 5)
        .unwrap();
    p.add_task(&me, &a, "Größe messen", "", "", 6).unwrap();
    p.add_note(&me, &b, "", "Größe 42", 7).unwrap();
    let total = |q: &Query| p.search(&me, q).unwrap().total;
    assert_eq!(total(&find("größe")), 3);
    assert_eq!(total(&find("uber grosse")), 0);
    assert_eq!(total(&find("uber")), 1);
    assert_eq!(total(&find("தமிழ்")), 1);
    assert_eq!(total(&find("first")), 1);
    for odd in [
        "\"",
        "*",
        "größe\" OR \"a",
        "NEAR(",
        "title:größe",
        "(",
        "-",
        "%",
        "\0",
        "größe\0*",
        "' ; DROP TABLE items; --",
    ] {
        p.search(&me, &find(odd)).unwrap();
    }
    assert!(p.search(&me, &find(" ")).is_err());
    assert!(p.search(&me, &find(&"x".repeat(201))).is_err());
    let with = |change: &dyn Fn(&mut Query)| {
        let mut q = find("größe");
        change(&mut q);
        total(&q)
    };
    assert_eq!(with(&|q| q.project = Some(a.clone())), 2);
    assert_eq!(with(&|q| q.kind = Some("note".into())), 1);
    assert_eq!(with(&|q| q.kind = Some("project".into())), 0);
    assert_eq!(with(&|q| q.since = Some(6)), 2);
    assert_eq!(with(&|q| q.until = Some(5)), 1);
    let mut q = find("größe");
    (q.limit, q.skip) = (1, 2);
    let f = p.search(&me, &q).unwrap();
    assert_eq!((f.hits.len(), f.total), (1, 3));
    q.limit = 1000;
    assert!(p.search(&me, &q).is_err());
    q = find("x");
    q.kind = Some("nonsense".into());
    assert!(p.search(&me, &q).is_err());
    let near = p.search(&me, &find("messer")).unwrap();
    assert_eq!((near.total, near.suggestions), (0, vec!["messen".into()]));
    // The index was never written down.
    assert_eq!(
        p.db.query_row("SELECT count(*) FROM temp.sqlite_master", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn two_at_once_do_not_disturb_each_other() {
    let h = Home::new("both");
    let (mut p, me) = h.open();
    let id = p.create(&me, "Both", "", 1).unwrap();
    let chat = h.chat("shared", "yes").to_string();
    let t = p.add_task(&me, &id, "Once", "", "", 1).unwrap();
    let done: Vec<(String, bool)> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4)
            .map(|n| {
                let (h, me, id, chat, t) = (&h, &me, &id, &chat, &t);
                s.spawn(move || {
                    let mut p = Projects::open(&h.home(), 1).unwrap();
                    assert_eq!(&p.here().unwrap(), me);
                    let item = p.link(me, id, Kind::Chat, chat, 2).unwrap();
                    p.add_file(me, id, &format!("{n}.txt"), b"x", 2).unwrap();
                    let start = TaskChange {
                        state: Some(TaskState::Doing),
                        ..TaskChange::default()
                    };
                    (item, p.change_task(me, id, t, 1, &start, 2).is_ok())
                })
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(done.iter().all(|d| d.0 == done[0].0), "linked twice");
    assert_eq!(
        done.iter().filter(|d| d.1).count(),
        1,
        "one may start the task"
    );
    assert_eq!(p.show(&me, &id).unwrap().items.len(), 6);
    // Two owners who both leave at the same time: one has to stay.
    let bob = p.add_person(&me, "Bob", None, 3).unwrap();
    p.share(&me, &id, &bob, Role::Owner, 3).unwrap();
    let left = std::thread::scope(|s| {
        [&me, &bob]
            .map(|who| {
                let (h, id) = (&h, &id);
                s.spawn(move || {
                    let mut p = Projects::open(&h.home(), 1).unwrap();
                    p.unshare(who, id, who, 4).is_ok()
                })
            })
            .map(|t| t.join().unwrap())
    });
    assert_eq!(left.iter().filter(|l| **l).count(), 1);
}

#[test]
fn projects_are_named_once_and_things_must_exist() {
    let h = Home::new("names");
    let (mut p, me) = h.open();
    let id = p.create(&me, " One ", "", 1).unwrap();
    assert!(error(p.create(&me, "One", "", 1)).contains("already have"));
    let two = p.create(&me, "Two", "text", 1).unwrap();
    assert!(p.rename(&me, &two, "One", None, 1).is_err());
    p.rename(&me, &two, "Three", None, 2).unwrap();
    assert_eq!(p.show(&me, &two).unwrap().project.about, "text");
    assert!(p.create(&me, "", "", 1).is_err() && p.create(&me, "a\nb", "", 1).is_err());
    assert!(p.create(&me, &"x".repeat(101), "", 1).is_err());
    for (kind, reference) in [
        (Kind::Chat, "7"),
        (Kind::Chat, "x"),
        (Kind::Note, "-1"),
        (Kind::Worker, "none"),
        (Kind::Version, "dev"),
        (Kind::Version, "none:1"),
        (Kind::Correction, "1"),
        (Kind::Change, "1"),
        (Kind::File, "a"),
        (Kind::Task, "a"),
    ] {
        assert!(p.link(&me, &id, kind, reference, 1).is_err(), "{kind:?}");
    }
    assert!(p.show(&me, &id).unwrap().items.is_empty());
}

#[test]
fn what_is_stored_cannot_be_read_in_the_file() {
    let h = Home::new("sealed");
    let (mut p, me) = h.open();
    let id = p.create(&me, "Open name", "", 1).unwrap();
    p.add_note(&me, &id, "", "zebra in the note", 1).unwrap();
    p.add_file(&me, &id, "a.txt", b"zebra in the file", 1)
        .unwrap();
    p.add_file(&me, &id, "a.txt", b"zebra in the file", 1)
        .unwrap();
    assert!(p.add_file(&me, &id, "a.txt", b"another zebra", 1).is_err());
    let task = p
        .add_task(&me, &id, "zebra title", "zebra detail", "", 1)
        .unwrap();
    let change = TaskChange {
        detail: Some("changed zebra".into()),
        ..TaskChange::default()
    };
    p.change_task(&me, &id, &task, 1, &change, 2).unwrap();
    assert_eq!(p.memory(&me, Some(&id), "").unwrap().len(), 1);
    drop(p);
    let mut seen = 0;
    for f in fs::read_dir(h.home()).unwrap() {
        let path = f.unwrap().path();
        if path.is_file() {
            let bytes = fs::read(&path).unwrap();
            assert!(!bytes.windows(5).any(|w| w == b"zebra"), "{path:?}");
            seen += usize::from(bytes.windows(9).any(|w| w == b"Open name"));
        }
    }
    assert!(seen > 0, "the database was not looked at");
}

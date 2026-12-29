//! Joins what several devices wrote about the same notes, tasks and projects.
//!
//! A record is the set of its latest edits and the names of those they
//! replaced. Joining two copies unites both sets, so the result is the same in
//! any order and any number of times. Nothing here is decided by a clock:
//! edits made at the same time both stay until the user chooses.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Longest text in one field, in bytes
pub const MOST_TEXT: usize = 64 * 1024;
/// Edits of one record, over its whole life
pub const MOST_EDITS: usize = 5000;
/// Versions of one record that wait for the user's choice
const MOST_VERSIONS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Note,
    Task,
    Project,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Task => "task",
            Self::Project => "project",
        }
    }

    fn fields(self) -> &'static [(&'static str, Type)] {
        use Type::{Text, Time, Yes};
        match self {
            Self::Note => &[("title", Text), ("text", Text), ("project", Text)],
            Self::Task => &[
                ("title", Text),
                ("text", Text),
                ("done", Yes),
                ("due", Time),
                ("project", Text),
            ],
            Self::Project => &[("name", Text), ("archived", Yes)],
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Type {
    Text,
    Yes,
    Time,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Value {
    Text(String),
    Yes(bool),
    /// Seconds since 1970, or none
    Time(Option<i64>),
}

impl Value {
    fn is(&self) -> Type {
        match self {
            Self::Text(_) => Type::Text,
            Self::Yes(_) => Type::Yes,
            Self::Time(_) => Type::Time,
        }
    }
}

/// Stays the same for the whole life of a record, on every device.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RecordId(String);

impl RecordId {
    /// `random` must be new for every record.
    pub fn new(kind: Kind, random: [u8; 16]) -> Self {
        Self(format!("{}-{}", kind.name(), hex(&random)))
    }

    pub fn kind(&self) -> Kind {
        [Kind::Note, Kind::Task, Kind::Project]
            .into_iter()
            .find(|k| self.0.split('-').next() == Some(k.name()))
            .expect("checked when made")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RecordId {
    type Error = anyhow::Error;

    fn try_from(text: String) -> Result<Self> {
        let known = text.split_once('-').is_some_and(|(kind, rest)| {
            matches!(kind, "note" | "task" | "project") && is_hex(rest, 32)
        });
        ensure!(known, "this is not the name of a note, task or project");
        Ok(Self(text))
    }
}

impl From<RecordId> for String {
    fn from(id: RecordId) -> Self {
        id.0
    }
}

/// The digest of an edit, so two different edits never share one.
pub type EditId = String;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub field: String,
    pub value: Value,
    /// The device it was made on
    pub by: String,
    /// When that device says it was made. Only to show, never to decide.
    pub at: i64,
    /// Makes the digest unpredictable, so it tells nothing about an erased text
    random: String,
}

impl Edit {
    fn id(&self, record: &RecordId) -> Result<EditId> {
        Ok(hex(&Sha256::digest(serde_json::to_vec(&(record, self))?)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deleted {
    pub at: i64,
    pub by: String,
}

/// Who makes a change, and when. `random` must be new for every change.
#[derive(Debug, Clone, Copy)]
pub struct Author<'a> {
    pub device: &'a str,
    pub now: i64,
    pub random: [u8; 16],
}

/// What is known of one field
#[derive(Debug, PartialEq)]
pub enum Field<'a> {
    Empty,
    One(&'a Value),
    /// Changed at the same time on several devices; the user has to choose.
    Conflict(Vec<(&'a EditId, &'a Edit)>),
}

/// A whole record, or only what changed in it: both are joined the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: RecordId,
    pub deleted: Option<Deleted>,
    versions: BTreeMap<EditId, Edit>,
    replaced: BTreeSet<EditId>,
}

impl Record {
    pub fn new(id: RecordId) -> Self {
        Self {
            id,
            deleted: None,
            versions: BTreeMap::new(),
            replaced: BTreeSet::new(),
        }
    }

    pub fn field(&self, name: &str) -> Field<'_> {
        let all: Vec<_> = self
            .versions
            .iter()
            .filter(|(_, e)| e.field == name)
            .collect();
        match all.as_slice() {
            [] => Field::Empty,
            // The same text written twice is no conflict.
            [first, rest @ ..] if rest.iter().all(|e| e.1.value == first.1.value) => {
                Field::One(&first.1.value)
            }
            _ => Field::Conflict(all),
        }
    }

    /// Fields that wait for the user's choice. A deleted record has none; see
    /// [`Record::changed_after_deletion`].
    pub fn conflicts(&self) -> Vec<&'static str> {
        if self.deleted.is_some() {
            return Vec::new();
        }
        let fields = self.id.kind().fields().iter().map(|f| f.0);
        fields
            .filter(|f| matches!(self.field(f), Field::Conflict(_)))
            .collect()
    }

    /// Edits another device made without knowing of the deletion. The record
    /// stays deleted; the user can copy them into a new one, or delete again.
    pub fn changed_after_deletion(&self) -> Vec<&Edit> {
        match self.deleted {
            Some(_) => self.versions.values().collect(),
            None => Vec::new(),
        }
    }

    /// Write one field. Returns only the change, to send to other devices.
    pub fn change(&mut self, field: &str, value: Value, by: Author) -> Result<Self> {
        ensure!(
            !matches!(self.field(field), Field::Conflict(_)),
            "{field} was changed on two devices at the same time; choose a version first"
        );
        let seen = self.versions.iter().filter(|(_, e)| e.field == field);
        let seen: Vec<EditId> = seen.map(|(id, _)| id.clone()).collect();
        self.write(field, value, seen, by)
    }

    /// End a conflict. `seen` are the versions the user was shown; one that
    /// arrived since then is not lost but stays in conflict with the choice.
    pub fn resolve(
        &mut self,
        field: &str,
        value: Value,
        seen: &[EditId],
        by: Author,
    ) -> Result<Self> {
        for id in seen {
            ensure!(
                self.versions.get(id).is_some_and(|e| e.field == field),
                "the versions of {field} changed meanwhile; look at them again"
            );
        }
        self.write(field, value, seen.to_vec(), by)
    }

    fn write(&mut self, field: &str, value: Value, seen: Vec<EditId>, by: Author) -> Result<Self> {
        ensure!(
            self.deleted.is_none(),
            "this was deleted; make a new one instead"
        );
        let edit = Edit {
            field: field.into(),
            value,
            by: by.device.into(),
            at: by.now,
            random: hex(&by.random),
        };
        let id = edit.id(&self.id)?;
        ensure!(
            !self.versions.contains_key(&id) && !self.replaced.contains(&id),
            "this edit was already made"
        );
        let mut change = Self::new(self.id.clone());
        change.versions.insert(id, edit);
        change.replaced.extend(seen);
        self.join(&change)?;
        Ok(change)
    }

    /// Erase the content for good and leave a marker, so that an older copy
    /// cannot bring it back.
    pub fn delete(&mut self, by: Author) -> Result<Self> {
        let mut change = Self::new(self.id.clone());
        change.deleted = Some(Deleted {
            at: by.now,
            by: by.device.into(),
        });
        change.replaced.extend(self.versions.keys().cloned());
        self.join(&change)?;
        Ok(change)
    }

    /// Take in what another device sent. Returns whether anything was new.
    /// Nothing changes if any part of it is wrong.
    pub fn join(&mut self, other: &Self) -> Result<bool> {
        ensure!(self.id == other.id, "these are two different records");
        other.check()?;
        let mut all = self.clone();
        all.replaced.extend(other.replaced.iter().cloned());
        for (id, edit) in &other.versions {
            all.versions.insert(id.clone(), edit.clone());
        }
        all.versions.retain(|id, _| !all.replaced.contains(id));
        all.deleted = match (&self.deleted, &other.deleted) {
            (Some(a), Some(b)) => Some(a.min(b).clone()),
            (a, b) => a.as_ref().or(b.as_ref()).cloned(),
        };
        all.within_limits()?;
        let new = all != *self;
        *self = all;
        Ok(new)
    }

    fn within_limits(&self) -> Result<()> {
        ensure!(
            self.versions.len() <= MOST_VERSIONS,
            "too many versions wait for a choice; choose between them first"
        );
        ensure!(
            self.versions.len() + self.replaced.len() <= MOST_EDITS,
            "this was edited too many times; copy it into a new one and delete it"
        );
        Ok(())
    }

    /// Everything that came from outside is checked before it is used.
    fn check(&self) -> Result<()> {
        self.within_limits()?;
        ensure!(
            self.replaced.iter().all(|id| is_hex(id, 64)),
            "a replaced edit has a wrong name"
        );
        if let Some(d) = &self.deleted {
            ensure!(is_device(&d.by), "a deletion has a wrong device name");
        }
        for (id, e) in &self.versions {
            let mut fields = self.id.kind().fields().iter();
            let (_, wanted) = fields
                .find(|f| f.0 == e.field)
                .with_context(|| format!("a {} has no such field", self.id.kind().name()))?;
            ensure!(*wanted == e.value.is(), "{} has the wrong type", e.field);
            if let Value::Text(t) = &e.value {
                ensure!(
                    t.len() <= MOST_TEXT,
                    "{} is longer than {} KB",
                    e.field,
                    MOST_TEXT / 1024
                );
            }
            ensure!(is_device(&e.by), "an edit has a wrong device name");
            ensure!(is_hex(&e.random, 32), "an edit has a wrong random part");
            ensure!(*id == e.id(&self.id)?, "an edit does not match its digest");
        }
        Ok(())
    }
}

/// Where records are kept.
pub trait Storage {
    fn ids(&self) -> Result<Vec<RecordId>>;

    fn load(&self, id: &RecordId) -> Result<Option<Record>>;

    /// Give `work` the saved record, or a new empty one, and save the result.
    /// Must be one transaction, and save nothing if `work` fails.
    fn update(
        &mut self,
        id: &RecordId,
        work: &mut dyn FnMut(&mut Record) -> Result<()>,
    ) -> Result<()>;
}

/// Take in a record or a change from another device. Returns whether anything
/// was new, so repeating it is harmless.
pub fn receive(to: &mut dyn Storage, from: &Record) -> Result<bool> {
    let mut new = false;
    to.update(&from.id, &mut |mine| {
        new = mine.join(from)?;
        Ok(())
    })?;
    Ok(new)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_device(name: &str) -> bool {
    (1..=128).contains(&name.len()) && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repeatable random numbers for the tests
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % sides as u64) as usize
        }
        fn bytes(&mut self) -> [u8; 16] {
            std::array::from_fn(|_| self.roll(256) as u8)
        }
        fn shuffle<T>(&mut self, all: &mut [T]) {
            for i in (1..all.len()).rev() {
                all.swap(i, self.roll(i + 1));
            }
        }
    }

    fn by(device: &str, n: u8) -> Author<'_> {
        Author {
            device,
            now: 100,
            random: [n; 16],
        }
    }

    fn text(t: &str) -> Value {
        Value::Text(t.into())
    }

    fn note() -> Record {
        Record::new(RecordId::new(Kind::Note, [7; 16]))
    }

    #[test]
    fn different_fields_join_and_repeats_do_nothing() {
        let mut a = note();
        let first = a.change("title", text("tea"), by("mac", 1)).unwrap();
        let mut b = note();
        assert!(b.join(&first).unwrap());
        assert!(!b.join(&first).unwrap());
        let one = a.change("title", text("green tea"), by("mac", 2)).unwrap();
        let two = b
            .change("text", text("80 degrees"), by("phone", 3))
            .unwrap();
        a.join(&two).unwrap();
        b.join(&one).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.field("title"), Field::One(&text("green tea")));
        assert_eq!(a.field("text"), Field::One(&text("80 degrees")));
        assert!(a.conflicts().is_empty());
        // An old edit that arrives late changes nothing.
        assert!(!a.join(&first).unwrap());
        assert!(a.change("title", text("tea"), by("mac", 1)).is_err());
    }

    #[test]
    fn edits_at_the_same_time_both_stay_until_the_user_chooses() {
        let mut a = note();
        a.change("title", text("tea"), by("mac", 1)).unwrap();
        let mut b = a.clone();
        let mut c = a.clone();
        a.change("title", text("green"), by("mac", 2)).unwrap();
        b.change("title", text("black"), by("phone", 3)).unwrap();
        let late = c.change("title", text("white"), by("tablet", 4)).unwrap();
        a.join(&b).unwrap();
        assert_eq!(a.conflicts(), ["title"]);
        let Field::Conflict(both) = a.field("title") else {
            panic!("no conflict")
        };
        let mut values: Vec<_> = both.iter().map(|v| v.1.value.clone()).collect();
        values.sort();
        assert_eq!(values, [text("black"), text("green")]);
        let seen: Vec<EditId> = both.iter().map(|v| v.0.clone()).collect();
        let e = a.change("title", text("x"), by("mac", 5)).unwrap_err();
        assert!(e.to_string().contains("choose a version"));
        // The third version arrives while the user is choosing.
        a.join(&late).unwrap();
        let choice = a
            .resolve("title", text("green"), &seen, by("mac", 6))
            .unwrap();
        let Field::Conflict(left) = a.field("title") else {
            panic!("the late version was lost")
        };
        assert_eq!(left.len(), 2);
        assert!(a.resolve("title", text("x"), &seen, by("mac", 7)).is_err());
        b.join(&choice).unwrap();
        assert_eq!(b.field("title"), Field::One(&text("green")));
        // The same words on two devices are no conflict.
        let mut d = b.clone();
        b.change("title", text("same"), by("mac", 8)).unwrap();
        d.change("title", text("same"), by("phone", 9)).unwrap();
        b.join(&d).unwrap();
        assert_eq!(b.field("title"), Field::One(&text("same")));
        b.change("title", text("next"), by("mac", 10)).unwrap();
        assert_eq!(b.field("title"), Field::One(&text("next")));
    }

    #[test]
    fn what_was_deleted_never_returns_and_unseen_edits_are_not_lost() {
        let mut a = note();
        let old = a.change("text", text("secret"), by("mac", 1)).unwrap();
        let copy = a.clone();
        let mut b = a.clone();
        let marker = a.delete(by("mac", 2)).unwrap();
        assert!(!serde_json::to_string(&a).unwrap().contains("secret"));
        a.join(&old).unwrap();
        a.join(&copy).unwrap();
        assert!(a.deleted.is_some());
        assert_eq!(a.field("text"), Field::Empty);
        assert!(a.change("text", text("x"), by("mac", 3)).is_err());
        let seen = b.change("text", text("more"), by("phone", 4)).unwrap();
        a.join(&seen).unwrap();
        b.join(&marker).unwrap();
        assert_eq!(a, b);
        assert!(a.deleted.is_some() && a.conflicts().is_empty());
        assert_eq!(a.changed_after_deletion()[0].value, text("more"));
        a.delete(by("mac", 5)).unwrap();
        a.join(&b).unwrap();
        assert!(a.changed_after_deletion().is_empty());
        // A device that only ever hears of the deletion agrees.
        let mut c = note();
        c.join(&marker).unwrap();
        c.join(&old).unwrap();
        assert!(c.deleted.is_some() && c.changed_after_deletion().is_empty());
    }

    #[test]
    fn every_order_of_arrival_gives_the_same_result() {
        let kinds = [Kind::Note, Kind::Task, Kind::Project];
        let (mut conflicts, mut deletions) = (0, 0);
        for seed in 1..=400 {
            let mut dice = Dice(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
            let id = RecordId::new(kinds[dice.roll(3)], dice.bytes());
            let mut devices = vec![Record::new(id.clone()); 4];
            let mut sent: Vec<Record> = Vec::new();
            for step in 0..30 {
                let at = dice.roll(4);
                let device = format!("device {at}");
                let author = Author {
                    device: &device,
                    now: dice.roll(1000) as i64,
                    random: dice.bytes(),
                };
                if !sent.is_empty() && dice.roll(2) == 0 {
                    let one = &sent[dice.roll(sent.len())];
                    devices[at].join(one).unwrap();
                } else if dice.roll(40) == 0 {
                    sent.push(devices[at].delete(author).unwrap());
                } else if devices[at].deleted.is_none() {
                    let fields = id.kind().fields();
                    let (field, wanted) = &fields[dice.roll(fields.len())];
                    let value = match wanted {
                        Type::Text => text(&format!("words {step}")),
                        Type::Yes => Value::Yes(dice.roll(2) == 0),
                        Type::Time => Value::Time(Some(step)),
                    };
                    let seen: Vec<EditId> = match devices[at].field(field) {
                        Field::Conflict(v) => v.iter().map(|v| v.0.clone()).collect(),
                        _ => Vec::new(),
                    };
                    let d = &mut devices[at];
                    sent.push(if seen.is_empty() {
                        d.change(field, value, author).unwrap()
                    } else {
                        d.resolve(field, value, &seen, author).unwrap()
                    });
                }
            }
            // Whole copies travel as well as single changes.
            sent.extend(devices.iter().cloned());
            let mut results = Vec::new();
            for _ in 0..10 {
                let mut all: Vec<&Record> = sent.iter().chain(&sent).collect();
                dice.shuffle(&mut all);
                let mut new = Record::new(id.clone());
                for r in all {
                    new.join(r).unwrap();
                }
                results.push(new);
            }
            // The rule itself: what nobody replaced is still there.
            let gone: BTreeSet<_> = sent.iter().flat_map(|r| &r.replaced).collect();
            let kept: BTreeSet<_> = sent
                .iter()
                .flat_map(|r| r.versions.keys())
                .filter(|id| !gone.contains(id))
                .collect();
            assert_eq!(results[0].versions.keys().collect::<BTreeSet<_>>(), kept);
            assert!(results.iter().all(|r| *r == results[0]), "seed {seed}");
            for mut d in devices {
                for r in &sent {
                    d.join(r).unwrap();
                }
                assert_eq!(d, results[0], "seed {seed}");
            }
            conflicts += results[0].conflicts().len();
            deletions += usize::from(results[0].deleted.is_some());
        }
        assert!(conflicts > 50 && deletions > 50, "{conflicts} {deletions}");
    }

    #[test]
    fn wrong_records_are_refused_whole() {
        let mut a = note();
        let good = a.change("title", text("tea"), by("mac", 1)).unwrap();
        let json = serde_json::to_string(&good).unwrap();
        let before = a.clone();
        let refuse = |json: String| {
            let mut mine = before.clone();
            let done = serde_json::from_str::<Record>(&json)
                .map_err(anyhow::Error::from)
                .and_then(|r| mine.join(&r));
            assert!(done.is_err(), "{json}");
            assert_eq!(mine, before);
        };
        refuse(json.replace("tea", "coffee"));
        refuse(json.replace("\"mac\"", "\"phone\""));
        refuse(json.replace("title", "name"));
        refuse(json.replace("{\"text\":\"tea\"}", "{\"yes\":true}"));
        refuse(json.replace("note-", "task-"));
        refuse(json.replace("note-", "../"));
        refuse(json.replace("\"replaced\":[]", "\"replaced\":[\"x\"]"));
        refuse(json.replace("\"replaced\":[]", "\"replaced\":[],\"more\":1"));
        let long = text(&"x".repeat(MOST_TEXT + 1));
        assert!(a.change("title", long, by("mac", 2)).is_err());
        assert!(a.change("title", Value::Yes(true), by("mac", 2)).is_err());
        assert!(a.change("title", text("x"), by("a\nb", 2)).is_err());
        assert_eq!(a, before);
        let mut many = note();
        many.replaced
            .extend((0..=MOST_EDITS).map(|n| format!("{n:064x}")));
        assert!(a.join(&many).is_err());
        assert_eq!(a, before);
        let other = Record::new(RecordId::new(Kind::Note, [8; 16]));
        assert!(a.join(&other).is_err());
    }

    /// A storage that loses its power in the middle when told to
    #[derive(Default)]
    struct Memory {
        all: BTreeMap<RecordId, String>,
        fail: bool,
    }
    impl Storage for Memory {
        fn ids(&self) -> Result<Vec<RecordId>> {
            Ok(self.all.keys().cloned().collect())
        }
        fn load(&self, id: &RecordId) -> Result<Option<Record>> {
            let r = self.all.get(id).map(|t| serde_json::from_str(t));
            Ok(r.transpose()?)
        }
        fn update(
            &mut self,
            id: &RecordId,
            work: &mut dyn FnMut(&mut Record) -> Result<()>,
        ) -> Result<()> {
            let mut r = self.load(id)?.unwrap_or_else(|| Record::new(id.clone()));
            work(&mut r)?;
            ensure!(!self.fail, "the power went off");
            self.all.insert(id.clone(), serde_json::to_string(&r)?);
            Ok(())
        }
    }

    #[test]
    fn a_stop_while_saving_is_repaired_by_receiving_again() {
        let mut from = note();
        let change = from.change("title", text("tea"), by("mac", 1)).unwrap();
        let mut to = Memory {
            fail: true,
            ..Default::default()
        };
        assert!(receive(&mut to, &change).is_err());
        assert!(to.ids().unwrap().is_empty());
        to.fail = false;
        assert!(receive(&mut to, &change).unwrap());
        assert!(!receive(&mut to, &change).unwrap());
        assert_eq!(to.load(&from.id).unwrap().unwrap(), from);
    }
}

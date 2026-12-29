//! One run from the request to the receipt. The order is always the same:
//! reserve the maximum, run, write down what was measured, settle once.
//!
//! Each step is saved before the next begins, so after a crash the record
//! says what is still to do:
//!
//! | state | what happens after a crash |
//! |---|---|
//! | `reserving`, `running` | the reservation is released, nothing is charged |
//! | `releasing` | releasing is tried again |
//! | `ran` | settling is tried again, with the measured amounts |
//!
//! What the model wrote is kept for [`KEEP`] seconds, so that a client can
//! come back after a lost connection. The question is never saved.

use crate::{
    Billing, Call, Chat, Choice, Code, End, Error, Funding, Models, Reserve, Result, Store, Used,
    Who, digest, internal, random,
    route::{self, Needs},
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

/// Seconds that the text of a finished run can still be read
pub const KEEP: i64 = 86_400;
/// Bytes one run may write
const MOST_TEXT: usize = 4 << 20;

pub(crate) const TABLES: &str = "
    CREATE TABLE runs (
        id TEXT PRIMARY KEY, account TEXT NOT NULL, project TEXT NOT NULL,
        key TEXT NOT NULL REFERENCES keys, route TEXT NOT NULL, idem TEXT, digest TEXT NOT NULL,
        model TEXT NOT NULL, choice TEXT NOT NULL, input_price INTEGER NOT NULL,
        output_price INTEGER NOT NULL, max_units INTEGER NOT NULL, max_paid INTEGER NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('reserving', 'running', 'ran', 'releasing',
            'completed', 'cancelled', 'failed', 'refused')),
        outcome TEXT, owner TEXT NOT NULL, reservation TEXT, cancel INTEGER NOT NULL DEFAULT 0,
        created INTEGER NOT NULL, finished INTEGER, finish TEXT,
        input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0,
        units INTEGER NOT NULL DEFAULT 0, paid INTEGER NOT NULL DEFAULT 0,
        receipt TEXT, error TEXT, UNIQUE (key, route, idem)
    ) STRICT;
    CREATE INDEX runs_open ON runs (state) WHERE state IN ('reserving', 'running', 'ran', 'releasing');
    CREATE TABLE events (
        run TEXT NOT NULL REFERENCES runs, seq INTEGER NOT NULL, kind TEXT NOT NULL,
        data TEXT NOT NULL, PRIMARY KEY (run, seq)
    ) STRICT;";

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Unfinished runs at once, for one key and for all
    pub per_key: i64,
    pub all: i64,
    /// Longest time one run may take
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_key: 4,
            all: 16,
            time: Duration::from_secs(600),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub id: String,
    /// `queued`, `running`, `settling`, `completed`, `cancelled`, `failed` or
    /// `refused`
    pub status: String,
    pub model: String,
    pub choice: Value,
    pub created: i64,
    pub finished: Option<i64>,
    /// `stop`, `length` or `cancelled`
    pub finish: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub units: i64,
    pub paid_micro_usd: i64,
    pub receipt: Option<String>,
    pub error: Option<Value>,
}

impl Run {
    /// Why there is no complete answer, if there is none
    pub fn problem(&self) -> Option<Error> {
        let e = self.error.as_ref()?;
        let code = [
            Code::NoModel,
            Code::Limit,
            Code::Unavailable,
            Code::NotSetUp,
            Code::Cancelled,
        ]
        .into_iter()
        .find(|c| e["code"] == json!(c))
        .unwrap_or(Code::Internal);
        Some(Error::new(code, e["message"].as_str().unwrap_or("")))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub seq: i64,
    /// `start`, `text` or `end`. Nothing comes after `end`.
    pub kind: String,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    pub run: String,
    /// The same request had already been made: this is its run.
    pub repeated: bool,
}

type Active = HashMap<String, (Arc<AtomicBool>, Instant)>;

pub struct Gateway {
    pub store: Store,
    pub models: Arc<dyn Models>,
    pub billing: Arc<dyn Billing>,
    limits: Limits,
    /// Names this process in the record. Its file stays locked while the
    /// process lives, so others can tell a slow run from a dead one.
    owner: String,
    folder: PathBuf,
    _lock: File,
    active: Mutex<Active>,
    ticking: AtomicBool,
}

/// Takes a run off the list of active ones, also after a panic, so that
/// [`Gateway::tick`] can finish it.
struct Working<'a>(&'a Gateway, &'a str);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.0.active().remove(self.1);
    }
}

struct Record {
    account: String,
    project: String,
    model: String,
    input_price: i64,
    output_price: i64,
    max_units: i64,
    max_paid: i64,
    state: String,
    reservation: Option<String>,
    input: u64,
    output: u64,
    units: i64,
}

fn row(db: &Connection, run: &str) -> Result<Record> {
    Ok(db.query_row(
        "SELECT account, project, model, input_price, output_price, max_units, max_paid, state,
                reservation, input, output, units FROM runs WHERE id = ?",
        [run],
        |r| {
            Ok(Record {
                account: r.get(0)?,
                project: r.get(1)?,
                model: r.get(2)?,
                input_price: r.get(3)?,
                output_price: r.get(4)?,
                max_units: r.get(5)?,
                max_paid: r.get(6)?,
                state: r.get(7)?,
                reservation: r.get(8)?,
                input: r.get(9)?,
                output: r.get(10)?,
                units: r.get(11)?,
            })
        },
    )?)
}

fn view(r: &Row) -> rusqlite::Result<Run> {
    let json = |s: Option<String>| s.and_then(|s| serde_json::from_str(&s).ok());
    let state: String = r.get(1)?;
    Ok(Run {
        id: r.get(0)?,
        status: match state.as_str() {
            "reserving" => "queued".into(),
            "ran" | "releasing" => "settling".into(),
            _ => state,
        },
        model: r.get(2)?,
        choice: json(r.get(3)?).unwrap_or(Value::Null),
        created: r.get(4)?,
        finished: r.get(5)?,
        finish: r.get(6)?,
        input_tokens: r.get(7)?,
        output_tokens: r.get(8)?,
        units: r.get(9)?,
        paid_micro_usd: r.get(10)?,
        receipt: r.get(11)?,
        error: json(r.get(12)?),
    })
}

fn add_event(tx: &Transaction, run: &str, kind: &str, data: &Value) -> Result<()> {
    tx.execute(
        "INSERT INTO events SELECT ?1, coalesce(max(seq), 0) + 1, ?2, ?3 FROM events WHERE run = ?1",
        params![run, kind, data.to_string()],
    )?;
    Ok(())
}

/// The last event, written once, with everything a client needs to finish.
fn add_end(tx: &Transaction, run: &str) -> Result<()> {
    let ended: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM events WHERE run = ? AND kind = 'end')",
        [run],
        |r| r.get(0),
    )?;
    if ended {
        return Ok(());
    }
    let data = tx.query_row(
        "SELECT outcome, finish, input, output, units, error FROM runs WHERE id = ?",
        [run],
        |r| {
            let error: Option<String> = r.get(5)?;
            Ok(json!({
                "outcome": r.get::<_, Option<String>>(0)?,
                "finish": r.get::<_, Option<String>>(1)?,
                "input_tokens": r.get::<_, u64>(2)?,
                "output_tokens": r.get::<_, u64>(3)?,
                "units": r.get::<_, i64>(4)?,
                "error": error.and_then(|e| serde_json::from_str::<Value>(&e).ok()),
            }))
        },
    )?;
    add_event(tx, run, "end", &data)
}

fn error_json(e: &Error) -> String {
    json!({"code": e.code, "message": e.text}).to_string()
}

fn stopped() -> Error {
    Error::new(
        Code::Cancelled,
        "the run was cancelled or took too long; only what was already used is charged",
    )
}

impl Gateway {
    pub fn open(
        home: &Path,
        models: Arc<dyn Models>,
        billing: Arc<dyn Billing>,
        limits: Limits,
    ) -> Result<Arc<Self>> {
        let store = Store::open(home)?;
        let folder = home.join("gateway-running");
        let owner = random::<8>("")?;
        let locked = || {
            std::fs::create_dir_all(&folder)?;
            let f = File::create_new(folder.join(&owner))?;
            f.lock()?;
            Ok(f)
        };
        let lock = locked().map_err(|e: std::io::Error| internal(e))?;
        Ok(Arc::new(Self {
            store,
            models,
            billing,
            limits,
            owner,
            folder,
            _lock: lock,
            active: Mutex::default(),
            ticking: AtomicBool::new(false),
        }))
    }

    fn active(&self) -> MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Start a run and return as soon as its cost is reserved. It goes on
    /// whether or not anyone listens. `idem` is the caller's own name for this
    /// request on this route: the same again gives the same run.
    pub fn start(
        self: &Arc<Self>,
        who: &Who,
        route: &'static str,
        idem: Option<&str>,
        chat: &Chat,
        funding: Funding,
        now: i64,
    ) -> Result<Started> {
        chat.check()?;
        if funding.paid() < 0 {
            return Err(Error::new(
                Code::Invalid,
                "the paid limit cannot be below zero",
            ));
        }
        if idem.is_some_and(|k| {
            !(1..=200).contains(&k.len()) || !k.bytes().all(|b| b.is_ascii_graphic())
        }) {
            return Err(Error::new(
                Code::Invalid,
                "an Idempotency-Key has 1 to 200 visible ASCII characters without spaces",
            ));
        }
        let digest = digest(&serde_json::to_string(&(chat, funding))?);
        let known = |db: &Connection| -> Result<Option<Started>> {
            let old: Option<(String, String)> = db
                .query_row(
                    "SELECT id, digest FROM runs WHERE key = ? AND route = ? AND idem = ?",
                    params![who.key, route, idem],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match old {
                Some((_, d)) if d != digest => Err(Error::new(
                    Code::Conflict,
                    "this Idempotency-Key was already used for a different request",
                )),
                Some((run, _)) => Ok(Some(Started {
                    run,
                    repeated: true,
                })),
                None => Ok(None),
            }
        };
        if let Some(old) = known(&self.store.db())? {
            return Ok(old);
        }

        // From here on the exact version is fixed.
        let models = self.models.list(&who.account)?;
        let wishes = &chat.langrad;
        let choice = route::choose(
            &models,
            &chat.model,
            &Needs {
                place: wishes.place.map_or(who.place, |p| p.min(who.place)),
                regions: &wishes.regions,
                capabilities: &wishes.capabilities,
                input: &|m| {
                    self.models
                        .count(&m.revision(), &chat.messages)
                        .unwrap_or_else(|| chat.most_input())
                },
                output: chat.max_tokens,
                max_units: wishes.max_units,
                funding,
                task: wishes.task.as_deref().unwrap_or("general"),
                min_quality: wishes.min_quality,
                allow_fallback: wishes.allow_fallback,
            },
        )?;
        let model = models
            .iter()
            .find(|m| m.revision() == choice.model)
            .ok_or_else(|| internal("the chosen model is gone"))?;

        let run = random::<16>("run_")?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.active()
            .insert(run.clone(), (cancel.clone(), Instant::now()));
        let started = self.begin(
            who, route, idem, funding, now, &run, &digest, &choice, model, &known,
        );
        match started {
            Ok(None) => {}
            Ok(Some(old)) => {
                self.active().remove(&run);
                return Ok(old);
            }
            Err(e) => {
                self.active().remove(&run);
                return Err(e);
            }
        }
        let call = Call {
            run: run.clone(),
            model: choice.model,
            messages: chat.messages.clone(),
            max_tokens: choice.max_output,
            temperature: chat.temperature,
            top_p: chat.top_p,
            seed: chat.seed,
        };
        let me = self.clone();
        let thread = std::thread::Builder::new()
            .name("run".into())
            .spawn(move || {
                let since = Instant::now();
                let id = call.run.clone();
                let _working = Working(&me, &id);
                if let Err(e) = me.work(&call, &cancel, now, since) {
                    eprintln!("gateway: {id} stopped at \"{e}\"; it is tried again later");
                }
            });
        if let Err(e) = thread {
            self.active().remove(&run);
            let e = internal(e);
            self.release_after(&run, "failed", &e, now)?;
            return Err(e);
        }
        Ok(Started {
            run,
            repeated: false,
        })
    }

    /// Record the run, then reserve. A run that is already known is returned.
    #[allow(clippy::too_many_arguments)]
    fn begin(
        &self,
        who: &Who,
        route: &str,
        idem: Option<&str>,
        funding: Funding,
        now: i64,
        run: &str,
        digest: &str,
        choice: &Choice,
        model: &route::Model,
        known: &dyn Fn(&Connection) -> Result<Option<Started>>,
    ) -> Result<Option<Started>> {
        let old = self.store.change(|tx| {
            if let Some(old) = known(tx)? {
                return Ok(Some(old));
            }
            self.check_limits(tx, who, choice.max_units, funding.paid(), now)?;
            tx.execute(
                "INSERT INTO runs (id, account, project, key, route, idem, digest, model, choice,
                     input_price, output_price, max_units, max_paid, state, owner, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 'reserving', ?14, ?15)",
                params![
                    run,
                    who.account,
                    who.project,
                    who.key,
                    route,
                    idem,
                    digest,
                    choice.model,
                    serde_json::to_string(choice)?,
                    model.input_price,
                    model.output_price,
                    choice.max_units,
                    funding.paid(),
                    self.owner,
                    now
                ],
            )?;
            Ok(None)
        })?;
        if old.is_some() {
            return Ok(old);
        }
        match self.reserve(run, now) {
            Ok(reservation) => {
                self.store.change(|tx| {
                    tx.execute(
                        "UPDATE runs SET state = 'running', reservation = ?2 WHERE id = ?1",
                        [run, &reservation],
                    )?;
                    add_event(tx, run, "start", &json!({"model": choice.model}))
                })?;
                Ok(None)
            }
            Err(e) => {
                self.not_reserved(run, &e, now)?;
                Err(e)
            }
        }
    }

    fn reserve(&self, run: &str, now: i64) -> Result<String> {
        let r = row(&self.store.db(), run)?;
        self.billing.reserve(&Reserve {
            run: run.into(),
            account: r.account,
            project: r.project,
            model: r.model,
            units: r.max_units,
            funding: match r.max_paid {
                0 => Funding::IncludedOnly,
                most => Funding::PaidUpTo(most),
            },
            now,
        })
    }

    /// The key as it is now, and everything it holds or has used
    fn check_limits(
        &self,
        tx: &Transaction,
        who: &Who,
        units: i64,
        paid: i64,
        now: i64,
    ) -> Result<()> {
        let limits: Option<(Option<i64>, i64)> = tx
            .query_row(
                "SELECT most_units, most_paid FROM keys
                 WHERE id = ? AND revoked IS NULL AND expires > ?",
                params![who.key, now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((most_units, most_paid)) = limits else {
            return Err(Error::new(
                Code::Unauthorized,
                "this key was revoked or has ended",
            ));
        };
        let (used_units, used_paid): (i64, i64) = tx.query_row(
            "SELECT coalesce(sum(CASE WHEN finished_ THEN units ELSE max_units END), 0),
                    coalesce(sum(CASE WHEN finished_ THEN paid ELSE max_paid END), 0)
             FROM (SELECT *, state IN ('completed', 'cancelled', 'failed', 'refused') AS finished_
                   FROM runs WHERE key = ?)",
            [&who.key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if let Some(most) = most_units
            && units > most.saturating_sub(used_units)
        {
            return Err(Error::new(
                Code::Limit,
                format!(
                    "this can cost {units} units, but the key may use only {} more",
                    most.saturating_sub(used_units).max(0)
                ),
            ));
        }
        if paid > 0 && paid > most_paid.saturating_sub(used_paid) {
            return Err(Error::new(
                Code::Limit,
                format!(
                    "the key may spend only {} more millionths of a dollar",
                    most_paid.saturating_sub(used_paid).max(0)
                ),
            ));
        }
        let (mine, all): (i64, i64) = tx.query_row(
            "SELECT coalesce(sum(key = ?), 0), count(*) FROM runs
             WHERE state IN ('reserving', 'running')",
            [&who.key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if mine >= self.limits.per_key || all >= self.limits.all {
            return Err(Error::new(
                Code::Busy,
                "too many runs at once; wait until one has finished",
            ));
        }
        Ok(())
    }

    fn work(&self, call: &Call, cancel: &AtomicBool, start: i64, since: Instant) -> Result<()> {
        let now = || start + since.elapsed().as_secs() as i64;
        let run = &call.run;
        if self.cancel_wanted(run)? {
            return self.release_after(run, "cancelled", &stopped(), now());
        }
        let mut written = 0;
        let mut problem = None;
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.models.run(call, cancel, &mut |text| {
                if text.is_empty() || problem.is_some() {
                    return;
                }
                written += text.len();
                if written > MOST_TEXT {
                    problem = Some(Error::new(
                        Code::Unavailable,
                        "the model wrote more than allowed",
                    ));
                } else {
                    let saved = self.store.change(|tx| {
                        add_event(tx, run, "text", &json!({"text": text}))?;
                        // Another process may have asked to stop.
                        Ok(
                            tx.query_row("SELECT cancel FROM runs WHERE id = ?", [run], |r| {
                                r.get::<_, bool>(0)
                            })?,
                        )
                    });
                    match saved {
                        Ok(false) => {}
                        Ok(true) => cancel.store(true, SeqCst),
                        Err(e) => problem = Some(e),
                    }
                }
                if problem.is_some() {
                    cancel.store(true, SeqCst);
                }
            })
        }))
        .unwrap_or_else(|_| {
            Err(Error::new(
                Code::Unavailable,
                "the model stopped unexpectedly",
            ))
        });
        let done = match (problem, result) {
            (Some(e), _) | (None, Err(e)) => {
                return self.release_after(run, "failed", &e, now());
            }
            (None, Ok(done)) => done,
        };
        self.store.change(|tx| {
            let r = row(tx, run)?;
            let price = route::price(r.input_price, r.output_price, done.input, done.output);
            let (outcome, error) = match done.end {
                End::Cancelled => ("cancelled", Some(error_json(&stopped()))),
                _ => ("completed", None),
            };
            // Never more than was reserved, whatever was measured
            tx.execute(
                "UPDATE runs SET state = 'ran', outcome = ?2, finish = ?3, input = ?4, output = ?5,
                                 units = ?6, finished = ?7, error = ?8
                 WHERE id = ?1 AND state = 'running'",
                params![
                    run,
                    outcome,
                    json!(done.end).as_str(),
                    i64::try_from(done.input).unwrap_or(i64::MAX),
                    i64::try_from(done.output).unwrap_or(i64::MAX),
                    price.min(r.max_units),
                    now(),
                    error
                ],
            )?;
            Ok(())
        })?;
        self.settle(run, now())
    }

    fn cancel_wanted(&self, run: &str) -> Result<bool> {
        Ok(self
            .store
            .db()
            .query_row("SELECT cancel FROM runs WHERE id = ?", [run], |r| r.get(0))?)
    }

    /// Charge what the record says. The end of the run is announced also when
    /// billing does not answer: the amounts are fixed, only the receipt is late.
    fn settle(&self, run: &str, now: i64) -> Result<()> {
        let r = row(&self.store.db(), run)?;
        if r.state != "ran" {
            return Ok(());
        }
        let reservation = r
            .reservation
            .ok_or_else(|| internal("a run without a reservation"))?;
        let used = Used {
            units: r.units,
            input: r.input,
            output: r.output,
        };
        let settled = self.billing.settle(&reservation, &used, now);
        self.store.change(|tx| {
            if let Ok(s) = &settled {
                tx.execute(
                    "UPDATE runs SET state = outcome, receipt = ?2, paid = ?3
                     WHERE id = ?1 AND state = 'ran'",
                    params![run, s.receipt, s.paid],
                )?;
            }
            add_end(tx, run)
        })?;
        settled.map(|_| ())
    }

    /// Billing said no, or did not answer. The caller's Idempotency-Key is
    /// free again, because this run will never do anything.
    fn not_reserved(&self, run: &str, e: &Error, now: i64) -> Result<()> {
        self.store.change(|tx| {
            tx.execute(
                "UPDATE runs SET state = ?2, outcome = 'refused', idem = NULL, error = ?3,
                                 finished = ?4
                 WHERE id = ?1 AND state = 'reserving'",
                params![
                    run,
                    if e.certain() { "refused" } else { "releasing" },
                    error_json(e),
                    now
                ],
            )?;
            add_end(tx, run)
        })
    }

    fn release_after(&self, run: &str, outcome: &str, e: &Error, now: i64) -> Result<()> {
        self.store.change(|tx| {
            tx.execute(
                "UPDATE runs SET state = 'releasing', outcome = ?2, error = ?3, finished = ?4
                 WHERE id = ?1 AND state = 'running'",
                params![run, outcome, error_json(e), now],
            )?;
            Ok(())
        })?;
        self.release(run, now)
    }

    fn release(&self, run: &str, now: i64) -> Result<()> {
        let r = row(&self.store.db(), run)?;
        if r.state != "releasing" {
            return Ok(());
        }
        let released = match r.reservation {
            Some(id) => self.billing.cancel(&id, now),
            // Nobody knows whether this was reserved. Asking again for the
            // same run gives the id, and then it can be released.
            None => match self.reserve(run, now) {
                Ok(id) => self.billing.cancel(&id, now),
                Err(e) if e.certain() => Ok(()),
                Err(e) => Err(e),
            },
        };
        self.store.change(|tx| {
            if released.is_ok() {
                tx.execute(
                    "UPDATE runs SET state = outcome WHERE id = ?1 AND state = 'releasing'",
                    [run],
                )?;
            }
            add_end(tx, run)
        })?;
        released
    }

    fn dead(&self, run: &str, owner: &str) -> bool {
        if owner == self.owner {
            return !self.active().contains_key(run);
        }
        match File::open(self.folder.join(owner)) {
            Ok(f) => f.try_lock().is_ok(),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    }

    /// Finish what a crash or an outage left open, stop what takes too long
    /// and erase old answers. Returns how many runs are still open afterwards
    /// although nobody works on them.
    pub fn tick(&self, now: i64) -> Result<usize> {
        let open: Vec<(String, String, String, bool)> = {
            let db = self.store.db();
            let mut q = db.prepare(
                "SELECT id, state, owner, cancel FROM runs
                 WHERE state IN ('reserving', 'running', 'ran', 'releasing')",
            )?;
            let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut left = 0;
        for (run, state, owner, cancel) in open {
            if !self.dead(&run, &owner) {
                if let Some((flag, since)) = self.active().get(&run)
                    && (cancel || since.elapsed() > self.limits.time)
                {
                    flag.store(true, SeqCst);
                }
                continue;
            }
            let e = Error::new(
                Code::Unavailable,
                "the gateway stopped during this run; nothing was charged",
            );
            let result = match state.as_str() {
                "ran" => self.settle(&run, now),
                "running" => self.release_after(&run, "failed", &e, now),
                "reserving" => self
                    .store
                    .change(|tx| {
                        tx.execute(
                            "UPDATE runs SET state = 'releasing', outcome = 'failed', idem = NULL,
                                             error = ?2, finished = ?3
                             WHERE id = ?1 AND state = 'reserving'",
                            params![run, error_json(&e), now],
                        )?;
                        Ok(())
                    })
                    .and_then(|()| self.release(&run, now)),
                _ => self.release(&run, now),
            };
            if let Err(e) = result {
                eprintln!("gateway: {run} is still open: {e}");
                left += 1;
            }
        }
        self.store.db().execute(
            "DELETE FROM events WHERE run IN (SELECT id FROM runs WHERE finished < ?)",
            [now - KEEP],
        )?;
        Ok(left)
    }

    /// Call [`Self::tick`] every few seconds as long as the gateway exists.
    pub fn keep_ticking(self: &Arc<Self>) {
        if self.ticking.swap(true, SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(me) = weak.upgrade() {
                // A panic in one try must not end all later ones.
                let done = catch_unwind(AssertUnwindSafe(|| me.tick(learn::now()?)))
                    .unwrap_or_else(|_| Err(internal("finishing open runs panicked")));
                if let Err(e) = done {
                    eprintln!("gateway: {e}");
                }
                drop(me);
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    /// Runs of other projects do not exist for this key.
    pub fn run(&self, who: &Who, run: &str) -> Result<Run> {
        self.store
            .db()
            .query_row(
                "SELECT id, state, model, choice, created, finished, finish, input, output, units,
                        paid, receipt, error
                 FROM runs WHERE id = ? AND account = ? AND project = ?",
                [run, &who.account, &who.project],
                view,
            )
            .optional()?
            .ok_or_else(|| Error::new(Code::Missing, "there is no such run"))
    }

    /// Ask a run to stop. What was used until then is charged. A run that has
    /// already ended stays as it is.
    pub fn cancel(&self, who: &Who, run: &str) -> Result<Run> {
        self.run(who, run)?;
        self.store.db().execute(
            "UPDATE runs SET cancel = 1 WHERE id = ? AND state IN ('reserving', 'running')",
            [run],
        )?;
        if let Some((flag, _)) = self.active().get(run) {
            flag.store(true, SeqCst);
        }
        self.run(who, run)
    }

    /// Events after the number `after`, and whether the end is among all of them
    fn events(&self, run: &str, after: i64) -> Result<(Vec<Event>, bool)> {
        let db = self.store.db();
        let mut q = db.prepare(
            "SELECT seq, kind, data FROM events WHERE run = ? AND seq > ? ORDER BY seq LIMIT 500",
        )?;
        let rows = q.query_map(params![run, after], |r| {
            Ok(Event {
                seq: r.get(0)?,
                kind: r.get(1)?,
                data: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(Value::Null),
            })
        })?;
        let list = rows.collect::<Result<Vec<_>, _>>()?;
        let ended = db.query_row(
            "SELECT EXISTS (SELECT 1 FROM events WHERE run = ? AND kind = 'end')",
            [run],
            |r| r.get(0),
        )?;
        Ok((list, ended))
    }

    /// Whether the events of a run can still be read
    pub fn readable(&self, who: &Who, run: &str) -> Result<()> {
        // In this order, because the end is saved together with the status.
        let status = self.run(who, run)?.status;
        if ["queued", "running", "settling"].contains(&status.as_str()) || self.events(run, 0)?.1 {
            return Ok(());
        }
        Err(Error::new(
            Code::Missing,
            "the text of this run is no longer kept; its usage and receipt are",
        ))
    }

    /// Give every event after `after` to `each`, waiting for new ones, until
    /// the run ends or `each` returns false. It gets None now and then while
    /// there is nothing new. Leaving does not stop the run.
    pub fn follow(
        &self,
        who: &Who,
        run: &str,
        mut after: i64,
        each: &mut dyn FnMut(Option<&Event>) -> bool,
    ) -> Result<()> {
        let mut quiet = Instant::now();
        loop {
            self.readable(who, run)?;
            let (list, ended) = self.events(run, after)?;
            if list.is_empty() {
                if ended {
                    return Ok(());
                }
                if quiet.elapsed() > Duration::from_secs(1) {
                    quiet = Instant::now();
                    if !each(None) {
                        return Ok(());
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            quiet = Instant::now();
            for e in &list {
                after = e.seq;
                if !each(Some(e)) || e.kind == "end" {
                    return Ok(());
                }
            }
        }
    }

    /// What the run has written so far
    pub fn text(&self, who: &Who, run: &str) -> Result<String> {
        self.run(who, run)?;
        let (mut all, mut after) = (String::new(), 0);
        loop {
            let (list, _) = self.events(run, after)?;
            let Some(last) = list.last() else {
                return Ok(all);
            };
            after = last.seq;
            for e in &list {
                if e.kind == "text" {
                    all += e.data["text"].as_str().unwrap_or("");
                }
            }
        }
    }

    /// Models this key can use at some time, with their prices and results
    pub fn models(&self, who: &Who) -> Result<Vec<route::Model>> {
        let mut all = self.models.list(&who.account)?;
        all.retain(|m| m.valid() && m.licensed && m.place <= who.place);
        all.sort_by(|a, b| (&a.name, a.version).cmp(&(&b.name, b.version)));
        Ok(all)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        // The lock ends with the file; without the file a run counts as left.
        let _ = std::fs::remove_file(self.folder.join(&self.owner));
    }
}

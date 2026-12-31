//! The side of the owner: takes questions, lets the worker answer one at a
//! time, and sends the answer in pieces.

use crate::{
    Ask, Card, Event, Key, Reply,
    away::{away_card, done, left, read_left},
    listed, messages_for,
    net::{Net, now, random},
    opened, sealed,
};
use anyhow::Result;
use std::{
    collections::{HashSet, VecDeque},
    ops::ControlFlow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

/// Writes answers. Visitors are strangers, so an implementation must give
/// them words only: no files, no notes, no actions.
pub trait Answerer: Send + 'static {
    /// `piece` gets the answer as it is written, and can end it.
    fn answer(&mut self, ask: &Ask, piece: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<()>;
}

/// Decides whether a visitor gets an answer.
pub trait Door: Send + 'static {
    /// `Err` holds what the visitor is told instead of an answer.
    fn enter(&mut self, visitor: &str, ask: &Ask) -> Result<(), String>;
    /// The answer could not be given.
    fn give_back(&mut self, _visitor: &str, _ask: &Ask) {}
}

/// Everybody may ask, up to a number of answers in an hour.
pub struct Open {
    pub most: usize,
    given: VecDeque<Instant>,
}

impl Open {
    pub fn new(most: usize) -> Self {
        Self {
            most,
            given: VecDeque::new(),
        }
    }
}

impl Door for Open {
    fn enter(&mut self, _: &str, _: &Ask) -> Result<(), String> {
        let hour = Duration::from_secs(3600);
        self.given.retain(|t| t.elapsed() < hour);
        if self.given.len() >= self.most {
            return Err("This worker has answered enough for now. Try again later.".into());
        }
        self.given.push_back(Instant::now());
        Ok(())
    }

    fn give_back(&mut self, _: &str, _: &Ask) {
        self.given.pop_back();
    }
}

/// The away desk, where visitors leave sealed questions while this computer
/// is off (`crate::away`). It cannot read them.
pub trait Desk: Send + Sync {
    fn put(&self, e: &Event) -> Result<()>;
    /// What waits for the owner of `key`
    fn waiting(&self, key: &str) -> Result<Vec<Event>>;
}

pub struct Shared {
    pub key: Key,
    pub card: Card,
    pub relays: Vec<String>,
    /// Stand in the public list
    pub listed: bool,
    /// Take questions that were left while this computer was off
    pub desk: Option<Arc<dyn Desk>>,
}

/// Take a worker off the desk, with everything that waits for it there.
pub fn leave_desk(desk: &dyn Desk, key: &Key) -> Result<()> {
    desk.put(&away_card(key, None, now(), &random()?)?)
}

/// What happens, for the owner to see. It holds no words of visitors.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Connected(usize),
    Answered {
        visitor: String,
    },
    /// Questions that were left while this computer was off, found now
    Left(usize),
    Refused {
        visitor: String,
        why: String,
    },
    Failed(String),
}

/// Questions that may wait. More would only make everybody wait.
const WAITING: usize = 4;
/// Pieces are collected this long, because relays limit the number of messages.
const COLLECT: Duration = Duration::from_millis(400);

/// The desk is asked this often for what was left.
const LOOK: Duration = Duration::from_secs(300);
/// The card at the desk is written again this often; the desk keeps it 30 days.
const CARD_AGAIN: Duration = Duration::from_secs(6 * 3600);

struct Job {
    visitor: String,
    ask: Ask,
    /// The number of the event at the desk, for a question that was left
    left: Option<String>,
}

/// Writes the card and returns what is new at the desk.
fn look(
    desk: &dyn Desk,
    s: &Shared,
    carded: &mut Option<Instant>,
    seen: &mut HashSet<String>,
) -> Result<Vec<Event>> {
    if carded.is_none_or(|t| t.elapsed() > CARD_AGAIN) {
        desk.put(&away_card(&s.key, Some(&s.card), now(), &random()?)?)?;
        *carded = Some(Instant::now());
    }
    let mut new = desk.waiting(&s.key.public())?;
    new.retain(|e| seen.insert(e.id.clone()));
    Ok(new)
}

type Queue = Arc<Mutex<VecDeque<Job>>>;

/// Answers until `stop` is set. A worker in the list is taken off at the end.
pub fn run(
    s: &Shared,
    answerer: impl Answerer,
    mut door: impl Door,
    stop: &Arc<AtomicBool>,
    mut news: impl FnMut(News),
) -> Result<()> {
    let me = s.key.public();
    let mut net = Net::open(&s.relays, &me, messages_for);
    let queue = Queue::default();
    let (to_us, replies) = channel::<Out>();
    let writer = {
        let (queue, stop) = (queue.clone(), stop.clone());
        thread::spawn(move || write(answerer, &queue, &stop, &to_us))
    };
    let mut renewed: Option<Instant> = None;
    let mut connected = 0;
    let (mut looked, mut carded): (Option<Instant>, Option<Instant>) = (None, None);
    let mut seen = HashSet::new();
    let mut backlog: VecDeque<Event> = VecDeque::new();
    let mut rest: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        if let Some(desk) = &s.desk {
            if looked.is_none_or(|t| t.elapsed() > LOOK) {
                looked = Some(Instant::now());
                match look(desk.as_ref(), s, &mut carded, &mut seen) {
                    Ok(new) if new.is_empty() => {}
                    Ok(new) => {
                        news(News::Left(new.len()));
                        backlog.extend(new);
                    }
                    Err(e) => news(News::Failed(format!("the away desk: {e:#}"))),
                }
            }
            // One at a time, and only when nobody who is here now waits.
            let free = queue.lock().expect("no panic while held").is_empty();
            if free
                && rest.is_none_or(|t| t.elapsed() > Duration::from_secs(60))
                && let Some(e) = backlog.pop_front()
            {
                let ask = read_left::<Ask>(&s.key, &e, now())
                    .ok()
                    .filter(|a| a.check().is_ok())
                    .filter(|a| a.question.as_ref().is_some_and(|q| !q.trim().is_empty()));
                match ask {
                    // Not a question we can answer: it only takes room.
                    None => {
                        let _ = desk.put(&done(&s.key, &[e.id], now(), &random()?)?);
                    }
                    Some(ask) => match door.enter(&e.pubkey, &ask) {
                        Ok(()) => {
                            let job = Job {
                                visitor: e.pubkey,
                                ask,
                                left: Some(e.id),
                            };
                            queue.lock().expect("no panic while held").push_back(job);
                            writer.thread().unpark();
                        }
                        // Enough answers for this hour: it waits.
                        Err(_) => {
                            backlog.push_front(e);
                            rest = Some(Instant::now());
                        }
                    },
                }
            }
        }
        let c = net.connected();
        if c != connected {
            // A relay that is new needs the card, too.
            if c > connected {
                renewed = None;
            }
            connected = c;
            news(News::Connected(c));
        }
        if s.listed && c > 0 && renewed.is_none_or(|t| t.elapsed() > Duration::from_secs(50)) {
            net.send(&listed(&s.key, Some(&s.card), now(), &random()?)?);
            renewed = Some(Instant::now());
        }
        while let Ok(out) = replies.try_recv() {
            match out {
                Out::Part(visitor, reply) => send(&net, s, &visitor, &reply)?,
                Out::Left(visitor, reply, question) => {
                    let Some(desk) = &s.desk else { continue };
                    let sent = left(&s.key, &visitor, &reply, now(), &random()?)
                        .and_then(|answer| desk.put(&answer))
                        .and_then(|()| desk.put(&done(&s.key, &[question], now(), &random()?)?));
                    if let Err(e) = sent {
                        news(News::Failed(format!("the away desk: {e:#}")));
                    }
                }
                Out::Done(visitor) => news(News::Answered { visitor }),
                Out::Failed(job, why) => {
                    door.give_back(&job.visitor, &job.ask);
                    news(News::Failed(why));
                }
            }
        }
        let Some(e) = net.next(Duration::from_millis(50)) else {
            continue;
        };
        let Ok(ask) = opened::<Ask>(&s.key, &e, now()) else {
            continue;
        };
        let visitor = e.pubkey;
        let tell = |text: String, card: Option<Card>| {
            let reply = Reply {
                id: ask.id.clone(),
                note: card.is_none(),
                done: true,
                text,
                card,
                ..Reply::default()
            };
            send(&net, s, &visitor, &reply)
        };
        if let Err(e) = ask.check() {
            // Its number may be unusable, so nothing can be said back.
            news(News::Refused {
                visitor: visitor.clone(),
                why: e.to_string(),
            });
            continue;
        }
        if ask.question.as_ref().is_none_or(|q| q.trim().is_empty()) {
            tell(String::new(), Some(s.card.cleaned()))?;
            continue;
        }
        let why = {
            let q = queue.lock().expect("no panic while held");
            if q.iter().any(|j| j.visitor == visitor) {
                Some("Your last question is still waiting.")
            } else if q.len() >= WAITING {
                Some("Many people are asking right now. Try again in a minute.")
            } else {
                None
            }
        };
        let entered = match why {
            Some(w) => Err(w.to_string()),
            None => door.enter(&visitor, &ask),
        };
        match entered {
            Ok(()) => {
                let job = Job {
                    visitor,
                    ask,
                    left: None,
                };
                queue.lock().expect("no panic while held").push_back(job);
                writer.thread().unpark();
            }
            Err(why) => {
                tell(why.clone(), None)?;
                news(News::Refused { visitor, why });
            }
        }
    }
    if s.listed {
        net.send(&listed(&s.key, None, now() + 1, &random()?)?);
        // Give the relays time to hear it.
        thread::sleep(Duration::from_millis(300));
    }
    writer.thread().unpark();
    let _ = writer.join();
    Ok(())
}

enum Out {
    Part(String, Reply),
    /// The whole answer to a question that was left, and the number of the
    /// question at the desk
    Left(String, Reply, String),
    Done(String),
    Failed(Job, String),
}

fn send(net: &Net, s: &Shared, visitor: &str, reply: &Reply) -> Result<()> {
    net.send(&sealed(&s.key, visitor, reply, now(), &random()?)?);
    Ok(())
}

/// Runs beside the connections, so that they stay alive during an answer.
fn write(mut answerer: impl Answerer, queue: &Queue, stop: &AtomicBool, out: &Sender<Out>) {
    while !stop.load(Ordering::Relaxed) {
        let Some(job) = queue.lock().expect("no panic while held").pop_front() else {
            thread::park_timeout(Duration::from_millis(200));
            continue;
        };
        let (id, visitor) = (job.ask.id.clone(), job.visitor.clone());
        let mut part = 0;
        // Nobody waits for the pieces of an answer to a question that was
        // left, so it is sent whole.
        let at_desk = job.left.clone();
        let mut whole = String::new();
        let mut say = |text: String, done: bool, note: bool| {
            let Some(question) = &at_desk else {
                let reply = Reply {
                    id: id.clone(),
                    part,
                    text,
                    done,
                    note,
                    card: None,
                };
                part += 1;
                let _ = out.send(Out::Part(visitor.clone(), reply));
                return;
            };
            if note {
                whole.clear();
            }
            whole.push_str(&text);
            if done {
                let reply = Reply {
                    id: id.clone(),
                    text: std::mem::take(&mut whole),
                    done,
                    note,
                    ..Reply::default()
                };
                let _ = out.send(Out::Left(visitor.clone(), reply, question.clone()));
            }
        };
        let (mut waiting, mut last) = (String::new(), Instant::now());
        let result = answerer.answer(&job.ask, &mut |piece| {
            waiting.push_str(piece);
            if last.elapsed() > COLLECT {
                say(std::mem::take(&mut waiting), false, false);
                last = Instant::now();
            }
            if stop.load(Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        let _ = match result {
            Ok(()) => {
                say(waiting, true, false);
                out.send(Out::Done(visitor))
            }
            Err(e) => {
                // The reason can name files of the owner, so it stays here.
                say("The worker could not answer this.".into(), true, true);
                out.send(Out::Failed(job, format!("{e:#}")))
            }
        };
    }
}

//! The side of the owner: takes questions, lets the worker answer one at a
//! time, and sends the answer in pieces.

use crate::{
    Ask, Card, Key, Reply, listed, messages_for,
    net::{Net, now, random},
    opened, sealed,
};
use anyhow::Result;
use std::{
    collections::VecDeque,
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

pub struct Shared {
    pub key: Key,
    pub card: Card,
    pub relays: Vec<String>,
    /// Stand in the public list
    pub listed: bool,
}

/// What happens, for the owner to see. It holds no words of visitors.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Connected(usize),
    Answered { visitor: String },
    Refused { visitor: String, why: String },
    Failed(String),
}

/// Questions that may wait. More would only make everybody wait.
const WAITING: usize = 4;
/// Pieces are collected this long, because relays limit the number of messages.
const COLLECT: Duration = Duration::from_millis(400);

struct Job {
    visitor: String,
    ask: Ask,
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
    let mut net = Net::open(&s.relays, &me, |k, now| messages_for(k, now));
    let queue = Queue::default();
    let (to_us, replies) = channel::<Out>();
    let writer = {
        let (queue, stop) = (queue.clone(), stop.clone());
        thread::spawn(move || write(answerer, &queue, &stop, &to_us))
    };
    let mut renewed: Option<Instant> = None;
    let mut connected = 0;
    while !stop.load(Ordering::Relaxed) {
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
                let job = Job { visitor, ask };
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
        let mut say = |text: String, done: bool, note: bool| {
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

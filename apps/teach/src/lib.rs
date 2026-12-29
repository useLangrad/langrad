//! Teaching a small model inside a web page. The page hands over the model's
//! files, asks questions and gives right answers; the last layers of the
//! model learn them here. Nothing is sent anywhere.
//!
//! Only numbers can cross the border, so the page asks for room, fills it with
//! bytes, and then calls a function that uses them.

use anyhow::{Context, Result, ensure};
use engine::{Chat, SamplerConfig, Tokenizer, adapter::Shape, chat, tail::Tail, train};
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;

const ORDINARY: &str = include_str!("../../../fixtures/ordinary.jsonl");
/// Ordinary conversations to hold in place, and how much of each answer
const HELD: usize = 8;
const HELD_WORDS: usize = 16;
/// Layers that learn. With more of them this model forgot more.
const LAYERS: usize = 2;
const LEARNED: f32 = 0.05;
const MOST_LESSONS: usize = 20;
const MOST_WORDS: usize = 200;
/// Rounds over all sorted messages. Chosen on other messages than the page
/// tests with: fewer learned too little, more did not help.
const ROUNDS: usize = 20;
const MOST_SORTED: usize = 40;

#[derive(Default)]
struct State {
    given: Vec<Vec<u8>>,
    chat: Option<Chat>,
    tail: Option<Tail>,
    lessons: Vec<Pair>,
    /// Ordinary conversations that are ready
    held: usize,
    /// Updates for the newest lesson
    updates: usize,
    /// Learns to sort messages into yes and no, apart from the lessons
    sorter: Option<Tail>,
    /// Sorted messages that wait to be read, the next one last
    unread: Vec<Sorted>,
    rounds: usize,
    /// The last piece of an answer, what a lesson says, or what went wrong
    text: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

#[derive(Deserialize, Clone)]
struct Pair {
    question: String,
    answer: String,
}

#[derive(Deserialize)]
struct Ask {
    question: String,
    most: usize,
    seed: u32,
    /// Answer as before all lessons
    untaught: bool,
}

#[derive(Deserialize)]
struct Sorted {
    message: String,
    yes: bool,
}

fn settings(learning_rate: f32) -> train::Settings {
    train::Settings {
        shape: Shape {
            rank: 8,
            alpha: 16.0,
        },
        seed: 1,
        learning_rate,
        weight_decay: 0.01,
        max_grad_norm: 1.0,
        inputs: String::new(),
    }
}

fn sorted(t: &Tokenizer, message: &str, yes: bool) -> Result<train::Example> {
    ensure!(!message.trim().is_empty(), "there is no message");
    let e = chat::example(t, message, if yes { "Yes" } else { "No" })?;
    ensure!(e.tokens.len() <= MOST_WORDS, "this message is too long");
    Ok(e)
}

fn tokens(t: &Tokenizer, p: &Pair, most: Option<usize>) -> Result<train::Example> {
    let mut e = chat::example(t, &p.question, &p.answer)?;
    if let Some(n) = most {
        e.tokens.truncate(e.answer_from + n);
    }
    Ok(e)
}

impl State {
    fn chat(&mut self) -> Result<&mut Chat> {
        self.chat.as_mut().context("no model is open")
    }

    fn open(&mut self, context: usize) -> Result<bool> {
        let files: [Vec<u8>; 4] = std::mem::take(&mut self.given)
            .try_into()
            .ok()
            .context("four files are needed")?;
        let [config, tokenizer, settings, weights] = files;
        *self = Self::default();
        self.chat = Some(Chat::from_memory(
            &config, &tokenizer, &settings, weights, context,
        )?);
        self.forget()?;
        Ok(true)
    }

    fn forget(&mut self) -> Result<bool> {
        let chat = self.chat()?;
        chat.use_adapter(None)?;
        self.tail = Some(Tail::new(
            chat.for_lessons()?.0,
            LAYERS,
            settings(2e-3),
            None,
        )?);
        self.lessons.clear();
        self.held = 0;
        Ok(true)
    }

    fn begin(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no question")?;
        let ask: Ask = serde_json::from_slice(&raw)?;
        let taught = (!ask.untaught && !self.lessons.is_empty())
            .then(|| self.tail.as_ref().map(|t| t.adapter().clone()))
            .flatten();
        let sampling = SamplerConfig {
            temperature: 0.0,
            top_p: 1.0,
            top_k: 1,
            seed: u64::from(ask.seed),
        };
        let chat = self.chat()?;
        chat.use_adapter(taught)?;
        chat.begin("", &[], &ask.question, ask.most, sampling)?;
        Ok(true)
    }

    fn next(&mut self) -> Result<bool> {
        let part = self.chat()?.next_part()?;
        let more = part.is_some();
        self.text = part.unwrap_or_default();
        Ok(more)
    }

    /// Take in a right answer. A question taught again gets its new answer,
    /// for which everything is learned afresh.
    fn lesson(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no lesson")?;
        let new: Pair = serde_json::from_slice(&raw)?;
        ensure!(
            !new.question.trim().is_empty() && !new.answer.trim().is_empty(),
            "a lesson needs a question and an answer"
        );
        let again = self.lessons.iter().any(|l| l.question == new.question);
        ensure!(
            again || self.lessons.len() < MOST_LESSONS,
            "this page can hold {MOST_LESSONS} lessons; begin again to teach others"
        );
        let e = tokens(self.chat()?.for_lessons()?.1, &new, None)?;
        ensure!(
            e.tokens.len() <= MOST_WORDS,
            "this lesson is too long for a page; make it shorter"
        );
        if again {
            let mut all = self.lessons.clone();
            all.retain(|l| l.question != new.question);
            self.forget()?;
            for l in all {
                self.add(l)?;
            }
        }
        self.add(new)?;
        self.updates = 0;
        Ok(true)
    }

    fn add(&mut self, pair: Pair) -> Result<()> {
        let chat = self.chat.as_ref().context("no model is open")?;
        let (model, t) = chat.for_lessons()?;
        let e = tokens(t, &pair, None)?;
        let tail = self.tail.as_mut().context("no model is open")?;
        tail.add_lesson(model, e)?;
        self.lessons.push(pair);
        Ok(())
    }

    /// One short piece of work for the lessons. The text says how far it is.
    fn study(&mut self) -> Result<bool> {
        let chat = self.chat.as_ref().context("no model is open")?;
        let (model, t) = chat.for_lessons()?;
        let tail = self.tail.as_mut().context("no model is open")?;
        if self.held < HELD {
            let line = ORDINARY.lines().nth(self.held).context("no more")?;
            tail.add_ordinary(
                model,
                tokens(t, &serde_json::from_str(line)?, Some(HELD_WORDS))?,
            )?;
            self.held += 1;
            self.text = json!({"ready": self.held, "of": HELD}).to_string();
            return Ok(true);
        }
        // More lessons may take longer, but not without end.
        let most = 60 + 20 * self.lessons.len();
        let known = tail.knows_all(model, LEARNED);
        if known || self.updates >= most {
            self.text = json!({"known": known, "updates": self.updates}).to_string();
            return Ok(false);
        }
        let s = tail.step(model)?;
        self.updates += 1;
        self.text = json!({"update": self.updates, "loss": s.loss, "most": most}).to_string();
        Ok(true)
    }

    /// Begin again with messages that somebody sorted.
    fn sort(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no messages")?;
        let mut all: Vec<Sorted> = serde_json::from_slice(&raw)?;
        ensure!(
            all.len() <= MOST_SORTED,
            "this page can sort {MOST_SORTED} messages"
        );
        all.reverse();
        let model = self.chat()?.for_lessons()?.0;
        self.sorter = Some(Tail::new(model, LAYERS, settings(2e-3), None)?);
        self.unread = all;
        self.rounds = 0;
        Ok(true)
    }

    /// Read one sorted message, or go over all of them once.
    fn practise(&mut self) -> Result<bool> {
        let chat = self.chat.as_ref().context("no model is open")?;
        let (model, t) = chat.for_lessons()?;
        let sorter = self.sorter.as_mut().context("nothing was sorted")?;
        if let Some(m) = self.unread.pop() {
            sorter.add_lesson(model, sorted(t, &m.message, m.yes)?)?;
            self.text = json!({"unread": self.unread.len()}).to_string();
            return Ok(true);
        }
        if self.rounds == ROUNDS {
            return Ok(false);
        }
        let s = sorter.step_all(model)?;
        self.rounds += 1;
        self.text = json!({"round": self.rounds, "of": ROUNDS, "loss": s.loss}).to_string();
        Ok(true)
    }

    /// How sure the model is that the answer to a message is yes, 0 to 1.
    fn judge(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no message")?;
        let message = std::str::from_utf8(&raw)?;
        let chat = self.chat.as_ref().context("no model is open")?;
        let (model, t) = chat.for_lessons()?;
        let sorter = self.sorter.as_ref().context("nothing was sorted")?;
        let yes = sorter.surprise(model, sorted(t, message, true)?)?;
        let no = sorter.surprise(model, sorted(t, message, false)?)?;
        self.text = json!({"yes": 1.0 / (1.0 + (yes - no).exp())}).to_string();
        Ok(true)
    }
}

/// 1 for yes, 0 for no, -1 if it failed; then the text says why.
fn answer(run: impl FnOnce(&mut State) -> Result<bool>) -> i32 {
    STATE.with_borrow_mut(|s| match run(s) {
        Ok(more) => i32::from(more),
        Err(e) => {
            s.given.clear();
            s.text = format!("{e:#}");
            -1
        }
    })
}

/// Room for `size` bytes that the next call uses.
#[unsafe(no_mangle)]
pub extern "C" fn room(size: usize) -> *mut u8 {
    STATE.with_borrow_mut(|s| {
        s.given.push(vec![0; size]);
        s.given.last_mut().expect("just added").as_mut_ptr()
    })
}

/// Start a model from config.json, tokenizer.json, tokenizer_config.json and
/// model.safetensors, given in this order.
#[unsafe(no_mangle)]
pub extern "C" fn open(context: usize) -> i32 {
    answer(|s| s.open(context))
}

/// Read a question, given as JSON.
#[unsafe(no_mangle)]
pub extern "C" fn begin() -> i32 {
    answer(State::begin)
}

/// Write the next piece of the answer into the text.
#[unsafe(no_mangle)]
pub extern "C" fn next() -> i32 {
    answer(State::next)
}

/// Take in a question with its right answer, given as JSON.
#[unsafe(no_mangle)]
pub extern "C" fn lesson() -> i32 {
    answer(State::lesson)
}

/// Learn a little. 1 while there is more to do.
#[unsafe(no_mangle)]
pub extern "C" fn study() -> i32 {
    answer(State::study)
}

/// Begin to learn from sorted messages, given as JSON.
#[unsafe(no_mangle)]
pub extern "C" fn sort() -> i32 {
    answer(State::sort)
}

/// Learn a little from them. 1 while there is more to do.
#[unsafe(no_mangle)]
pub extern "C" fn practise() -> i32 {
    answer(State::practise)
}

/// Sort one message, given as text.
#[unsafe(no_mangle)]
pub extern "C" fn judge() -> i32 {
    answer(State::judge)
}

/// Back to the model without lessons.
#[unsafe(no_mangle)]
pub extern "C" fn forget() -> i32 {
    answer(State::forget)
}

#[unsafe(no_mangle)]
pub extern "C" fn text_at() -> *const u8 {
    STATE.with_borrow(|s| s.text.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn text_size() -> usize {
    STATE.with_borrow(|s| s.text.len())
}

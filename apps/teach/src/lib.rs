//! Teaching a small model inside a web page. The page hands over the model's
//! files, asks questions and gives right answers; the last layers of the
//! model learn them here. Nothing is sent anywhere.
//!
//! Only numbers can cross the border, so the page asks for room, fills it with
//! bytes, and then calls a function that uses them.

use anyhow::{Context, Result, ensure};
use engine::{
    Chat, SamplerConfig, Tokenizer,
    adapter::{Adapter, Shape},
    chat, gguf, pairs,
    quant::Format,
    tail::Tail,
    tensors::Checkpoint,
    train,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{cell::RefCell, sync::Arc};

#[cfg(all(target_arch = "wasm32", feature = "webgpu"))]
mod card;

const ORDINARY: &str = include_str!("../../../fixtures/ordinary.jsonl");
/// Ordinary conversations to hold in place, and how much of each answer
const HELD: usize = 8;
const HELD_WORDS: usize = 16;
/// Layers that learn. With more of them this model forgot more.
const LAYERS: usize = 2;
const LEARNED: f32 = 0.05;
const MOST_LESSONS: usize = 100;
const MOST_WORDS: usize = 200;

#[derive(Default)]
struct State {
    given: Vec<Vec<u8>>,
    chat: Option<Chat>,
    tail: Option<Tail>,
    lessons: Vec<Pair>,
    /// How many of them the last layers have been given
    ready: usize,
    /// The model as it came, to hand it back with what it learned
    came: Option<(Vec<u8>, Arc<Vec<u8>>)>,
    /// A file for the page
    made: Vec<u8>,
    /// Ordinary conversations that are ready
    held: usize,
    /// Updates for the newest lesson
    updates: usize,
    /// The last piece of an answer, what a lesson says, or what went wrong
    text: String,
    /// The graphics card, when the lessons are learned there
    #[cfg(all(target_arch = "wasm32", feature = "webgpu"))]
    card: Option<engine::gpu::train::GpuGradients>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

#[derive(Deserialize, Serialize, Clone)]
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
        let weights = Arc::new(weights);
        self.chat = Some(Chat::from_memory(
            &config,
            &tokenizer,
            &settings,
            weights.clone(),
            context,
        )?);
        self.came = Some((tokenizer, weights));
        self.forget()?;
        Ok(true)
    }

    fn forget(&mut self) -> Result<bool> {
        self.start(None)
    }

    fn start(&mut self, learned: Option<&[u8]>) -> Result<bool> {
        let chat = self.chat()?;
        chat.use_adapter(None)?;
        let settings = train::Settings {
            shape: Shape {
                rank: 8,
                alpha: 16.0,
            },
            seed: 1,
            learning_rate: 2e-3,
            weight_decay: 0.01,
            max_grad_norm: 1.0,
            inputs: String::new(),
        };
        let model = chat.for_lessons()?.0;
        let layers = LAYERS.min(model.config.num_hidden_layers);
        let learned = learned
            .map(|raw| Adapter::from_bytes(raw, &model.config))
            .transpose()?;
        self.tail = Some(Tail::new(model, layers, settings, learned)?);
        self.lessons.clear();
        self.ready = 0;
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

    /// Take in right answers. A question taught again gets its new answer, for
    /// which everything is learned afresh.
    fn learn(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no lesson")?;
        let new: Vec<Pair> = serde_json::from_slice(&raw)?;
        ensure!(!new.is_empty(), "there is nothing to learn");
        let t = self.chat()?.for_lessons()?.1;
        for p in &new {
            ensure!(
                !p.question.trim().is_empty() && !p.answer.trim().is_empty(),
                "a lesson needs a question and an answer"
            );
            ensure!(
                tokens(t, p, None)?.tokens.len() <= MOST_WORDS,
                "this lesson is too long for a page; make it shorter"
            );
        }
        let again = |l: &Pair| new.iter().any(|n| n.question == l.question);
        let mut all = self.lessons.clone();
        all.retain(|l| !again(l));
        ensure!(
            all.len() + new.len() <= MOST_LESSONS,
            "this page can hold {MOST_LESSONS} lessons; begin again to teach others"
        );
        if all.len() < self.lessons.len() {
            self.forget()?;
        }
        all.extend(new);
        self.lessons = all;
        self.updates = 0;
        Ok(true)
    }

    /// Find the questions and answers in a file, given as its name and text.
    fn file(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no file")?;
        let (name, text): (String, String) = serde_json::from_slice(&raw)?;
        let mut found = pairs::read(&name, &text)?;
        let (model, t) = self.chat()?.for_lessons()?;
        found.fit(t, &model.config, MOST_WORDS)?;
        let more = found.pairs.len().saturating_sub(MOST_LESSONS);
        found.pairs.truncate(MOST_LESSONS);
        let all: Vec<Pair> = std::mem::take(&mut found.pairs)
            .into_iter()
            .map(|(question, answer)| Pair { question, answer })
            .collect();
        self.text = json!({"lessons": all, "left_out": found, "more": more}).to_string();
        Ok(true)
    }

    /// What was learned as a file, with the lessons in the text.
    fn keep(&mut self) -> Result<bool> {
        self.made = self.learned()?.to_bytes()?;
        self.text = serde_json::to_string(&self.lessons)?;
        Ok(true)
    }

    /// Go on from what `keep` gave: the file, then the lessons.
    fn recall(&mut self) -> Result<bool> {
        let [learned, lessons]: [Vec<u8>; 2] = std::mem::take(&mut self.given)
            .try_into()
            .ok()
            .context("two files are needed")?;
        let lessons: Vec<Pair> = serde_json::from_slice(&lessons)?;
        ensure!(lessons.len() <= MOST_LESSONS, "too many lessons");
        self.start(Some(&learned))?;
        self.lessons = lessons;
        Ok(true)
    }

    fn learned(&self) -> Result<&Adapter> {
        Ok(self.tail.as_ref().context("no model is open")?.adapter())
    }

    /// The whole model with what it learned, as one GGUF file.
    fn export(&mut self) -> Result<bool> {
        let (tokenizer, weights) = self.came.as_ref().context("no model is open")?;
        let (model, t) = self
            .chat
            .as_ref()
            .context("no model is open")?
            .for_lessons()?;
        let parts = gguf::Parts {
            config: &model.config,
            weights: &Checkpoint::read(weights.clone())?,
            tokenizer: t,
            words: &serde_json::from_slice(tokenizer)?,
        };
        let mut made = Vec::new();
        let learned = Some(self.learned()?);
        gguf::write_to(&parts, learned, Format::Eight, "langrad", &mut made)?;
        self.made = made;
        Ok(true)
    }

    /// One short piece of work for the lessons. The text says how far it is.
    fn study(&mut self) -> Result<bool> {
        #[cfg(all(target_arch = "wasm32", feature = "webgpu"))]
        ensure!(
            self.card.is_none(),
            "the lessons of this model are on the graphics card"
        );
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
        if let Some(new) = self.lessons.get(self.ready) {
            tail.add_lesson(model, tokens(t, new, None)?)?;
            self.ready += 1;
            self.text = json!({"read": self.ready, "of": self.lessons.len()}).to_string();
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

/// Take in questions with their right answers, given as a JSON list.
#[unsafe(no_mangle)]
pub extern "C" fn lessons() -> i32 {
    answer(State::learn)
}

/// Find lessons in a file, given as JSON: its name and its text.
#[unsafe(no_mangle)]
pub extern "C" fn file() -> i32 {
    answer(State::file)
}

/// Make a file of what was learned; the lessons are in the text.
#[unsafe(no_mangle)]
pub extern "C" fn keep() -> i32 {
    answer(State::keep)
}

/// Go on from such a file and the lessons, given in this order.
#[unsafe(no_mangle)]
pub extern "C" fn recall() -> i32 {
    answer(State::recall)
}

/// Make a GGUF file of the model with what it learned.
#[unsafe(no_mangle)]
pub extern "C" fn export() -> i32 {
    answer(State::export)
}

#[unsafe(no_mangle)]
pub extern "C" fn made_at() -> *const u8 {
    STATE.with_borrow(|s| s.made.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn made_size() -> usize {
    STATE.with_borrow(|s| s.made.len())
}

/// Learn a little. 1 while there is more to do.
#[unsafe(no_mangle)]
pub extern "C" fn study() -> i32 {
    answer(State::study)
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

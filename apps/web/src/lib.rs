//! The engine for a web page. The page hands over the model's files and calls
//! `next` for each piece of an answer. Nothing is sent anywhere.
//!
//! Only numbers can cross the border, so the page asks for room, fills it with
//! bytes, and then calls a function that uses them.

#[cfg(all(feature = "webgpu", target_arch = "wasm32"))]
mod card;

use anyhow::{Context, Result};
use engine::{Chat, SamplerConfig, Turn};
use serde::Deserialize;
use std::cell::RefCell;

#[derive(Default)]
struct State {
    given: Vec<Vec<u8>>,
    chat: Option<Chat>,
    /// The last piece of an answer, or what went wrong
    text: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

#[derive(Deserialize)]
struct Ask {
    about: String,
    /// Earlier questions with their answers
    turns: Vec<(String, String)>,
    question: String,
    most: usize,
    seed: u32,
    /// How freely words are chosen; low for facts, higher for stories
    temperature: Option<f32>,
}

/// A question that has been read.
struct Asked {
    about: String,
    turns: Vec<Turn>,
    question: String,
    most: usize,
    sampling: SamplerConfig,
}

impl State {
    fn files(&mut self) -> Result<[Vec<u8>; 4]> {
        std::mem::take(&mut self.given)
            .try_into()
            .ok()
            .context("four files are needed")
    }

    fn open(&mut self, context: usize) -> Result<bool> {
        self.chat = None;
        let [config, tokenizer, settings, weights] = self.files()?;
        self.chat = Some(Chat::from_memory(
            &config, &tokenizer, &settings, weights, context,
        )?);
        Ok(true)
    }

    fn question(&mut self) -> Result<Asked> {
        let raw = self.given.pop().context("no question")?;
        let ask: Ask = serde_json::from_slice(&raw)?;
        Ok(Asked {
            about: ask.about,
            turns: ask
                .turns
                .into_iter()
                .map(|(question, answer)| Turn { question, answer })
                .collect(),
            question: ask.question,
            most: ask.most,
            sampling: SamplerConfig {
                temperature: ask.temperature.unwrap_or(0.2),
                top_p: 0.9,
                top_k: 40,
                seed: u64::from(ask.seed),
            },
        })
    }

    fn begin(&mut self) -> Result<bool> {
        let a = self.question()?;
        let chat = self.chat.as_mut().context("no model is open")?;
        chat.begin(&a.about, &a.turns, &a.question, a.most, a.sampling)?;
        Ok(true)
    }

    fn next(&mut self) -> Result<bool> {
        let part = self
            .chat
            .as_mut()
            .context("no model is open")?
            .next_part()?;
        Ok(self.say(part))
    }

    /// The pieces of a text as the model reads them, as JSON.
    fn pieces(&mut self) -> Result<bool> {
        let raw = self.given.pop().context("no text")?;
        let chat = self.chat.as_ref().context("no model is open")?;
        self.text = serde_json::to_string(&chat.pieces(std::str::from_utf8(&raw)?)?)?;
        Ok(true)
    }

    fn say(&mut self, part: Option<String>) -> bool {
        let more = part.is_some();
        self.text = part.unwrap_or_default();
        more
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

/// Write what the model reads of a text into the text: `[[number, piece], …]`.
#[unsafe(no_mangle)]
pub extern "C" fn pieces() -> i32 {
    answer(State::pieces)
}

/// Write the next piece of the answer into the text.
#[unsafe(no_mangle)]
pub extern "C" fn next() -> i32 {
    answer(State::next)
}

#[unsafe(no_mangle)]
pub extern "C" fn text_at() -> *const u8 {
    STATE.with_borrow(|s| s.text.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn text_size() -> usize {
    STATE.with_borrow(|s| s.text.len())
}

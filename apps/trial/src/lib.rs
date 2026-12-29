//! The engine for a web page. The page hands over the model's files and calls
//! `next` for each piece of an answer. Nothing is sent anywhere.
//!
//! Only numbers can cross the border, so the page asks for room, fills it with
//! bytes, and then calls a function that uses them.

pub mod choose;

use anyhow::{Context, Result, ensure};
use engine::{Chat, SamplerConfig, Turn};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cell::RefCell;

#[derive(Default)]
struct State {
    given: Vec<Vec<u8>>,
    chat: Option<Chat>,
    digest: Sha256,
    /// The last piece of an answer, or what went wrong
    text: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

const MOST_GIVEN: usize = 4;
const MOST_QUESTION: usize = 4 << 20;
const MOST_TURNS: usize = 1000;
const MOST_TOKENS: usize = 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    about: String,
    /// Earlier questions with their answers
    turns: Vec<(String, String)>,
    question: String,
    most: usize,
    seed: u32,
}

/// A question that has been checked.
struct Asked {
    about: String,
    turns: Vec<Turn>,
    question: String,
    most: usize,
    sampling: SamplerConfig,
}

fn read_question(raw: &[u8]) -> Result<Asked> {
    ensure!(raw.len() <= MOST_QUESTION, "the question is too long");
    let ask: Ask = serde_json::from_slice(raw).context("the question")?;
    ensure!(!ask.question.trim().is_empty(), "the question is empty");
    ensure!(
        ask.turns.len() <= MOST_TURNS,
        "the conversation is too long"
    );
    ensure!(
        (1..=MOST_TOKENS).contains(&ask.most),
        "an answer can have 1 to {MOST_TOKENS} tokens"
    );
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
            temperature: 0.2,
            top_p: 0.9,
            top_k: 40,
            seed: u64::from(ask.seed),
        },
    })
}

impl State {
    fn files(&mut self) -> Result<[Vec<u8>; 4]> {
        std::mem::take(&mut self.given)
            .try_into()
            .ok()
            .context("four files are needed")
    }

    fn question(&mut self) -> Result<Asked> {
        read_question(&self.given.pop().context("no question")?)
    }

    fn open(&mut self, context: usize) -> Result<bool> {
        self.chat = None;
        let [config, tokenizer, settings, weights] = self.files()?;
        self.chat = Some(Chat::from_memory(
            &config, &tokenizer, &settings, weights, context,
        )?);
        Ok(true)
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

    fn say(&mut self, part: Option<String>) -> bool {
        let more = part.is_some();
        self.text = part.unwrap_or_default();
        more
    }

    fn choose(&mut self) -> Result<bool> {
        let abilities = self.given.pop().context("no abilities")?;
        let models = choose::read_list(&self.given.pop().context("no list of models")?)?;
        let choice = choose::choose(&models, &serde_json::from_slice(&abilities)?);
        self.text = serde_json::json!({
            "models": models, "choice": choice, "context": choose::CONTEXT,
        })
        .to_string();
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

/// Room for `size` bytes that the next call uses. Null if there is none.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn room(size: usize) -> *mut u8 {
    STATE.with_borrow_mut(|s| {
        let mut new = Vec::new();
        if s.given.len() == MOST_GIVEN || new.try_reserve_exact(size).is_err() {
            s.given.clear();
            return std::ptr::null_mut();
        }
        new.resize(size, 0);
        s.given.push(new);
        s.given.last_mut().expect("just added").as_mut_ptr()
    })
}

/// Start a model from config.json, tokenizer.json, tokenizer_config.json and
/// model.safetensors, given in this order.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn open(context: usize) -> i32 {
    answer(|s| s.open(context))
}

/// Read a question, given as JSON.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn begin() -> i32 {
    answer(State::begin)
}

/// Write the next piece of the answer into the text.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn next() -> i32 {
    answer(State::next)
}

/// Choose from the list of models and the browser's abilities, given in this
/// order as JSON. The text is then the list with the choice.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn choose() -> i32 {
    answer(State::choose)
}

/// Add the given bytes to the digest.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn digest_add() -> i32 {
    answer(|s| {
        let bytes = s.given.pop().context("no bytes")?;
        s.digest.update(&bytes);
        Ok(true)
    })
}

/// Write the SHA-256 of everything added into the text and start a new one.
#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn digest_end() -> i32 {
    answer(|s| {
        s.text = format!("{:x}", s.digest.finalize_reset());
        Ok(true)
    })
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn text_at() -> *const u8 {
    STATE.with_borrow(|s| s.text.as_ptr())
}

#[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
pub extern "C" fn text_size() -> usize {
    STATE.with_borrow(|s| s.text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn give(bytes: &[u8]) {
        let at = room(bytes.len());
        assert!(!at.is_null());
        // SAFETY: `room` just made this many bytes.
        unsafe { std::slice::from_raw_parts_mut(at, bytes.len()) }.copy_from_slice(bytes);
    }

    fn text() -> String {
        STATE.with_borrow(|s| s.text.clone())
    }

    #[test]
    fn hostile_questions_are_refused() {
        let ok = r#"{"about":"","turns":[["a","b"]],"question":"q","most":5,"seed":1}"#;
        assert_eq!(read_question(ok.as_bytes()).unwrap().turns.len(), 1);
        for (from, to) in [
            (r#""q""#, r#""  ""#),
            ("5", "0"),
            ("5", "1025"),
            ("5", "-1"),
            ("5", "1e99"),
            (r#"["a","b"]"#, r#"["a"]"#),
            (r#""seed":1"#, r#""seed":1,"extra":2"#),
            (r#""question":"q","#, ""),
        ] {
            let bad = ok.replace(from, to);
            assert!(read_question(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(read_question(&vec![b'['; 100_000]).is_err());
        let large = read_question(&vec![b' '; MOST_QUESTION + 1]).err().unwrap();
        assert!(large.to_string().contains("too long"), "{large}");
        let long = format!("[{}]", vec![r#"["a","b"]"#; MOST_TURNS + 1].join(","));
        let long = ok.replace(r#"[["a","b"]]"#, &long);
        assert!(read_question(long.as_bytes()).is_err());
    }

    #[test]
    fn calls_in_the_wrong_order_fail_and_leave_it_usable() {
        for call in [open(16), begin(), next(), choose(), digest_add()] {
            assert_eq!(call, -1);
            assert!(!text().is_empty());
        }
        for _ in 0..3 {
            give(b"not a model");
        }
        assert_eq!(open(16), -1);
        for _ in 0..4 {
            give(b"not a model");
        }
        assert!(room(1).is_null(), "a fifth file");
        for _ in 0..4 {
            give(b"not a model");
        }
        assert_eq!(open(16), -1);
        assert!(room(usize::MAX / 4).is_null(), "more than there is");
        give(b"hel");
        assert_eq!(digest_add(), 1);
        give(b"lo");
        assert_eq!(digest_add(), 1);
        for sum in [
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ] {
            assert_eq!(digest_end(), 1);
            assert_eq!(text(), sum);
        }
    }
}

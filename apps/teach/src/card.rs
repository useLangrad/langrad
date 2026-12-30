//! The lessons on the graphics card of the browser. A page may not block, so
//! each call returns a promise. Answers still come from the CPU.

use crate::{HELD, HELD_WORDS, LEARNED, MOST_WORDS, ORDINARY, STATE, State, answer, tokens};
use anyhow::{Context, Result};
use engine::gpu::train::GpuGradients;
use serde_json::json;
use wasm_bindgen::prelude::wasm_bindgen;

/// Lessons of the open model are learned on the graphics card from now on.
/// The text names the card. If this fails, they stay on the CPU.
#[wasm_bindgen]
pub async fn open_card() -> i32 {
    let chat = match STATE.with_borrow_mut(|s| s.chat.take().context("no model is open")) {
        Ok(chat) => chat,
        Err(e) => return answer(|_| Err(e)),
    };
    let made = async {
        let model = chat.for_lessons()?.0;
        let shape = STATE.with_borrow(|s| s.learned().cloned())?;
        // Room for the longest lesson, its marks and its end.
        GpuGradients::build(model, &shape, MOST_WORDS + 16).await
    }
    .await;
    answer(|s| {
        s.chat = Some(chat);
        let card = made?;
        s.text = card.adapter_name.clone();
        s.card = Some(card);
        Ok(true)
    })
}

/// Like `study`, on the graphics card.
#[wasm_bindgen]
pub async fn study_card() -> i32 {
    // Taking in what is to be learned needs no card.
    let read = STATE.with_borrow_mut(|s| s.take_in());
    match read {
        Ok(true) => return 1,
        Err(e) => return answer(|_| Err(e)),
        Ok(false) => {}
    }
    let taken = STATE.with_borrow_mut(|s| {
        let all = (s.chat.take(), s.tail.take(), s.card.take());
        match all {
            (Some(chat), Some(tail), Some(card)) => Ok((chat, tail, card)),
            (chat, tail, card) => {
                (s.chat, s.tail, s.card) = (chat, tail, card);
                Err(anyhow::anyhow!("no model is open on the graphics card"))
            }
        }
    });
    let (chat, mut tail, card) = match taken {
        Ok(all) => all,
        Err(e) => return answer(|_| Err(e)),
    };
    let (lessons, updates) = STATE.with_borrow(|s| (s.lessons.len(), s.updates));
    // More lessons may take longer, but not without end.
    let most = 60 + 20 * lessons;
    let done: Result<(bool, Option<f32>)> = async {
        let model = chat.for_lessons()?.0;
        let known = tail.knows_all_on(model, &card, LEARNED).await?;
        if known || updates >= most {
            return Ok((known, None));
        }
        Ok((false, Some(tail.step_on(model, &card).await?.loss)))
    }
    .await;
    answer(|s| {
        (s.chat, s.tail, s.card) = (Some(chat), Some(tail), Some(card));
        match done? {
            (_, Some(loss)) => {
                s.updates += 1;
                s.text = json!({"update": s.updates, "loss": loss, "most": most}).to_string();
                Ok(true)
            }
            (known, None) => {
                s.text = json!({"known": known, "updates": s.updates}).to_string();
                Ok(false)
            }
        }
    })
}

impl State {
    /// One ordinary conversation or one lesson for the card, if any is still
    /// to be taken in. The text says how far this is.
    fn take_in(&mut self) -> Result<bool> {
        let chat = self.chat.as_ref().context("no model is open")?;
        let (model, t) = chat.for_lessons()?;
        let tail = self.tail.as_mut().context("no model is open")?;
        if self.held < HELD {
            let line = ORDINARY.lines().nth(self.held).context("no more")?;
            tail.add_ordinary_for_card(
                model,
                tokens(t, &serde_json::from_str(line)?, Some(HELD_WORDS))?,
            )?;
            self.held += 1;
            self.text = json!({"ready": self.held, "of": HELD}).to_string();
            return Ok(true);
        }
        if let Some(new) = self.lessons.get(self.ready) {
            tail.add_lesson_for_card(model, tokens(t, new, None)?)?;
            self.ready += 1;
            self.text = json!({"read": self.ready, "of": self.lessons.len()}).to_string();
            return Ok(true);
        }
        Ok(false)
    }
}

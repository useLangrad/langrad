//! The same calls as in `lib.rs`, on the graphics card. A page may not block,
//! so each returns a promise.

use crate::{STATE, State, answer};
use anyhow::{Context, Result};
use engine::Chat;
use wasm_bindgen::prelude::wasm_bindgen;

/// The model is taken out while the card works, so nothing is borrowed.
fn take() -> Result<Chat> {
    STATE.with_borrow_mut(|s| s.chat.take().context("no model is open"))
}

fn back(chat: Chat, done: impl FnOnce(&mut State) -> Result<bool>) -> i32 {
    answer(|s| {
        s.chat = Some(chat);
        done(s)
    })
}

/// Like `open`.
#[wasm_bindgen]
pub async fn open_card(context: usize) -> i32 {
    let made = async {
        let [config, tokenizer, settings, weights] = STATE.with_borrow_mut(State::files)?;
        Chat::from_memory_gpu(&config, &tokenizer, &settings, weights, context).await
    };
    match made.await {
        Ok(chat) => back(chat, |_| Ok(true)),
        Err(e) => answer(|_| Err(e)),
    }
}

/// Like `begin`.
#[wasm_bindgen]
pub async fn begin_card() -> i32 {
    let asked = STATE.with_borrow_mut(State::question);
    let mut chat = match take() {
        Ok(chat) => chat,
        Err(e) => return answer(|_| Err(e)),
    };
    let done = async {
        let a = asked?;
        chat.begin_later(&a.about, &a.turns, &a.question, a.most, a.sampling)
            .await?;
        Ok(true)
    }
    .await;
    back(chat, |_| done)
}

/// Like `next`.
#[wasm_bindgen]
pub async fn next_card() -> i32 {
    let mut chat = match take() {
        Ok(chat) => chat,
        Err(e) => return answer(|_| Err(e)),
    };
    let part = chat.next_part_later().await;
    back(chat, |s| Ok(s.say(part?)))
}

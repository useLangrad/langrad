//! A local model as the one who answers. Visitors get words from the model and
//! its add-on, and nothing else: no notes, chats, files or actions.

use crate::{Ask, host::Answerer};
use anyhow::Result;
use engine::{Chat, SamplerConfig, Turn};
use std::{ops::ControlFlow, time::SystemTime};

pub struct ModelAnswerer {
    pub chat: Chat,
    /// Standing instructions of the owner; visitors may get them out of it.
    pub about: String,
    pub max_tokens: usize,
}

impl Answerer for ModelAnswerer {
    fn answer(&mut self, ask: &Ask, piece: &mut dyn FnMut(&str) -> ControlFlow<()>) -> Result<()> {
        let turn = |t: &crate::Turn| Turn {
            question: t.question.clone(),
            answer: t.answer.clone(),
        };
        let turns: Vec<Turn> = ask.turns.iter().map(turn).collect();
        let seed = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_millis() as u64;
        let sampling = SamplerConfig {
            temperature: 0.6,
            top_p: 0.9,
            top_k: 20,
            seed,
        };
        let question = ask.question.as_deref().unwrap_or_default();
        self.chat
            .begin(&self.about, &turns, question, self.max_tokens, sampling)?;
        while let Some(part) = self.chat.next_part()? {
            if piece(&part).is_break() {
                break;
            }
        }
        Ok(())
    }
}

//! One question, one streamed answer.

use crate::{KvCache, Model, Sampler, SamplerConfig, Tokenizer};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{ops::ControlFlow, path::Path, time::Instant};

pub struct Chat {
    tokenizer: Tokenizer,
    model: Model,
    stops: Vec<u32>,
}

#[derive(Serialize, Debug)]
pub struct Answer {
    pub text: String,
    /// `stop`, `length` or `cancelled`
    pub finish: &'static str,
    pub prompt_tokens: usize,
    pub output_tokens: usize,
    pub first_token_ms: u64,
    pub tokens_per_second: f64,
}

impl Chat {
    pub fn load(dir: &Path) -> Result<Self> {
        let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
        let stops = ["<|im_end|>", "<|endoftext|>"]
            .iter()
            .filter_map(|s| tokenizer.special_id(s))
            .collect();
        Ok(Self {
            model: Model::load(dir)?,
            tokenizer,
            stops,
        })
    }

    /// `on_text` receives whole characters as they arrive and may stop early.
    pub fn ask(
        &self,
        question: &str,
        max_tokens: usize,
        context: usize,
        sampling: SamplerConfig,
        mut on_text: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<Answer> {
        let t = &self.tokenizer;
        let mut ids = t.encode_template("<|im_start|>user\n")?;
        ids.extend(t.encode(question)?);
        ids.extend(
            t.encode_template("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")?,
        );
        ensure!(
            ids.len() < context,
            "the question is {} tokens and the context holds {context}; raise --context",
            ids.len()
        );
        let limit = max_tokens.min(context - ids.len());
        let mut cache = KvCache::new(&self.model.config, context)?;
        let mut sampler = Sampler::new(sampling);
        let start = Instant::now();
        let mut logits = self.model.forward(&ids, &mut cache)?;
        let first = start.elapsed();

        let start = Instant::now();
        let mut out = Vec::new();
        let mut pending = Vec::new();
        let mut finish = "length";
        for i in 0..limit {
            let id = sampler.pick(&logits);
            if self.stops.contains(&id) {
                finish = "stop";
                break;
            }
            out.push(id);
            pending.extend_from_slice(t.token_bytes(id));
            // Hold back a character that is split across tokens.
            let ready = match std::str::from_utf8(&pending) {
                Err(e) if e.error_len().is_none() => e.valid_up_to(),
                _ => pending.len(),
            };
            let flow = on_text(&String::from_utf8_lossy(&pending[..ready]));
            pending.drain(..ready);
            if flow.is_break() {
                finish = "cancelled";
                break;
            }
            if i + 1 < limit {
                logits = self.model.forward(&[id], &mut cache)?;
            }
        }
        if !pending.is_empty() {
            let _ = on_text(&String::from_utf8_lossy(&pending));
        }
        Ok(Answer {
            text: t.decode(&out),
            finish,
            prompt_tokens: ids.len(),
            output_tokens: out.len(),
            first_token_ms: first.as_millis() as u64,
            tokens_per_second: out.len() as f64 / start.elapsed().as_secs_f64().max(1e-9),
        })
    }
}

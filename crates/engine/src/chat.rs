//! Questions and conversations, with streamed answers.

use crate::{
    Config, KvCache, Model, Sampler, SamplerConfig, Tokenizer, adapter::Adapter, gpu::GpuModel,
    train::Example,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{ops::ControlFlow, path::Path, str::FromStr, time::Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Device {
    /// The graphics card if it works, otherwise the CPU.
    Auto,
    Cpu,
    Gpu,
}

impl FromStr for Device {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "auto" => Ok(Self::Auto),
            "cpu" => Ok(Self::Cpu),
            "gpu" => Ok(Self::Gpu),
            _ => Err("choose auto, cpu or gpu".into()),
        }
    }
}

enum Backend {
    Cpu(Box<Model>, KvCache),
    Gpu(Box<GpuModel>),
}

impl Backend {
    fn load(
        dir: &Path,
        device: Device,
        context: usize,
        adapter: Option<Adapter>,
    ) -> Result<(Self, Option<String>)> {
        let mut note = None;
        if device != Device::Cpu {
            match GpuModel::load(dir, context, adapter.as_ref()) {
                Ok(m) => return Ok((Self::Gpu(Box::new(m)), None)),
                Err(e) if device == Device::Gpu => return Err(e),
                Err(e) => note = Some(format!("using the CPU: {e:#}")),
            }
        }
        let mut model = Model::load(dir)?;
        model.adapter = adapter;
        let cache = KvCache::new(&model.config, context)?;
        Ok((Self::Cpu(Box::new(model), cache), note))
    }

    fn reset(&mut self) {
        match self {
            Self::Cpu(_, cache) => cache.clear(),
            Self::Gpu(m) => m.reset(),
        }
    }

    fn forward(&mut self, tokens: &[u32]) -> Result<Vec<f32>> {
        match self {
            Self::Cpu(m, cache) => m.forward(tokens, cache),
            Self::Gpu(m) => m.forward(tokens),
        }
    }
}

fn question_tokens(t: &Tokenizer, question: &str) -> Result<Vec<u32>> {
    let mut ids = t.encode_template("<|im_start|>user\n")?;
    ids.extend(t.encode(question)?);
    ids.extend(t.encode_template("<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")?);
    Ok(ids)
}

/// One finished exchange of a conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

/// Lays out a conversation as Qwen3 expects. Oldest exchanges are left out
/// until the rest takes at most `room` tokens; returns how many were.
pub fn conversation_tokens(
    t: &Tokenizer,
    about: &str,
    turns: &[Turn],
    question: &str,
    room: usize,
) -> Result<(Vec<u32>, usize)> {
    let mut start = Vec::new();
    if !about.is_empty() {
        start.extend(t.encode_template("<|im_start|>system\n")?);
        start.extend(t.encode(about)?);
        start.extend(t.encode_template("<|im_end|>\n")?);
    }
    let end = question_tokens(t, question)?;
    let mut used = start.len() + end.len();
    let mut kept = Vec::new();
    for turn in turns.iter().rev() {
        let mut ids = t.encode_template("<|im_start|>user\n")?;
        ids.extend(t.encode(&turn.question)?);
        ids.extend(t.encode_template("<|im_end|>\n<|im_start|>assistant\n")?);
        ids.extend(t.encode(&turn.answer)?);
        ids.extend(t.encode_template("<|im_end|>\n")?);
        if used + ids.len() > room {
            break;
        }
        used += ids.len();
        kept.push(ids);
    }
    let left_out = turns.len() - kept.len();
    start.extend(kept.into_iter().rev().flatten());
    start.extend(end);
    Ok((start, left_out))
}

/// A question and its right answer, laid out exactly as `ask` lays them out.
pub fn example(t: &Tokenizer, question: &str, answer: &str) -> Result<Example> {
    let mut tokens = question_tokens(t, question)?;
    let answer_from = tokens.len();
    tokens.extend(t.encode(answer)?);
    tokens.push(t.special_id("<|im_end|>").context("no end token")?);
    Ok(Example {
        tokens,
        answer_from,
    })
}

pub struct Chat {
    tokenizer: Tokenizer,
    backend: Backend,
    context: usize,
    /// Why the CPU was used when a graphics card was preferred.
    pub note: Option<String>,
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
    /// `adapter` is a trained add-on file to use with the model.
    pub fn load(
        dir: &Path,
        device: Device,
        context: usize,
        adapter: Option<&Path>,
    ) -> Result<Self> {
        let adapter = adapter
            .map(|p| Adapter::load(p, &Config::load(dir)?))
            .transpose()?;
        let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
        let stops = ["<|im_end|>", "<|endoftext|>"]
            .iter()
            .filter_map(|s| tokenizer.special_id(s))
            .collect();
        let (backend, note) = Backend::load(dir, device, context, adapter)?;
        Ok(Self {
            tokenizer,
            backend,
            context,
            note,
            stops,
        })
    }

    pub fn device(&self) -> String {
        match &self.backend {
            Backend::Cpu(..) => "CPU".into(),
            Backend::Gpu(m) => m.adapter.clone(),
        }
    }

    /// `on_text` receives whole characters as they arrive and may stop early.
    pub fn ask(
        &mut self,
        question: &str,
        max_tokens: usize,
        sampling: SamplerConfig,
        on_text: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<Answer> {
        let ids = question_tokens(&self.tokenizer, question)?;
        self.answer(ids, max_tokens, sampling, on_text)
    }

    /// Answer as part of a conversation. `about` holds standing instructions
    /// and may be empty. Also returns how many old exchanges did not fit.
    pub fn talk(
        &mut self,
        about: &str,
        turns: &[Turn],
        question: &str,
        max_tokens: usize,
        sampling: SamplerConfig,
        on_text: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<(Answer, usize)> {
        let room = self.context.saturating_sub(max_tokens);
        let (ids, left_out) = conversation_tokens(&self.tokenizer, about, turns, question, room)?;
        Ok((self.answer(ids, max_tokens, sampling, on_text)?, left_out))
    }

    fn answer(
        &mut self,
        ids: Vec<u32>,
        max_tokens: usize,
        sampling: SamplerConfig,
        mut on_text: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<Answer> {
        let context = self.context;
        let t = &self.tokenizer;
        ensure!(
            ids.len() < context,
            "the question is {} tokens and the context holds {context}; raise --context",
            ids.len()
        );
        let limit = max_tokens.min(context - ids.len());
        self.backend.reset();
        let mut sampler = Sampler::new(sampling);
        let start = Instant::now();
        let mut logits = self.backend.forward(&ids)?;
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
                logits = self.backend.forward(&[id])?;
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

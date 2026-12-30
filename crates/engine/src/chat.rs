//! Questions and conversations, with streamed answers.

#[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
use crate::gpu::GpuModel;
use crate::train::Example;
use crate::{
    Config, KvCache, Model, Sampler, SamplerConfig, Tokenizer, adapter::Adapter, script,
    tensors::Checkpoint,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use std::{
    future::Future,
    ops::ControlFlow,
    path::Path,
    pin::pin,
    str::FromStr,
    sync::Arc,
    task::{Context as Task, Poll, Waker},
};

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
    #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
    Gpu(Box<GpuModel>),
}

impl Backend {
    fn load(
        dir: &Path,
        device: Device,
        context: usize,
        adapter: Option<Adapter>,
    ) -> Result<(Self, Option<String>)> {
        #[cfg(target_arch = "wasm32")]
        let (_, note) = (device, None);
        #[cfg(not(target_arch = "wasm32"))]
        let mut note = None;
        #[cfg(not(target_arch = "wasm32"))]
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
            #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
            Self::Gpu(m) => m.reset(),
        }
    }

    async fn forward(&mut self, tokens: &[u32]) -> Result<Vec<f32>> {
        match self {
            Self::Cpu(m, cache) => m.forward(tokens, cache),
            #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
            Self::Gpu(m) => m.feed(tokens).await,
        }
    }
}

/// Runs work that never has to wait: the CPU, and the graphics card where
/// waiting may block. A graphics card in a web page needs the `_later` calls.
fn now<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    match pin!(work).poll(&mut Task::from_waker(Waker::noop())) {
        Poll::Ready(done) => done,
        Poll::Pending => bail!("this device cannot answer at once"),
    }
}

/// Standing instructions, or those the model expects when there are none.
fn about_tokens(t: &Tokenizer, about: &str) -> Result<Vec<u32>> {
    let about = if about.is_empty() {
        &t.usual_about
    } else {
        about
    };
    let mut ids = t.encode_template(t.marks.start())?;
    if about.is_empty() {
        return Ok(ids);
    }
    ids.extend(t.encode_template(&t.marks.open("system"))?);
    ids.extend(t.encode(about)?);
    ids.extend(t.encode_template(t.marks.close("system"))?);
    Ok(ids)
}

fn question_tokens(t: &Tokenizer, question: &str) -> Result<Vec<u32>> {
    script::check(question)?;
    let mut ids = t.encode_template(&t.marks.open("user"))?;
    ids.extend(t.encode(question)?);
    ids.extend(
        t.encode_template(&(t.marks.close("user").to_string() + &t.marks.open("assistant")))?,
    );
    // Models that can think aloud first are told that this is done.
    if t.special_id("<think>").is_some() {
        ids.extend(t.encode_template("<think>\n\n</think>\n\n")?);
    }
    Ok(ids)
}

/// One finished exchange of a conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

/// Lays out a conversation as the model expects. Oldest exchanges are left out
/// until the rest takes at most `room` tokens; returns how many were.
pub fn conversation_tokens(
    t: &Tokenizer,
    about: &str,
    turns: &[Turn],
    question: &str,
    room: usize,
) -> Result<(Vec<u32>, usize)> {
    let mut start = about_tokens(t, about)?;
    let end = question_tokens(t, question)?;
    let mut used = start.len() + end.len();
    let mut kept = Vec::new();
    for turn in turns.iter().rev() {
        let mut ids = t.encode_template(&t.marks.open("user"))?;
        ids.extend(t.encode(&turn.question)?);
        ids.extend(
            t.encode_template(&(t.marks.close("user").to_string() + &t.marks.open("assistant")))?,
        );
        ids.extend(t.encode(&turn.answer)?);
        ids.extend(t.encode_template(t.marks.close("assistant"))?);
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
    let mut tokens = about_tokens(t, "")?;
    tokens.extend(question_tokens(t, question)?);
    let answer_from = tokens.len();
    script::check(answer)?;
    tokens.extend(t.encode(answer)?);
    tokens.push(t.special_id(t.marks.end()).context("no end token")?);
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
    writing: Option<Writing>,
}

/// An answer that is being written.
struct Writing {
    sampler: Sampler,
    logits: Vec<f32>,
    out: Vec<u32>,
    /// Bytes of a character that is split across tokens
    pending: Vec<u8>,
    limit: usize,
    prompt_tokens: usize,
    finish: &'static str,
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
    /// `adapter` is a trained add-on file to use with the model. A model that
    /// was made for fewer tokens than `context` gets its own limit.
    pub fn load(
        dir: &Path,
        device: Device,
        context: usize,
        adapter: Option<&Path>,
    ) -> Result<Self> {
        let config = Config::load(dir)?;
        let context = context.min(config.max_position_embeddings);
        let adapter = adapter.map(|p| Adapter::load(p, &config)).transpose()?;
        let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
        let (backend, note) = Backend::load(dir, device, context, adapter)?;
        Ok(Self::with(tokenizer, backend, context, note))
    }

    /// From the contents of a model's files, for places without a disk.
    pub fn from_memory(
        config: &[u8],
        tokenizer: &[u8],
        settings: &[u8],
        weights: impl Into<Arc<Vec<u8>>>,
        context: usize,
    ) -> Result<Self> {
        let weights: Arc<Vec<u8>> = weights.into();
        let weights = Checkpoint::read(weights)?;
        let model = Model::build(Config::read(config)?, &weights)?;
        let context = context.min(model.config.max_position_embeddings);
        let cache = KvCache::new(&model.config, context)?;
        let tokenizer = Tokenizer::read(tokenizer, settings)?;
        let backend = Backend::Cpu(Box::new(model), cache);
        Ok(Self::with(tokenizer, backend, context, None))
    }

    /// Like `from_memory`, on the graphics card.
    #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
    pub async fn from_memory_gpu(
        config: &[u8],
        tokenizer: &[u8],
        settings: &[u8],
        weights: Vec<u8>,
        context: usize,
    ) -> Result<Self> {
        let config = Config::read(config)?;
        let context = context.min(config.max_position_embeddings);
        let weights = Checkpoint::read(Arc::new(weights))?;
        let tokenizer = Tokenizer::read(tokenizer, settings)?;
        let model = GpuModel::build(config, &weights, context, None).await?;
        let backend = Backend::Gpu(Box::new(model));
        Ok(Self::with(tokenizer, backend, context, None))
    }

    fn with(tokenizer: Tokenizer, backend: Backend, context: usize, note: Option<String>) -> Self {
        let stops = [
            "<|im_end|>",
            "<|endoftext|>",
            "<|eot_id|>",
            "<|eom_id|>",
            "<|end_of_text|>",
            "<｜end▁of▁sentence｜>",
        ]
        .iter()
        .filter_map(|s| tokenizer.special_id(s))
        .collect();
        Self {
            tokenizer,
            backend,
            context,
            note,
            stops,
            writing: None,
        }
    }

    /// The model and its tokenizer, for lessons. Only on the CPU.
    pub fn for_lessons(&self) -> Result<(&Model, &Tokenizer)> {
        match &self.backend {
            Backend::Cpu(m, _) => Ok((m, &self.tokenizer)),
            #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
            Backend::Gpu(_) => anyhow::bail!("open the model on the CPU for lessons"),
        }
    }

    /// Answer with this add-on from now on, or without one.
    pub fn use_adapter(&mut self, adapter: Option<Adapter>) -> Result<()> {
        self.writing = None;
        match &mut self.backend {
            Backend::Cpu(m, _) => {
                if let Some(a) = &adapter {
                    a.check(&m.config)?;
                }
                m.adapter = adapter;
                Ok(())
            }
            #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
            Backend::Gpu(_) => anyhow::bail!("open the model on the CPU for lessons"),
        }
    }

    pub fn device(&self) -> String {
        match &self.backend {
            Backend::Cpu(..) => "CPU".into(),
            #[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
            Backend::Gpu(m) => m.adapter.clone(),
        }
    }

    /// Tokens for the question when the answer may take `max_tokens`. A small
    /// model keeps at least half of its context for the question.
    fn room(&self, max_tokens: usize) -> usize {
        self.context - max_tokens.min(self.context / 2)
    }

    /// Read a conversation, so that `next_part` can write the answer. Returns
    /// how many old exchanges did not fit.
    pub fn begin(
        &mut self,
        about: &str,
        turns: &[Turn],
        question: &str,
        max_tokens: usize,
        sampling: SamplerConfig,
    ) -> Result<usize> {
        now(self.begin_later(about, turns, question, max_tokens, sampling))
    }

    /// Like `begin`, without blocking.
    pub async fn begin_later(
        &mut self,
        about: &str,
        turns: &[Turn],
        question: &str,
        max_tokens: usize,
        sampling: SamplerConfig,
    ) -> Result<usize> {
        let room = self.room(max_tokens);
        let (ids, left_out) = conversation_tokens(&self.tokenizer, about, turns, question, room)?;
        self.start(ids, max_tokens, sampling).await?;
        Ok(left_out)
    }

    async fn start(
        &mut self,
        ids: Vec<u32>,
        max_tokens: usize,
        sampling: SamplerConfig,
    ) -> Result<()> {
        let context = self.context;
        ensure!(
            ids.len() < context,
            "the question is {} tokens and the context holds {context}; raise --context",
            ids.len()
        );
        self.writing = None;
        self.backend.reset();
        self.writing = Some(Writing {
            sampler: Sampler::new(sampling),
            logits: self.backend.forward(&ids).await?,
            out: Vec::new(),
            pending: Vec::new(),
            limit: max_tokens.min(context - ids.len()),
            prompt_tokens: ids.len(),
            finish: "length",
        });
        Ok(())
    }

    /// What the model reads of this text: each piece with its number.
    pub fn pieces(&self, text: &str) -> Result<Vec<(u32, String)>> {
        let ids = self.tokenizer.encode(text)?;
        Ok(ids
            .into_iter()
            .map(|id| {
                let bytes = self.tokenizer.token_bytes(id);
                (id, String::from_utf8_lossy(bytes).into_owned())
            })
            .collect())
    }

    /// The next piece of the answer, in whole characters. `None` at its end.
    pub fn next_part(&mut self) -> Result<Option<String>> {
        now(self.next_part_later())
    }

    /// Like `next_part`, without blocking.
    pub async fn next_part_later(&mut self) -> Result<Option<String>> {
        let Some(w) = &mut self.writing else {
            return Ok(None);
        };
        let id = if w.out.len() < w.limit {
            // The model is asked only once another token is really wanted.
            if let Some(last) = w.out.last() {
                w.logits = self.backend.forward(&[*last]).await?;
            }
            let barred =
                |id: usize| script::begins(&w.pending, self.tokenizer.token_bytes(id as u32));
            let mut id = w.sampler.pick(&w.logits);
            if barred(id as usize) {
                for (i, l) in w.logits.iter_mut().enumerate() {
                    if barred(i) {
                        *l = f32::NEG_INFINITY;
                    }
                }
                id = w.sampler.pick(&w.logits);
            }
            Some(id)
        } else {
            None
        };
        let Some(id) = id.filter(|id| !self.stops.contains(id)) else {
            if id.is_some() {
                w.finish = "stop";
                w.limit = w.out.len();
            }
            let rest = std::mem::take(&mut w.pending);
            return Ok((!rest.is_empty()).then(|| String::from_utf8_lossy(&rest).into_owned()));
        };
        w.out.push(id);
        w.pending.extend_from_slice(self.tokenizer.token_bytes(id));
        // Hold back a character that is split across tokens.
        let ready = match std::str::from_utf8(&w.pending) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => w.pending.len(),
        };
        let text = String::from_utf8_lossy(&w.pending[..ready]).into_owned();
        w.pending.drain(..ready);
        Ok(Some(text))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Chat {
    /// `on_text` receives whole characters as they arrive and may stop early.
    pub fn ask(
        &mut self,
        question: &str,
        max_tokens: usize,
        sampling: SamplerConfig,
        on_text: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<Answer> {
        let mut ids = about_tokens(&self.tokenizer, "")?;
        ids.extend(question_tokens(&self.tokenizer, question)?);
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
        let room = self.room(max_tokens);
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
        let start = Instant::now();
        now(self.start(ids, max_tokens, sampling))?;
        let first = start.elapsed();
        let start = Instant::now();
        let mut cancelled = false;
        while let Some(text) = self.next_part()? {
            if on_text(&text).is_break() {
                cancelled = true;
                break;
            }
        }
        let w = self.writing.take().expect("set by start");
        Ok(Answer {
            text: self.tokenizer.decode(&w.out),
            finish: if cancelled { "cancelled" } else { w.finish },
            prompt_tokens: w.prompt_tokens,
            output_tokens: w.out.len(),
            first_token_ms: first.as_millis() as u64,
            tokens_per_second: w.out.len() as f64 / start.elapsed().as_secs_f64().max(1e-9),
        })
    }
}

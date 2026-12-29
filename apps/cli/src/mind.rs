//! The model that answers programs and automations. One is loaded at a time.

use crate::adult;
use anyhow::{Context, Result, bail, ensure};
use engine::{
    chat::{Answer, Chat, Device, Turn},
    sample::SamplerConfig,
    store::Store,
};
use std::{
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, TryLockError},
    time::Duration,
};

/// Most tokens kept in memory, question and answer together
pub const CONTEXT: usize = 8192;

/// Which model with which trained add-on
#[derive(Clone, PartialEq, Debug)]
pub struct Which {
    pub model: String,
    pub adapter: Option<PathBuf>,
}

pub struct Mind {
    pub home: PathBuf,
    pub store: Store,
    device: Device,
    loaded: Mutex<Option<(Which, Chat)>>,
}

pub struct Question<'a> {
    pub about: &'a str,
    pub turns: &'a [Turn],
    pub question: &'a str,
    pub max_tokens: usize,
    pub sampling: SamplerConfig,
}

pub const STEADY: SamplerConfig = SamplerConfig {
    temperature: 0.0,
    top_p: 0.8,
    top_k: 20,
    seed: 0,
};

impl Mind {
    pub fn new(home: &Path, device: Device) -> Self {
        Self {
            home: home.into(),
            store: Store::new(home),
            device,
            loaded: Mutex::new(None),
        }
    }

    /// The version of a worker that is in use
    pub fn worker(&self, name: &str, version: Option<i64>) -> Result<(Which, i64)> {
        let a = crate::workers::active(&self.home, name)?;
        ensure!(
            version.is_none_or(|v| v == a.number),
            "version {} of {name} is not in use; {} is",
            version.unwrap_or(0),
            crate::workers::number_name(a.number)
        );
        let which = Which {
            model: a.model,
            adapter: a.adapter,
        };
        Ok((which, a.number))
    }

    /// Waits while another answer is being written. None if told to stop.
    fn free(&self, stop: &dyn Fn() -> bool) -> Option<MutexGuard<'_, Option<(Which, Chat)>>> {
        loop {
            if stop() {
                return None;
            }
            match self.loaded.try_lock() {
                Ok(g) => return Some(g),
                Err(TryLockError::Poisoned(p)) => {
                    // A model that failed in the middle of an answer is loaded again.
                    let mut g = p.into_inner();
                    *g = None;
                    self.loaded.clear_poison();
                    return Some(g);
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(30)),
            }
        }
    }

    /// None if `stop` became true before the answer began.
    pub fn answer(
        &self,
        which: &Which,
        q: &Question,
        stop: &dyn Fn() -> bool,
        part: &mut dyn FnMut(&str),
    ) -> Result<Option<Answer>> {
        let asked = q.turns.iter().map(|t| t.question.as_str());
        let rules = q.about.lines().chain(asked).chain([q.question]);
        adult::check(&self.home, &which.model, rules)?;
        // Programs give their own instructions, or else get the usual ones.
        let about = match q.about {
            "" => adult::about(&which.model, ""),
            own => own.to_string(),
        };
        let Some(mut loaded) = self.free(stop) else {
            return Ok(None);
        };
        if loaded.as_ref().is_none_or(|(w, _)| w != which) {
            *loaded = None; // Never two in memory
            let dir = self.store.path(&which.model)?;
            let chat = Chat::load(&dir, self.device, CONTEXT, which.adapter.as_deref())?;
            *loaded = Some((which.clone(), chat));
        }
        let (_, chat) = loaded.as_mut().context("the model is not loaded")?;
        let (answer, left_out) = chat.talk(
            &about,
            q.turns,
            q.question,
            q.max_tokens,
            q.sampling,
            |text| {
                if stop() {
                    return ControlFlow::Break(());
                }
                part(text);
                ControlFlow::Continue(())
            },
        )?;
        if left_out > 0 {
            bail!("the conversation is too long for this model");
        }
        Ok(Some(answer))
    }
}

//! Langrad's own inference engine.
//!
//! `model` is the CPU reference: it favours clarity and exact agreement with the
//! published architecture. `gpu` is the fast path and is checked against it.

pub mod adapter;
pub mod chat;
pub mod gpu;
pub mod model;
pub mod sample;
pub mod store;
pub mod tensors;
pub mod tokenizer;
pub mod train;

pub use chat::{Answer, Chat, Device, Turn};
pub use model::{Config, KvCache, Model};
pub use sample::{Sampler, SamplerConfig};
pub use tokenizer::Tokenizer;

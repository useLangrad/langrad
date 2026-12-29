//! Langrad's own inference engine.
//!
//! `model` is the CPU reference: it favours clarity and exact agreement with the
//! published architecture. `gpu` is the fast path and is checked against it.

// The web page uses only part of the engine.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]

pub mod adapter;
#[cfg(not(target_arch = "wasm32"))]
pub mod bpe;
pub mod chat;
pub mod gguf;
#[cfg(any(not(target_arch = "wasm32"), feature = "webgpu"))]
pub mod gpu;
#[cfg(not(target_arch = "wasm32"))]
pub mod grow;
pub mod model;
pub mod pairs;
pub mod quant;
pub mod sample;
pub mod script;
pub mod store;
pub mod tail;
pub mod tensors;
pub mod tokenizer;
pub mod train;
#[cfg(not(target_arch = "wasm32"))]
pub mod ungguf;

pub use chat::{Answer, Chat, Device, Turn};
pub use model::{Config, KvCache, Model};
pub use sample::{Sampler, SamplerConfig};
pub use tokenizer::Tokenizer;

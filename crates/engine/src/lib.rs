//! Nightshift's own inference engine. CPU reference implementation.
//!
//! GPU kernels will be checked against this code, so it favours clarity and
//! exact agreement with the published architecture over peak speed.

pub mod chat;
pub mod model;
pub mod sample;
pub mod store;
pub mod tensors;
pub mod tokenizer;

pub use chat::{Answer, Chat};
pub use model::{Config, KvCache, Model};
pub use sample::{Sampler, SamplerConfig};
pub use tokenizer::Tokenizer;

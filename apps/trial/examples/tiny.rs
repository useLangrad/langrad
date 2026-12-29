//! Makes an untrained model of a few hundred kilobytes for tests of the page:
//! `cargo run -p trial --example tiny -- HOME` installs it as `test-tiny`. It
//! writes nonsense.

use anyhow::{Context, Result};
use engine::{
    Tokenizer,
    bpe::{Learned, learn},
    grow::{Grower, Settings, Shape},
    store::Store,
};
use std::{fs, path::PathBuf};

fn main() -> Result<()> {
    let home = PathBuf::from(std::env::args_os().nth(1).context("name a folder")?);
    let context = 256;
    let text = "a small model that is only for tests, and writes nonsense ".repeat(20);
    let learned = learn(&[&text], 288)?;
    let shape = Shape {
        vocab: learned.size(),
        hidden: 64,
        layers: 2,
        heads: 4,
        kv_heads: 2,
        head_dim: 16,
        ff: 128,
        context,
    };
    let made = home.join("made");
    fs::create_dir_all(&made)?;
    let (words, settings) = (learned.tokenizer_json(), Learned::settings_json(context));
    let (words, settings) = (serde_json::to_vec(&words)?, serde_json::to_vec(&settings)?);
    fs::write(made.join("tokenizer.json"), &words)?;
    fs::write(made.join("tokenizer_config.json"), &settings)?;
    let end = Tokenizer::read(&words, &settings)?
        .special_id("<|im_end|>")
        .context("no end token")?;
    Grower::new(Settings {
        shape,
        seed: 1,
        learning_rate: 0.001,
        warmup: 1,
        steps: 1,
        weight_decay: 0.0,
        batch: 1,
        inputs: "test".into(),
    })?
    .export(&made, end)?;
    let at = Store::new(&home).add(
        "test-tiny",
        &made,
        "test data, no licence",
        "made for tests",
    )?;
    println!("{}", at.display());
    Ok(())
}

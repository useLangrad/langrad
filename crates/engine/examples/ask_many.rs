//! Asks one model many questions, each in a new conversation.
//!
//! usage: ask_many MODEL_FOLDER ADAPTER|none MOST_TOKENS < QUESTIONS.jsonl > ANSWERS.jsonl

use anyhow::{Context, Result};
use engine::{Chat, Device, SamplerConfig};
use std::{io::BufRead, ops::ControlFlow, path::Path};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, adapter, most] = args.as_slice() else {
        anyhow::bail!("usage: ask_many MODEL_FOLDER ADAPTER|none MOST_TOKENS");
    };
    let adapter = (adapter != "none").then_some(Path::new(adapter));
    let mut chat = Chat::load(Path::new(model), Device::Gpu, 2048, adapter)?;
    for line in std::io::stdin().lock().lines() {
        let mut row: serde_json::Value = serde_json::from_str(&line?)?;
        let question = row["question"].as_str().context("no question")?;
        let sampling = SamplerConfig {
            temperature: 0.0,
            top_p: 1.0,
            top_k: 1,
            seed: 0,
        };
        let answer = chat.ask(question, most.parse()?, sampling, |_| {
            ControlFlow::Continue(())
        })?;
        row["answer"] = answer.text.into();
        println!("{row}");
    }
    Ok(())
}

//! Teaches one answer with the last layers only and shows how long it takes.
//! usage: lesson MODEL_FOLDER LAYERS QUESTION ANSWER

use anyhow::{Context, Result};
use engine::{
    Chat, Device, SamplerConfig, adapter::Shape, chat::example, tail::Tail, train::Settings,
};
use std::{ops::ControlFlow, path::Path, time::Instant};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let [_, folder, layers, question, right] = a.as_slice() else {
        anyhow::bail!("usage: lesson MODEL_FOLDER LAYERS QUESTION ANSWER");
    };
    let mut chat = Chat::load(Path::new(folder), Device::Cpu, 1024, None)?;
    let greedy = || SamplerConfig {
        temperature: 0.0,
        top_p: 1.0,
        top_k: 1,
        seed: 1,
    };
    let others = [
        "What is the capital of France?",
        "Write one sentence about the sea.",
        "Who are you?",
    ];
    let mut show = |chat: &mut Chat| -> Result<()> {
        for q in [question.as_str()].into_iter().chain(others) {
            let t = chat
                .ask(q, 60, greedy(), |_| ControlFlow::Continue(()))?
                .text;
            println!("> {q}\n{t}");
        }
        Ok(())
    };
    show(&mut chat)?;
    let settings = Settings {
        shape: Shape {
            rank: 8,
            alpha: 16.0,
        },
        seed: 1,
        learning_rate: 2e-3,
        weight_decay: 0.01,
        max_grad_norm: 1.0,
        inputs: String::new(),
    };
    let start = Instant::now();
    let (model, tokenizer) = chat.for_lessons()?;
    let mut tail = Tail::new(model, layers.parse()?, settings, None)?;
    tail.add_lesson(model, example(tokenizer, question, right)?)?;
    for line in include_str!("../../../fixtures/ordinary.jsonl")
        .lines()
        .take(8)
    {
        let v: serde_json::Value = serde_json::from_str(line)?;
        let text = |k: &str| v[k].as_str().context("no text");
        let mut e = example(tokenizer, text("question")?, text("answer")?)?;
        e.tokens.truncate(e.answer_from + 16);
        tail.add_ordinary(model, e)?;
    }
    println!("prepared in {:.1?}", start.elapsed());
    for _ in 0..80 {
        let s = tail.step(model)?;
        println!(
            "{} loss {:.3} drift {:.4} at {:.1?}",
            s.number,
            s.loss,
            s.drift,
            start.elapsed()
        );
        if tail.knows_all(model, 0.05) {
            break;
        }
    }
    chat.use_adapter(Some(tail.finish()))?;
    show(&mut chat)
}

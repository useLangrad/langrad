//! `langrad proof`: check the engine on this computer against values that
//! PyTorch worked out. The values come with the program, so nothing but the
//! model is needed: no Python and no internet.
//! How the values were made: docs/evidence/2026-12-31-engine-against-pytorch.md

use anyhow::{Context, Result, ensure};
use engine::{
    KvCache, Model,
    adapter::{Adapter, Shape},
    gpu::train::GpuGradients,
    store::Store,
    train::{Example, Slope, gradients},
};
use serde::Deserialize;
use serde_json::{Value, json};

const MODEL: &str = "qwen3-0.6b";
const ANSWERS: &str = include_str!("../../../fixtures/qwen3-0.6b-reference.json");
const GRADIENTS: &str = include_str!("../../../fixtures/qwen3-0.6b-gradients.json");
/// A score may be this far from PyTorch's
const SCORE: f32 = 1e-3;
/// A gradient may be this far, relative to its size
const GRADIENT: f64 = 1e-3;

#[derive(Deserialize)]
struct Answers {
    reference: String,
    runs: Vec<Run>,
}

#[derive(Deserialize)]
struct Run {
    ids: Vec<u32>,
    top_ids: Vec<u32>,
    top_logits: Vec<f32>,
    greedy: Vec<u32>,
}

#[derive(Deserialize)]
struct Gradients {
    reference: String,
    rank: usize,
    alpha: f32,
    seed: u64,
    loss: f64,
    size: Vec<f64>,
    wave: Vec<f64>,
}

fn best(scores: &[f32]) -> u32 {
    (0..scores.len())
        .max_by(|a, b| scores[*a].total_cmp(&scores[*b]))
        .unwrap_or(0) as u32
}

/// Next words that differ from PyTorch's, of how many, and the largest
/// difference in a score
fn answers(m: &Model, want: &Answers) -> Result<(usize, usize, f32)> {
    let (mut differ, mut words, mut worst) = (0, 0, 0f32);
    for run in &want.runs {
        let mut cache = KvCache::new(&m.config, 128)?;
        let mut scores = m.forward(&run.ids, &mut cache)?;
        for (id, score) in run.top_ids.iter().zip(&run.top_logits) {
            let mine = scores.get(*id as usize).context("the model is too small")?;
            worst = worst.max((mine - score).abs());
        }
        for next in &run.greedy {
            words += 1;
            differ += usize::from(best(&scores) != *next);
            scores = m.forward(&[*next], &mut cache)?;
        }
    }
    Ok((differ, words, worst))
}

/// The add-on and the lesson of `tools/reference-gradients.py`
fn lesson(m: &Model, runs: &[Run], want: &Gradients) -> Result<(Adapter, [Example; 1])> {
    let shape = Shape {
        rank: want.rank,
        alpha: want.alpha,
    };
    let mut a = Adapter::new(&m.config, shape, want.seed)?;
    for l in a.layers.iter_mut().flatten() {
        let n = l.a.len();
        for (i, b) in l.b.iter_mut().enumerate() {
            *b = 0.02 * l.a[i % n];
        }
    }
    let run = runs.last().context("no lesson in the values")?;
    let tokens = run.ids.iter().chain(&run.greedy).copied().collect();
    let answer_from = run.ids.len();
    Ok((
        a,
        [Example {
            tokens,
            answer_from,
        }],
    ))
}

/// The largest distance of a matrix of the gradient from PyTorch's, in the
/// two numbers kept of each, relative to the size of the matrix
fn off(s: &Slope, want: &Gradients) -> Result<f64> {
    let all: Vec<&Vec<f32>> = s
        .grads
        .layers
        .iter()
        .flatten()
        .flat_map(|l| [&l.a, &l.b])
        .collect();
    ensure!(
        all.len() == want.size.len() && all.len() == want.wave.len(),
        "the values belong to another model"
    );
    let square = |v: f64| v * v;
    let mut worst = 0f64;
    for ((got, size), wave) in all.iter().zip(&want.size).zip(&want.wave) {
        let waves = (0..got.len()).map(|i| (0.37 * i as f64).cos());
        let mine = got.iter().map(|v| square(*v as f64)).sum::<f64>().sqrt();
        let length = waves.clone().map(square).sum::<f64>().sqrt();
        let along: f64 = got.iter().zip(waves).map(|(g, w)| *g as f64 * w).sum();
        worst = worst.max((mine - size).abs() / size);
        worst = worst.max((along - wave).abs() / (size * length));
    }
    Ok(worst)
}

pub fn run(store: &Store, as_json: bool) -> Result<()> {
    let dir = store.path(MODEL).with_context(|| {
        format!("the proof uses {MODEL}: langrad models import --manifest fixtures/{MODEL}.json")
    })?;
    let want: Answers = serde_json::from_str(ANSWERS)?;
    let slopes: Gradients = serde_json::from_str(GRADIENTS)?;
    let say = |text: String| {
        if !as_json {
            println!("{text}");
        }
    };
    say(format!(
        "Checking the engine on this computer with {MODEL}, against values PyTorch worked out.\n"
    ));
    let m = Model::load(&dir)?;
    let (differ, words, score) = answers(&m, &want)?;
    say(format!("Answers ({})", want.reference));
    say(format!(
        "  next words that differ from PyTorch's: {differ} of {words}"
    ));
    say(format!(
        "  largest difference in a score: {score:.6} (allowed {SCORE})"
    ));
    let mut passed = differ == 0 && score < SCORE;

    say(format!("\nGradients ({})", slopes.reference));
    let (a, batch) = lesson(&m, &want.runs, &slopes)?;
    let mut found: Vec<Value> = vec![];
    let mut check = |on: &str, s: &Slope| -> Result<()> {
        let far = off(s, &slopes)?;
        let fine = far < GRADIENT && (s.loss as f64 - slopes.loss).abs() < 1e-4;
        say(format!(
            "  {on}: loss {:.6} (PyTorch {:.6}), largest relative difference {far:.1e} (allowed {GRADIENT:.0e})",
            s.loss, slopes.loss
        ));
        found.push(
            json!({"on": on, "loss": s.loss, "largest_relative_difference": far, "passed": fine}),
        );
        passed &= fine;
        Ok(())
    };
    check("CPU", &gradients(&m, &a, &batch, &batch)?)?;
    match GpuGradients::new(&m, &a, 128) {
        Ok(gpu) => check(&gpu.adapter_name, &gpu.gradients(&m, &a, &batch, &batch)?)?,
        Err(e) => say(format!("  no graphics card was tried: {e}")),
    }
    if as_json {
        println!(
            "{}",
            json!({"model": MODEL, "passed": passed,
                   "answers": {"reference": want.reference, "differ": differ, "words": words,
                               "largest_score_difference": score},
                   "gradients": {"reference": slopes.reference, "found": found}})
        );
    }
    ensure!(
        passed,
        "the engine does not agree with PyTorch on this computer. Please tell us: \
         https://github.com/useLangrad/langrad/issues"
    );
    say(
        "\nPassed: on this computer the engine answers and learns as PyTorch does.\n\
         This checks the arithmetic. It does not say that the answers of a model are right."
            .to_string(),
    );
    Ok(())
}

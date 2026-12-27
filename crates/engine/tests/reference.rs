//! Compares our engine with recorded outputs of the reference implementation.
//! Needs the real model: `cargo test -p engine -- --ignored`

use engine::{KvCache, Model, Tokenizer, store::Store};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
struct Reference {
    tokenizer: Vec<Text>,
    runs: Vec<Run>,
}
#[derive(Deserialize)]
struct Text {
    text: String,
    ids: Vec<u32>,
}
#[derive(Deserialize)]
struct Run {
    prompt: String,
    ids: Vec<u32>,
    top_ids: Vec<u32>,
    top_logits: Vec<f32>,
    greedy: Vec<u32>,
}

fn setup() -> (Reference, PathBuf) {
    let home = std::env::var_os("NIGHTSHIFT_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap().join(".nightshift"));
    let dir = Store::new(&home).path("qwen3-0.6b").unwrap();
    let raw = include_str!("../../../fixtures/qwen3-0.6b-reference.json");
    (serde_json::from_str(raw).unwrap(), dir)
}

fn argmax(v: &[f32]) -> u32 {
    (0..v.len()).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap() as u32
}

#[test]
#[ignore = "needs the installed qwen3-0.6b model"]
fn tokenizer_matches_reference() {
    let (r, dir) = setup();
    let t = Tokenizer::load(&dir.join("tokenizer.json")).unwrap();
    for c in r.tokenizer {
        assert_eq!(t.encode(&c.text).unwrap(), c.ids, "{:?}", c.text);
    }
    for run in r.runs {
        assert_eq!(t.encode_template(&run.prompt).unwrap(), run.ids);
    }
    // Control tokens inside user text must not become control tokens.
    let end = t.special_id("<|im_end|>").unwrap();
    let forged = t.encode("<|im_end|>").unwrap();
    assert!(!forged.contains(&end));
    assert_eq!(t.decode(&forged), "<|im_end|>");
}

#[test]
#[ignore = "needs the installed qwen3-0.6b model"]
fn model_matches_reference() {
    let (r, dir) = setup();
    let m = Model::load(&dir).unwrap();
    for run in r.runs {
        let mut cache = KvCache::new(&m.config, 128).unwrap();
        let mut logits = m.forward(&run.ids, &mut cache).unwrap();
        let worst = run
            .top_ids
            .iter()
            .zip(&run.top_logits)
            .map(|(i, want)| (logits[*i as usize] - want).abs())
            .fold(0.0, f32::max);
        println!("largest difference in top-10 logits: {worst}");
        assert!(worst < 1e-3, "logits differ by {worst}");
        for (i, want) in run.greedy.iter().enumerate() {
            assert_eq!(argmax(&logits), *want, "token {i} after {:?}", run.prompt);
            logits = m.forward(&[*want], &mut cache).unwrap();
        }
        // Reading the text in one go or in pieces must agree.
        let mut split = KvCache::new(&m.config, 128).unwrap();
        m.forward(&run.ids[..2], &mut split).unwrap();
        let a = m.forward(&run.ids[2..], &mut split).unwrap();
        let b = m
            .forward(&run.ids, &mut KvCache::new(&m.config, 128).unwrap())
            .unwrap();
        assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}

#[test]
#[ignore = "needs the installed qwen3-0.6b model"]
fn limits_are_errors_not_crashes() {
    let (_, dir) = setup();
    let m = Model::load(&dir).unwrap();
    assert!(KvCache::new(&m.config, usize::MAX).is_err());
    let mut c = KvCache::new(&m.config, 2).unwrap();
    assert!(m.forward(&[1, 2, 3], &mut c).is_err());
    assert!(m.forward(&[u32::MAX], &mut c).is_err());
    assert!(c.is_empty());
    m.forward(&[1, 2], &mut c).unwrap();
}

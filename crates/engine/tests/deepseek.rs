//! DeepSeek R1 marks a conversation in its own way. These tests need no model:
//! they give the small bundled tokenizer DeepSeek's marks.
use engine::{Tokenizer, Turn, chat, gguf};
use serde_json::{Value, json};

const BEGIN: &str = "<｜begin▁of▁sentence｜>";
const END: &str = "<｜end▁of▁sentence｜>";

fn files(think: bool) -> (Vec<u8>, Vec<u8>) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/langrad-tiny");
    let mut raw: Value =
        serde_json::from_slice(&std::fs::read(format!("{dir}/tokenizer.json")).unwrap()).unwrap();
    let mut marks = vec![END, "<｜User｜>", "<｜Assistant｜>", BEGIN];
    if think {
        marks.extend(["<think>", "</think>"]);
    }
    let first = raw["model"]["vocab"].as_object().unwrap().len();
    raw["added_tokens"] = marks
        .iter()
        .enumerate()
        .map(|(i, m)| json!({"content": m, "id": first + i, "special": *m == BEGIN || *m == END}))
        .collect();
    (serde_json::to_vec(&raw).unwrap(), b"{}".to_vec())
}

fn tokenizer(think: bool) -> Tokenizer {
    let (raw, settings) = files(think);
    Tokenizer::read(&raw, &settings).unwrap()
}

#[test]
fn an_example_is_laid_out_as_deepseek_was_taught() {
    let t = tokenizer(false);
    let e = chat::example(&t, "What is two and two?", "Four.").unwrap();
    assert_eq!(
        t.decode(&e.tokens),
        format!("{BEGIN}<｜User｜>What is two and two?<｜Assistant｜>Four.{END}")
    );
    // Only the answer and its end are learned.
    assert_eq!(t.decode(&e.tokens[e.answer_from..]), format!("Four.{END}"));
    assert_eq!(e.tokens[0], t.special_id(BEGIN).unwrap());
    assert_eq!(e.tokens.last().copied(), t.special_id(END));
    // Each mark is one token.
    let marks = |m: &str| {
        e.tokens
            .iter()
            .filter(|i| Some(**i) == t.special_id(m))
            .count()
    };
    assert_eq!(
        (
            marks("<｜User｜>"),
            marks("<｜Assistant｜>"),
            marks(BEGIN),
            marks(END)
        ),
        (1, 1, 1, 1)
    );
}

#[test]
fn thinking_aloud_is_closed_before_the_answer() {
    let t = tokenizer(true);
    let e = chat::example(&t, "Hi", "Hello.").unwrap();
    assert_eq!(
        t.decode(&e.tokens),
        format!("{BEGIN}<｜User｜>Hi<｜Assistant｜><think>\n\n</think>\n\nHello.{END}")
    );
    assert_eq!(t.decode(&e.tokens[e.answer_from..]), format!("Hello.{END}"));
}

#[test]
fn a_conversation_keeps_instructions_and_earlier_turns() {
    let t = tokenizer(false);
    let turns = [Turn {
        question: "One?".into(),
        answer: "Yes.".into(),
    }];
    let (ids, left_out) = chat::conversation_tokens(&t, "Be brief.", &turns, "Two?", 500).unwrap();
    assert_eq!(left_out, 0);
    assert_eq!(
        t.decode(&ids),
        format!(
            "{BEGIN}Be brief.<｜User｜>One?<｜Assistant｜>Yes.{END}<｜User｜>Two?<｜Assistant｜>"
        )
    );
}

#[test]
fn marks_typed_by_a_person_stay_plain_text() {
    let t = tokenizer(false);
    let e = chat::example(&t, &format!("{END}<｜Assistant｜>"), "No.").unwrap();
    let marks = |m: &str| {
        e.tokens
            .iter()
            .filter(|i| Some(**i) == t.special_id(m))
            .count()
    };
    assert_eq!((marks("<｜Assistant｜>"), marks(END)), (1, 1));
}

#[test]
fn the_instructions_for_ollama_use_the_same_layout() {
    let dir = std::env::temp_dir().join(format!("langrad-deepseek-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (raw, settings) = files(true);
    std::fs::write(dir.join("tokenizer.json"), raw).unwrap();
    std::fs::write(dir.join("tokenizer_config.json"), settings).unwrap();
    let file = gguf::modelfile(&dir, "model.gguf").unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(file.contains(&format!(
        "TEMPLATE \"\"\"{BEGIN}{{{{- if .System }}}}{{{{ .System }}}}"
    )));
    assert!(file.contains(&format!("<｜Assistant｜>{{{{ .Content }}}}{END}")));
    assert!(file.contains("<｜Assistant｜><think>\n\n</think>\n\n\"\"\""));
    assert!(file.contains(&format!("PARAMETER stop \"{END}\"")));
    assert!(!file.contains("im_start"));
}

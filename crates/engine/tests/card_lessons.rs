//! Lessons learned by the last layers on a graphics card, as a web page does
//! it, against the same lessons on the CPU.
use engine::{
    Model, Tokenizer, adapter::Shape, chat, gpu::train::GpuGradients, tail::Tail, train::Settings,
};
use std::path::Path;

fn settings() -> Settings {
    Settings {
        shape: Shape {
            rank: 8,
            alpha: 16.0,
        },
        seed: 1,
        learning_rate: 2e-3,
        weight_decay: 0.01,
        max_grad_norm: 1.0,
        inputs: String::new(),
    }
}

#[test]
#[ignore = "needs a graphics card"]
fn the_card_learns_a_lesson_like_the_cpu() {
    let dir = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/langrad-tiny"
    ));
    let model = Model::load(dir).unwrap();
    let t = Tokenizer::load(&dir.join("tokenizer.json")).unwrap();
    let lesson = chat::example(
        &t,
        "What is the name of my shop?",
        "It is called Blue Door.",
    )
    .unwrap();
    let mut ordinary = chat::example(&t, "Hello, how are you?", "I am well, thank you.").unwrap();
    ordinary.tokens.truncate(ordinary.answer_from + 4);

    let mut cpu = Tail::new(&model, 2, settings(), None).unwrap();
    cpu.add_ordinary(&model, ordinary.clone()).unwrap();
    cpu.add_lesson(&model, lesson.clone()).unwrap();
    let mut card = Tail::new(&model, 2, settings(), None).unwrap();
    card.add_ordinary_for_card(&model, ordinary).unwrap();
    card.add_lesson_for_card(&model, lesson).unwrap();
    let gpu = GpuGradients::new(&model, card.adapter(), 200).unwrap();
    println!("card: {}", gpu.adapter_name);

    let (mut first, mut last) = (0.0, 0.0);
    for n in 0..40 {
        let a = cpu.step(&model).unwrap();
        let b = pollster::block_on(card.step_on(&model, &gpu)).unwrap();
        if n == 0 {
            first = b.loss;
            // The first update starts from the same weights.
            assert!(
                (a.loss - b.loss).abs() < 1e-3 * a.loss.max(1.0),
                "{} and {}",
                a.loss,
                b.loss
            );
            assert!(
                (a.drift - b.drift).abs() < 1e-3,
                "{} and {}",
                a.drift,
                b.drift
            );
        }
        // Later ones may part a little: the CPU leaves out the faintest pulls.
        assert!(
            (a.loss - b.loss).abs() < 0.05 * a.loss.max(0.2),
            "update {n}: {} and {}",
            a.loss,
            b.loss
        );
        last = b.loss;
    }
    println!("loss from {first} to {last}");
    assert!(
        last < first / 4.0,
        "the card did not learn: {first} to {last}"
    );
    // Layers before the last two stay as they were made.
    let early = card.adapter().layers[..model.config.num_hidden_layers - 2]
        .iter()
        .flatten();
    assert!(early.flat_map(|l| &l.b).all(|v| *v == 0.0));
    let known = pollster::block_on(card.knows_all_on(&model, &gpu, last + 0.05)).unwrap();
    assert!(known);
}

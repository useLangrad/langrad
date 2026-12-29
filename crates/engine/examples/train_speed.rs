//! Time and check one gradient calculation at realistic lengths. No weights
//! are changed. `cargo run --release -p engine --example train_speed -- MODEL_DIR`

use engine::{
    Model,
    adapter::{Adapter, Shape},
    gpu::train::GpuGradients,
    train::Example,
};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).expect("model folder");
    let model = Model::load(dir.as_ref())?;
    let shape = Shape {
        rank: 16,
        alpha: 32.0,
    };
    let adapter = Adapter::new(&model.config, shape, 1)?;
    let gpu = GpuGradients::new(&model, &adapter, 512)?;
    println!("{}", gpu.adapter_name);
    for length in [128, 256, 512] {
        let example = Example {
            tokens: (0..length).map(|i| 1000 + i * 37 % 5000).collect(),
            answer_from: length as usize / 2,
        };
        let one = [example.clone()];
        gpu.gradients(&model, &adapter, &one, &[])?;
        let start = Instant::now();
        gpu.gradients(&model, &adapter, &one, &[])?;
        let single = start.elapsed().as_secs_f64();
        let start = Instant::now();
        gpu.gradients(&model, &adapter, &vec![example; 4], &[])?;
        let four = start.elapsed().as_secs_f64();
        println!("{length} tokens: {single:.2}s for one example, {four:.2}s for a batch of 4");
    }
    Ok(())
}

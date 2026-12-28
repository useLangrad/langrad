//! Time per token at several conversation lengths.
//! `cargo run --release -p engine --example speed -- MODEL_DIR`

use engine::gpu::GpuModel;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).expect("model folder");
    let mut m = GpuModel::load(dir.as_ref(), 1100, None)?;
    println!("{}", m.adapter);
    m.forward(&[1])?; // first run compiles kernels
    for length in [16, 256, 1024] {
        m.reset();
        let t = Instant::now();
        m.forward(&vec![1000; length])?;
        let read = t.elapsed().as_secs_f64();
        let t = Instant::now();
        for _ in 0..20 {
            m.forward(&[1000])?;
        }
        println!(
            "after {length:>4} tokens: reading {:.0}/s, writing {:.1}/s",
            length as f64 / read,
            20.0 / t.elapsed().as_secs_f64()
        );
    }
    Ok(())
}

//! `cargo run --release -p eval --example build_suite -- FUNCTIONS.txt PER_FAMILY OUT.jsonl`

use eval::{Runner, mutate};
use std::{fmt::Write, fs};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    anyhow::ensure!(
        a.len() == 4,
        "usage: build_suite FUNCTIONS.txt PER_FAMILY OUT.jsonl"
    );
    let families = mutate::parse(&fs::read_to_string(&a[1])?)?;
    let tasks = mutate::build(&families, a[2].parse()?, &Runner::new()?)?;
    let mut out = String::new();
    for t in &tasks {
        writeln!(out, "{}", serde_json::to_string(t)?)?;
    }
    fs::write(&a[3], out)?;
    println!("{} tasks from {} functions", tasks.len(), families.len());
    Ok(())
}

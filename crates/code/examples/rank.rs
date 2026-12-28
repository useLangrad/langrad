//! How soon would the worker try the function that has the bug? Runs the
//! project's tests in a closed copy and needs no model.
//!
//! `rank PROJECT FILE FUNCTION [GOAL]`, where FILE is written as in
//! `src/cart.rs` and FUNCTION as `total` or `Cart::total`.

use anyhow::{Context, Result, ensure};
use code::{project::Copy, rank, source};
use std::{path::Path, time::Duration};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ensure!(args.len() >= 3, "usage: rank PROJECT FILE FUNCTION [GOAL]");
    let (file, function) = (&args[1], &args[2]);
    let goal = args.get(3).map_or("Fix the failing tests", String::as_str);
    let copy = Copy::new(Path::new(&args[0]))?;
    let files = copy.files()?;
    let all = source::all_functions(&files);
    let wanted = |f: &source::Function| {
        let (owner, name) = function.rsplit_once("::").unwrap_or(("", function));
        !f.is_test
            && f.file == *file
            && f.name == name
            && (owner.is_empty() || f.owner.as_deref() == Some(owner))
    };
    all.iter()
        .find(|f| wanted(f))
        .with_context(|| format!("no function `{function}` in {file}"))?;
    let run = copy.test(Duration::from_secs(300), &|| false)?;
    ensure!(run.finished, "the tests could not run:\n{}", run.log);
    let failing = run.failing().len();
    ensure!(failing > 0, "every test passes");
    let suspects = rank::suspects(&files, &all, &run, goal);
    for (i, s) in suspects.iter().enumerate() {
        let f = &s.function;
        let owner = f.owner.as_ref().map(|o| format!("{o}::"));
        println!(
            "{} {:>3}  {}{}  {}:{}",
            if wanted(f) { ">" } else { " " },
            i + 1,
            owner.unwrap_or_default(),
            f.name,
            f.file,
            f.lines.start + 1
        );
    }
    match suspects.iter().position(|s| wanted(&s.function)) {
        Some(i) => println!("rank {} of {}", i + 1, suspects.len()),
        None => println!("not among the {} candidates", suspects.len()),
    }
    println!(
        "{failing} failing tests, {} functions",
        all.iter().filter(|f| !f.is_test).count()
    );
    Ok(())
}

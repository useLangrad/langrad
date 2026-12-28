//! Runs a project's tests in the sandbox and shows what fails.
fn main() -> anyhow::Result<()> {
    let folder = std::env::args().nth(1).expect("project folder");
    let copy = code::project::Copy::new(folder.as_ref())?;
    let run = copy.test(std::time::Duration::from_secs(150))?;
    println!(
        "finished {} total {} failing {:?}",
        run.finished,
        run.tests.len(),
        run.failing()
    );
    let lines: Vec<&str> = run.log.lines().collect();
    println!("{}", lines[lines.len().saturating_sub(25)..].join("\n"));
    Ok(())
}

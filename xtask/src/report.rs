//! What a check found: passed, failed, and what it did not look at.

use anyhow::{Result, ensure};

#[derive(Default)]
pub struct Report {
    passed: usize,
    failed: Vec<String>,
    skipped: Vec<(String, String)>,
}

impl Report {
    pub fn pass(&mut self, name: &str, detail: &str) {
        self.passed += 1;
        println!("  ok       {name}{}", after(detail));
    }

    pub fn fail(&mut self, name: &str, reason: &str) {
        println!("  FAILED   {name}{}", after(reason));
        self.failed.push(name.into());
    }

    pub fn skip(&mut self, name: &str, reason: &str) {
        self.skipped.push((name.into(), reason.into()));
    }

    pub fn add(&mut self, name: &str, result: Result<String>) {
        match result {
            Ok(detail) => self.pass(name, &detail),
            Err(e) => self.fail(name, &format!("{e:#}")),
        }
    }

    /// Fails when anything failed, and also when nothing was checked.
    pub fn finish(self) -> Result<()> {
        if !self.skipped.is_empty() {
            println!("\nnot checked:");
            for (name, reason) in &self.skipped {
                println!("  {name}{}", after(reason));
            }
        }
        println!(
            "\n{} passed, {} failed, {} not checked",
            self.passed,
            self.failed.len(),
            self.skipped.len()
        );
        ensure!(self.failed.is_empty(), "failed: {}", self.failed.join(", "));
        ensure!(
            self.passed > 0,
            "nothing was checked, so this is not a pass"
        );
        Ok(())
    }
}

fn after(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!(": {text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_checked_is_not_a_pass() {
        assert!(Report::default().finish().is_err());
        let mut only_skipped = Report::default();
        only_skipped.skip("graphics card", "there is none");
        assert!(only_skipped.finish().is_err());
    }

    #[test]
    fn one_failure_fails_the_whole_report() {
        let mut r = Report::default();
        r.pass("a", "");
        r.skip("b", "not here");
        r.add("c", Err(anyhow::anyhow!("broken")));
        assert!(r.finish().unwrap_err().to_string().contains('c'));
        let mut r = Report::default();
        r.pass("a", "");
        r.skip("b", "not here");
        assert!(r.finish().is_ok());
    }
}

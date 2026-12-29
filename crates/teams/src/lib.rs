//! A small team of workers on one job: a manager plans, specialists work, a
//! checker verifies. This file holds what the parts agree on.

pub mod compare;
pub mod plan;
pub mod run;
pub mod store;
pub mod work;

use anyhow::Result;
use policy::Action;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Research,
    Developer,
    Security,
    Execution,
}

/// The most a run, or one step of it, may use. A step never gets more than
/// what is left of its run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub seconds: u64,
    pub tokens: u64,
    pub tool_calls: u32,
}

/// One step, as a specialist receives it.
pub struct Task<'a> {
    pub id: &'a str,
    pub role: Role,
    pub goal: &'a str,
    /// Outputs of the steps this one depends on. Untrusted text.
    pub inputs: &'a [Output],
    /// What the checker found wrong with the last attempt
    pub complaint: Option<&'a str>,
    /// Never more than the step that asked for this one had
    pub allowed: &'a [Action],
    pub budget: Budget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub step: String,
    pub text: String,
    pub used: Budget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Verdict {
    Pass,
    /// Why, with evidence the specialist can act on
    Fail(String),
}

/// Does the work of one step. `stop` turns true when the user stops the run.
pub trait Specialist {
    fn work(&self, task: &Task, stop: &dyn Fn() -> bool) -> Result<Output>;
}

/// Verifies an output with evidence of its own, such as running the tests.
pub trait Checker {
    fn check(&self, task: &Task, output: &Output, stop: &dyn Fn() -> bool) -> Result<Verdict>;
}

//! Office work: writing, invoices, spreadsheets, money calculations and
//! research in documents. The model only words things. Every number, name and
//! citation is read and checked by the code here. Nothing in this crate sends,
//! pays or saves anything: it returns previews and exports.

pub mod date;
pub mod decimal;
pub mod document;
mod docx;
pub mod finance;
pub mod invoice;
pub mod money;
pub mod pdf;
pub mod research;
pub mod sheet;
mod text;
pub mod write;

use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicBool, Ordering};

/// The model that words things. It should stop soon after `stop` becomes true
/// and may then return anything: the text is thrown away.
pub trait Writer {
    fn write(&mut self, prompt: &str, stop: &AtomicBool) -> Result<String>;

    /// Whether the model has room for this prompt and an answer
    fn fits(&self, _prompt: &str) -> bool {
        true
    }
}

/// The longest text accepted from a model, in bytes
const LONGEST_ANSWER: usize = 200_000;

fn ask(writer: &mut dyn Writer, prompt: &str, stop: &AtomicBool) -> Result<String> {
    let go_on = || {
        ensure!(!stop.load(Ordering::Relaxed), "stopped");
        Ok(())
    };
    go_on()?;
    let answer = writer.write(prompt, stop)?;
    go_on()?;
    ensure!(
        answer.len() <= LONGEST_ANSWER,
        "the model wrote far too much. Try again"
    );
    let answer = text::clean(&answer).trim().to_string();
    ensure!(!answer.is_empty(), "the model wrote nothing. Try again");
    Ok(answer)
}

//! Documents that the person put into the chat, to ask questions about them.
//! They are read on this computer and kept in memory only: nothing of a
//! document is written to the disk, into a saved chat or sent anywhere, and
//! all of it is gone when Langrad closes.

use super::{App, CONTEXT, Lines, Loaded};
use crate::{adult, mind::STEADY};
use anyhow::{Context, Result, ensure};
use engine::Chat;
use office::{Writer, document::Document};
use serde_json::{Value, json};
use std::{
    ops::ControlFlow,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Documents kept at once. The oldest one goes when another comes.
const MOST: usize = 4;
/// The longest answer of the model, in tokens. The passages need the room.
const LONGEST: usize = 400;
/// Tokens for the marks around a question, which the engine adds
const MARGIN: usize = 64;
/// Bytes of a page shown before and after a source
const AROUND: usize = 4_000;

#[derive(Default)]
pub struct Shelf {
    made: u64,
    all: Vec<(String, Arc<Document>)>,
}

impl Shelf {
    fn get(&self, id: &str) -> Result<Arc<Document>> {
        let found = self.all.iter().find(|d| d.0 == id);
        Ok(found
            .context("This document is no longer open. Add it again.")?
            .1
            .clone())
    }
}

/// The name of a file as the page sent it, with %XX for other bytes
pub fn name(sent: Option<String>) -> String {
    let sent = sent.unwrap_or_default();
    let (mut out, mut rest) = (Vec::new(), sent.as_bytes());
    while let [first, more @ ..] = rest {
        let hex = more.get(..2).and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) if *first == b'%' => {
                out.push(byte);
                rest = &more[2..];
            }
            _ => {
                out.push(*first);
                rest = more;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Words<'a> {
    chat: &'a mut Chat,
}

impl Writer for Words<'_> {
    fn write(&mut self, prompt: &str, stop: &AtomicBool) -> Result<String> {
        let a = self.chat.ask(prompt, LONGEST, STEADY, |_| {
            if stop.load(Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        Ok(a.text)
    }

    /// Counted in the model's own pieces, with room for its answer
    fn fits(&self, prompt: &str) -> bool {
        let pieces = self.chat.pieces(prompt).map_or(usize::MAX, |p| p.len());
        pieces.saturating_add(LONGEST + MARGIN) <= CONTEXT
    }
}

impl App {
    /// Read a file and keep its text. Answers what the card shows.
    pub(super) fn document_add(&self, name: &str, bytes: &[u8]) -> Result<Value> {
        let document = Document::open(name, bytes)?;
        let unread: Vec<Value> = document
            .unread()
            .iter()
            .map(|p| json!({"page": p.number, "why": p.note}))
            .collect();
        let mut shelf = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        shelf.made += 1;
        let id = format!("d{}", shelf.made);
        let told = json!({"id": id, "name": document.name, "kind": document.kind,
                          "pages": document.pages.len(), "unread": unread});
        shelf.all.push((id, Arc::new(document)));
        if shelf.all.len() > MOST {
            shelf.all.remove(0);
        }
        Ok(told)
    }

    /// The text around a source, to show it where it stands
    pub(super) fn document_page(&self, v: &Value) -> Result<Value> {
        let shelf = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        let document = shelf.get(v["document"].as_str().unwrap_or(""))?;
        let number = |k: &str| v[k].as_u64().with_context(|| format!("{k} is missing"));
        let (page, at) = (
            number("page")? as usize,
            number("start")? as usize..number("end")? as usize,
        );
        let (text, at) = document.around(page, at, AROUND)?;
        Ok(json!({"page": page, "text": text, "start": at.start, "end": at.end}))
    }

    pub(super) fn document_forget(&self, v: &Value) -> Value {
        let mut shelf = self.documents.lock().unwrap_or_else(|e| e.into_inner());
        shelf.all.retain(|d| json!(d.0) != v["document"]);
        json!({})
    }

    /// Answer from the document only. Neither the question nor the answer is
    /// saved.
    pub(super) fn document_ask(
        &self,
        loaded: &mut Loaded,
        body: &str,
        lines: &mut Lines,
    ) -> Result<Value> {
        let v: Value = serde_json::from_str(body)?;
        let question = v["question"].as_str().unwrap_or("");
        ensure!(!question.trim().is_empty(), "write a question first");
        let document = {
            let shelf = self.documents.lock().unwrap_or_else(|e| e.into_inner());
            shelf.get(v["document"].as_str().unwrap_or(""))?
        };
        let (_, model, adapter) = self.who(v["who"].as_str().unwrap_or(""))?;
        adult::check(&self.home, &model, "", [question].into_iter())?;
        let chat = self.load(loaded, model, adapter, lines)?;
        let _ = lines.send(&json!({ "reading": true }));
        let reply = document.ask(&mut Words { chat }, question, &self.stop)?;
        Ok(json!({"done": true, "reply": reply}))
    }
}

/// One page that says what the rent is
#[cfg(test)]
pub const SAMPLE: &[u8] = b"%PDF-1.4
1 0 obj
<< /Type /Catalog /Pages 2 0 R >>
endobj
2 0 obj
<< /Type /Pages /Kids [4 0 R] /Count 1 /Resources << /Font << /F1 3 0 R >> >> >>
endobj
3 0 obj
<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>
endobj
4 0 obj
<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>
endobj
5 0 obj
<< /Length 62 >>
stream
BT /F1 11 Tf 50 760 Td (The rent is 950 euros a month.) Tj ET
endstream
endobj
trailer
<< /Root 1 0 R >>
%%EOF
";

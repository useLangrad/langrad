//! Calls to the program behind the page.

use crate::words::{plain, t};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Denied,
    Offline,
    /// The page or its permission is too old
    Expired,
    Throttled,
    Failed,
}

/// Why a call did not work, in the words of the reader.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub kind: Kind,
    pub text: String,
    /// The message as the program sent it, in English
    pub cause: String,
    /// Seconds to wait before another try
    pub wait: Option<u32>,
}

impl Problem {
    pub fn new(kind: Kind, cause: &str) -> Self {
        Self {
            kind,
            text: plain(cause),
            cause: cause.into(),
            wait: None,
        }
    }

    pub fn failed(cause: &str) -> Self {
        Self::new(Kind::Failed, cause)
    }

    fn offline() -> Self {
        Self {
            text: t("Langrad is not running. Start it again in the terminal."),
            ..Self::new(Kind::Offline, "offline")
        }
    }

    /// The connection ended in the middle.
    fn broken() -> Self {
        Self {
            text: t("The connection ended before the work was done."),
            ..Self::new(Kind::Offline, "interrupted")
        }
    }

    /// From the status and the body of a refused call.
    fn from_reply(status: u16, body: &str) -> Self {
        let sent: Value = serde_json::from_str(body).unwrap_or_default();
        let cause = match &sent["error"] {
            Value::String(text) => text.clone(),
            other => other["message"].as_str().unwrap_or_default().to_string(),
        };
        let kind = match status {
            401 => Kind::Expired,
            403 if cause.starts_with("This page is from an earlier start") => Kind::Expired,
            403 => Kind::Denied,
            429 => Kind::Throttled,
            502..=504 => Kind::Offline,
            _ => Kind::Failed,
        };
        let mut problem = Self::new(kind, &cause);
        if cause.is_empty() {
            problem.text = t("The program gave no reason.");
        }
        problem.wait = sent["retry_after"].as_u64().map(|s| s.min(3600) as u32);
        problem
    }
}

const PLACE: &str = "langrad-key";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok()?
}

fn is_key(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Move the key from the address into this tab's own storage, so that it is
/// neither shown nor kept in the history. True if there was one.
pub fn take_key() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let place = window.location();
    let hash = place.hash().unwrap_or_default();
    let key = hash.trim_start_matches('#');
    if !is_key(key) {
        return false;
    }
    if let Some(s) = storage() {
        let _ = s.set_item(PLACE, key);
    }
    let path = place.pathname().unwrap_or_else(|_| "/".into());
    if let Ok(history) = window.history() {
        let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&path));
    }
    true
}

fn key() -> Option<String> {
    storage()?.get_item(PLACE).ok()?
}

/// Whether this page was opened by a Langrad on this computer.
pub fn connected() -> bool {
    key().is_some()
}

/// Sends one call and gives `on` the status and each piece of the reply.
async fn fetch(path: &str, body: &str, mut on: impl FnMut(u16, Vec<u8>)) -> Result<(), Problem> {
    let key = key().ok_or_else(|| {
        Problem::new(
            Kind::Expired,
            "This page is from an earlier start. Open the address shown in the terminal.",
        )
    })?;
    let sent = async {
        let headers = web_sys::Headers::new()?;
        headers.set("x-langrad-key", &key)?;
        let options = web_sys::RequestInit::new();
        options.set_method("POST");
        options.set_headers(&headers);
        options.set_body(&JsValue::from_str(body));
        let window = web_sys::window().ok_or(JsValue::NULL)?;
        let asked = window.fetch_with_str_and_init(&format!("/api/{path}"), &options);
        JsFuture::from(asked).await?.dyn_into::<web_sys::Response>()
    };
    let reply = sent.await.map_err(|_| Problem::offline())?;
    let status = reply.status();
    // Told once even if the reply is empty, so that a refusal is never missed.
    on(status, Vec::new());
    let Some(body) = reply.body() else {
        return Ok(());
    };
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    loop {
        let piece = JsFuture::from(reader.read())
            .await
            .map_err(|_| Problem::broken())?;
        let get = |name: &str| js_sys::Reflect::get(&piece, &name.into()).unwrap_or(JsValue::NULL);
        if get("done").is_truthy() {
            return Ok(());
        }
        on(status, js_sys::Uint8Array::new(&get("value")).to_vec());
    }
}

/// Makes the call and gives `on` the pieces of a good reply.
async fn ask(
    path: &str,
    body: &impl Serialize,
    mut on: impl FnMut(Vec<u8>),
) -> Result<(), Problem> {
    let body = serde_json::to_string(body).map_err(|e| Problem::failed(&e.to_string()))?;
    let mut refused = None::<(u16, Vec<u8>)>;
    fetch(path, &body, |status, piece| {
        if (200..300).contains(&status) {
            return on(piece);
        }
        let all = &mut refused.get_or_insert((status, Vec::new())).1;
        if all.len() < 100_000 {
            all.extend(piece);
        }
    })
    .await?;
    match refused {
        Some((status, why)) => Err(Problem::from_reply(status, &String::from_utf8_lossy(&why))),
        None => Ok(()),
    }
}

/// `POST /api/{path}` with a JSON body.
pub async fn call<T: DeserializeOwned>(path: &str, body: impl Serialize) -> Result<T, Problem> {
    let mut all = Vec::new();
    ask(path, &body, |piece| all.extend(piece)).await?;
    serde_json::from_slice(&all).map_err(|e| Problem::failed(&format!("{path}: {e}")))
}

/// Like `call`, for replies that hold nothing of interest.
pub async fn tell(path: &str, body: impl Serialize) -> Result<(), Problem> {
    call::<Value>(path, body).await.map(|_| ())
}

/// Whole lines out of pieces that end anywhere, even inside a letter.
#[derive(Default)]
struct Cutter(Vec<u8>);

impl Cutter {
    fn push(&mut self, piece: &[u8]) -> Vec<Value> {
        self.0.extend_from_slice(piece);
        let Some(end) = self.0.iter().rposition(|b| *b == b'\n') else {
            return Vec::new();
        };
        let rest = self.0.split_off(end + 1);
        let whole = std::mem::replace(&mut self.0, rest);
        whole
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect()
    }
}

/// A call that answers with one JSON object on each line. Gives `on` every
/// line and returns the last one, which must have `done`.
pub async fn stream(
    path: &str,
    body: impl Serialize,
    mut on: impl FnMut(&Value),
) -> Result<Value, Problem> {
    let mut last = Value::Null;
    let mut cutter = Cutter::default();
    ask(path, &body, |piece| {
        for line in cutter.push(&piece) {
            on(&line);
            last = line;
        }
    })
    .await?;
    if let Some(cause) = last["error"].as_str() {
        return Err(Problem::failed(cause));
    }
    if last["done"].as_bool() != Some(true) {
        return Err(Problem::broken());
    }
    Ok(last)
}

/// Ask the running work to stop. Its own stream then ends with "stopped".
pub async fn stop() {
    let _ = tell("stop", serde_json::json!({})).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_refused_call_says_what_kind_it_is() {
        let of = |status, body: &str| Problem::from_reply(status, body);
        assert_eq!(of(403, r#"{"error":"not allowed"}"#).kind, Kind::Denied);
        let old = r#"{"error":"This page is from an earlier start. Open the address shown in the terminal."}"#;
        assert_eq!(of(403, old).kind, Kind::Expired);
        assert_eq!(of(401, "").kind, Kind::Expired);
        assert_eq!(of(503, "<html>").kind, Kind::Offline);
        assert_eq!(of(400, r#"{"error":"x"}"#).text, "x");
        assert_eq!(of(400, r#"{"error":{"message":"y"}}"#).text, "y");
        assert!(!of(500, "").text.is_empty());
        let busy = of(429, r#"{"error":"slow down","retry_after":7}"#);
        assert_eq!((busy.kind, busy.wait), (Kind::Throttled, Some(7)));
    }

    #[test]
    fn only_a_key_is_taken_from_the_address() {
        assert!(is_key("0123456789abcdef0123456789abcdef"));
        for other in ["", "/chat/12", "0123", "0123456789abcdef0123456789abcdeg"] {
            assert!(!is_key(other), "{other}");
        }
    }

    #[test]
    fn lines_survive_any_cut() {
        let whole = "{\"text\":\"日本語\"}\n{\"done\":true}\n".as_bytes();
        for at in 0..whole.len() {
            let mut cutter = Cutter::default();
            let mut all = cutter.push(&whole[..at]);
            all.extend(cutter.push(&whole[at..]));
            assert_eq!(all, [json!({"text": "日本語"}), json!({"done": true})]);
        }
        assert!(Cutter::default().push(b"not json\n").is_empty());
    }
}

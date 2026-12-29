//! Client for the public API, version 1, under `/v1` of the server that sent
//! this page. `Ok(None)` means that no such server answers: the program on a
//! person's own computer has none. Only replies in the form of the API count.

use crate::{
    api::{Kind, Problem},
    words::t,
};
use js_sys::Reflect;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

pub type Reply<T> = Result<Option<T>, Problem>;

/// One page of a list; `next` asks for the following one.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct List<T> {
    pub data: Vec<T>,
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Model {
    /// Such as `creator/rust-expert`
    pub id: String,
    /// The exact version, such as `creator/rust-expert@v3`
    pub revision: String,
    pub summary: String,
    pub license: String,
    pub context: Option<u64>,
    pub price: Option<Price>,
    pub evidence: Vec<Evidence>,
    /// What it may use, such as `files`
    pub permissions: Vec<String>,
    pub available: Option<bool>,
}

impl Model {
    /// What a request names. The exact version, where there is one.
    pub fn exact(&self) -> &str {
        if self.revision.is_empty() {
            &self.id
        } else {
            &self.revision
        }
    }
}

/// Millionths of a US dollar for a million tokens
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Price {
    pub version: String,
    pub input: u64,
    pub output: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Evidence {
    /// The tests, with their version
    pub suite: String,
    pub passed: u64,
    pub total: u64,
    /// Whether someone other than its creator ran them
    #[serde(default)]
    pub independent: bool,
    #[serde(default)]
    pub at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Key {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Its last characters
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub expires: Option<i64>,
    #[serde(default)]
    pub used: Option<i64>,
}

/// The only reply that ever holds a whole key.
#[derive(Clone, PartialEq, Deserialize)]
pub struct NewKey {
    pub key: Key,
    pub secret: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Receipt {
    pub request_id: String,
    pub revision: String,
    pub price_version: String,
    pub funding: String,
    pub model_tokens: Tokens,
    pub service_units: Units,
    /// What the caller pays, in millionths of a US dollar
    pub charge: Option<u64>,
    pub state: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Units {
    pub reserved: u64,
    pub used: u64,
    pub released: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ask {
    pub model: String,
    pub messages: Vec<Message>,
    pub max_tokens: u32,
    pub stream: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

/// Never spends purchased credits. Asking for that needs its own page.
pub const FUNDING: (&str, &str) = ("X-Langrad-Funding", "included_only");

/// What came back so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub text: String,
    pub request_id: String,
    pub model: String,
    pub usage: Option<Tokens>,
    /// The end arrived, not only the connection's end
    pub whole: bool,
}

/// Characters that names of models and requests have. Anything else would
/// change the address it is put into.
pub fn plain(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/@:".contains(&b))
}

fn refused(status: u16, wait: Option<u32>, body: &str) -> Reply<()> {
    let sent: Value = serde_json::from_str(body).unwrap_or_default();
    let error = &sent["error"];
    // A refusal in the form of the API has a code.
    if error["code"].as_str().is_none() {
        return match status {
            502..=504 => Err(Problem::new(Kind::Offline, "The server is not reachable.")),
            _ => Ok(None),
        };
    }
    let kind = match status {
        401 => Kind::Expired,
        402 | 403 => Kind::Denied,
        429 => Kind::Throttled,
        503 => Kind::Offline,
        _ => Kind::Failed,
    };
    let part = |name: &str| error[name].as_str().unwrap_or_default().trim().to_string();
    let mut p = Problem::new(kind, &part("message"));
    if status == 401 {
        p.text = t("The key or the sign-in is not valid any more.");
    } else if p.cause.is_empty() {
        p.text = t("The program gave no reason.");
    }
    for more in [part("next_action"), part("request_id")] {
        if !more.is_empty() {
            p.text += "\n";
            p.text += &more;
        }
    }
    p.wait = wait.or(error["retry_after"]
        .as_u64()
        .and_then(|s| s.try_into().ok()));
    Err(p)
}

async fn send(
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Reply<web_sys::Response> {
    let sent = async {
        let all = web_sys::Headers::new()?;
        for (name, value) in headers {
            all.set(name, value)?;
        }
        let options = web_sys::RequestInit::new();
        options.set_method(method);
        if let Some(body) = body {
            all.set("Content-Type", "application/json")?;
            options.set_body(&body.into());
        }
        options.set_headers(&all);
        let window = web_sys::window().ok_or(JsValue::NULL)?;
        let asked = window.fetch_with_str_and_init(&format!("/v1/{path}"), &options);
        JsFuture::from(asked).await?.dyn_into::<web_sys::Response>()
    };
    let reply = sent
        .await
        .map_err(|_| Problem::new(Kind::Offline, "The server is not reachable."))?;
    if reply.ok() {
        return Ok(Some(reply));
    }
    let wait = header(&reply, "retry-after").parse().ok();
    let status = reply.status();
    let text = text(&reply).await.unwrap_or_default();
    refused(status, wait, &text).map(|_| None)
}

fn header(reply: &web_sys::Response, name: &str) -> String {
    reply.headers().get(name).ok().flatten().unwrap_or_default()
}

async fn text(reply: &web_sys::Response) -> Option<String> {
    JsFuture::from(reply.text().ok()?).await.ok()?.as_string()
}

async fn json<T: DeserializeOwned>(reply: &web_sys::Response, path: &str) -> Reply<T> {
    // Some servers send their first page for every unknown address.
    if !header(reply, "content-type").starts_with("application/json") {
        return Ok(None);
    }
    let text = text(reply).await.unwrap_or_default();
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| Problem::failed(&format!("{path}: {e}")))
}

async fn get<T: DeserializeOwned>(path: &str) -> Reply<T> {
    match send("GET", path, &[], None).await? {
        Some(reply) => json(&reply, path).await,
        None => Ok(None),
    }
}

/// Every model of the catalog. Ends after a few pages, whatever the server says.
pub async fn models() -> Reply<Vec<Model>> {
    let mut all = Vec::new();
    let mut path = "models".to_string();
    for _ in 0..20 {
        let Some(list) = get::<List<Model>>(&path).await? else {
            return Ok(None);
        };
        all.extend(list.data.into_iter().filter(|m| plain(m.exact())));
        match list.next.filter(|n| plain(n)) {
            Some(next) => path = format!("models?after={next}"),
            None => break,
        }
    }
    Ok(Some(all))
}

pub async fn keys() -> Reply<Vec<Key>> {
    Ok(get::<List<Key>>("keys").await?.map(|l| l.data))
}

pub async fn receipts() -> Reply<Vec<Receipt>> {
    Ok(get::<List<Receipt>>("me/receipts").await?.map(|l| l.data))
}

pub async fn receipt(request: &str) -> Reply<Receipt> {
    if !plain(request) {
        return Ok(None);
    }
    get(&format!("me/receipts/{request}")).await
}

/// One name for one wish. Sending the same wish again under the same name
/// cannot do it twice.
pub fn wish() -> String {
    let part = || (js_sys::Math::random() * f64::from(u32::MAX)) as u32;
    format!("{:08x}{:08x}{:08x}{:08x}", part(), part(), part(), part())
}

pub async fn new_key(name: &str, wish: &str) -> Reply<NewKey> {
    let body = serde_json::json!({ "name": name, "scopes": ["chat"] }).to_string();
    match send("POST", "keys", &[("Idempotency-Key", wish)], Some(&body)).await? {
        Some(reply) => json(&reply, "keys").await,
        None => Ok(None),
    }
}

pub async fn revoke(id: &str) -> Reply<()> {
    if !plain(id) {
        return Err(Problem::failed("this key has an odd name"));
    }
    Ok(send("DELETE", &format!("keys/{id}"), &[], None)
        .await?
        .map(|_| ()))
}

/// Events of a stream, out of pieces that end anywhere.
#[derive(Default)]
struct Events(Vec<u8>);

/// More than this without a line's end is not a stream of events.
const LONGEST_LINE: usize = 1 << 20;

impl Events {
    fn push(&mut self, piece: &[u8]) -> Result<Vec<String>, Problem> {
        self.0.extend_from_slice(piece);
        let Some(end) = self.0.iter().rposition(|b| *b == b'\n') else {
            return if self.0.len() > LONGEST_LINE {
                Err(Problem::failed("the reply is not a stream of events"))
            } else {
                Ok(Vec::new())
            };
        };
        let rest = self.0.split_off(end + 1);
        let whole = std::mem::replace(&mut self.0, rest);
        Ok(String::from_utf8_lossy(&whole)
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(|l| l.trim().to_string())
            .collect())
    }
}

impl Answer {
    /// Take one event, or a whole reply that was not streamed.
    fn take(&mut self, data: &str) -> Result<(), Problem> {
        if data == "[DONE]" {
            self.whole = true;
            return Ok(());
        }
        let sent: Value =
            serde_json::from_str(data).map_err(|e| Problem::failed(&format!("reply: {e}")))?;
        if let Some(why) = sent["error"]["message"].as_str() {
            return Err(Problem::failed(why));
        }
        let choice = &sent["choices"][0];
        for part in [&choice["delta"]["content"], &choice["message"]["content"]] {
            self.text += part.as_str().unwrap_or_default();
        }
        if let Some(model) = sent["model"].as_str() {
            self.model = model.into();
        }
        let count = |name: &str| sent["usage"][name].as_u64();
        if let (Some(input), Some(output)) = (count("prompt_tokens"), count("completion_tokens")) {
            self.usage = Some(Tokens { input, output });
        }
        Ok(())
    }
}

thread_local! {
    static READING: RefCell<Option<web_sys::ReadableStreamDefaultReader>> =
        const { RefCell::new(None) };
}

/// End the running answer. What it cost until then is on its receipt.
pub fn stop() {
    READING.with_borrow(|r| {
        if let Some(r) = r {
            let _ = r.cancel();
        }
    });
}

/// Ask a model. `on` gets the answer after each piece.
pub async fn chat(key: &str, wish: &str, ask: &Ask, on: impl Fn(&Answer)) -> Reply<Answer> {
    let body = serde_json::to_string(ask).map_err(|e| Problem::failed(&e.to_string()))?;
    let key = format!("Bearer {key}");
    let headers = [
        ("Authorization", key.as_str()),
        ("Idempotency-Key", wish),
        FUNDING,
    ];
    let Some(reply) = send("POST", "chat/completions", &headers, Some(&body)).await? else {
        return Ok(None);
    };
    let mut answer = Answer {
        request_id: header(&reply, "x-request-id"),
        ..Answer::default()
    };
    if !ask.stream {
        let Some(sent) = json::<Value>(&reply, "chat/completions").await? else {
            return Ok(None);
        };
        answer.take(&sent.to_string())?;
        answer.whole = true;
        on(&answer);
        return Ok(Some(answer));
    }
    if !header(&reply, "content-type").starts_with("text/event-stream") {
        return Ok(None);
    }
    let reader: web_sys::ReadableStreamDefaultReader = reply
        .body()
        .ok_or_else(|| Problem::failed("the reply is empty"))?
        .get_reader()
        .unchecked_into();
    READING.set(Some(reader.clone()));
    let done = read(&reader, &mut answer, on).await;
    READING.set(None);
    if done.is_err() {
        let _ = reader.cancel();
    }
    done.map(|()| Some(answer))
}

async fn read(
    reader: &web_sys::ReadableStreamDefaultReader,
    answer: &mut Answer,
    on: impl Fn(&Answer),
) -> Result<(), Problem> {
    let mut events = Events::default();
    while let Ok(piece) = JsFuture::from(reader.read()).await {
        let get = |name: &str| Reflect::get(&piece, &name.into()).unwrap_or(JsValue::NULL);
        if get("done").is_truthy() {
            break;
        }
        for event in events.push(&js_sys::Uint8Array::new(&get("value")).to_vec())? {
            answer.take(&event)?;
        }
        on(answer);
        if answer.whole {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_server_with_this_api_counts() {
        for (status, body) in [
            (404, ""),
            (404, "<html>"),
            (404, r#"{"error":"there is no such page"}"#),
            (405, r#"{"error":{"message":"no code"}}"#),
            (403, r#"{"error":"This page is from an earlier start."}"#),
        ] {
            assert_eq!(
                refused(status, None, body).unwrap(),
                None,
                "{status} {body}"
            );
        }
        assert_eq!(refused(502, None, "").unwrap_err().kind, Kind::Offline);
    }

    #[test]
    fn refusals_keep_their_kind_and_next_step() {
        let body = r#"{"error":{"code":"x","message":"No allowance is left.","next_action":"Wait until tomorrow.","request_id":"req_test","retry_after":9}}"#;
        for (status, kind) in [
            (400, Kind::Failed),
            (401, Kind::Expired),
            (402, Kind::Denied),
            (403, Kind::Denied),
            (404, Kind::Failed),
            (409, Kind::Failed),
            (429, Kind::Throttled),
            (503, Kind::Offline),
        ] {
            let p = refused(status, None, body).unwrap_err();
            assert_eq!((p.kind, p.wait), (kind, Some(9)));
            assert!(p.text.ends_with("Wait until tomorrow.\nreq_test"));
        }
        assert_eq!(refused(429, Some(3), body).unwrap_err().wait, Some(3));
    }

    #[test]
    fn a_stream_survives_any_cut() {
        let whole = "event: x\r\ndata: {\"model\":\"test/a@v1\",\"choices\":[{\"delta\":{\"content\":\"বাং\"}}]}\r\n\r\n: note\ndata:{\"choices\":[{\"delta\":{\"content\":\"লা\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n".as_bytes();
        for at in 0..=whole.len() {
            let (mut events, mut answer) = (Events::default(), Answer::default());
            for piece in [&whole[..at], &whole[at..]] {
                for e in events.push(piece).unwrap() {
                    answer.take(&e).unwrap();
                }
            }
            assert_eq!((answer.text.as_str(), answer.whole), ("বাংলা", true));
            assert_eq!(answer.model, "test/a@v1");
            assert_eq!(
                answer.usage,
                Some(Tokens {
                    input: 4,
                    output: 2
                })
            );
        }
    }

    #[test]
    fn hostile_streams_end_with_a_problem() {
        let mut events = Events::default();
        assert!(events.push(&vec![b'x'; LONGEST_LINE + 1]).is_err());
        let mut answer = Answer::default();
        assert!(answer.take("not json").is_err());
        let p = answer
            .take(r#"{"error":{"code":"x","message":"it broke"}}"#)
            .unwrap_err();
        assert_eq!(p.cause, "it broke");
        for odd in [
            "{}",
            "[]",
            "5",
            r#"{"choices":{"0":5}}"#,
            r#"{"usage":{"prompt_tokens":-1}}"#,
        ] {
            answer.take(odd).unwrap();
        }
        assert_eq!(answer, Answer::default());
    }

    #[test]
    fn replies_are_read_with_what_they_leave_out() {
        let list: List<Model> =
            serde_json::from_str(r#"{"object":"list","data":[{"id":"test/a","object":"model"}]}"#)
                .unwrap();
        assert_eq!(list.data[0].exact(), "test/a");
        assert!(list.data[0].evidence.is_empty() && list.data[0].price.is_none());
        let r: Receipt = serde_json::from_str(
            r#"{"request_id":"req_test","revision":"test/a@v3","funding":"included","model_tokens":{"input":40,"output":160},"service_units":{"reserved":1200,"used":900,"released":300},"charge":0,"state":"settled","later":true}"#,
        )
        .unwrap();
        assert_eq!((r.service_units.used, r.charge), (900, Some(0)));
        for bad in ["", "../me", "a b", "a?b", "a#b", "a%2f", "a\n"] {
            assert!(!plain(bad), "{bad:?}");
        }
        assert!(plain("test/rust-expert@v3"));
    }
}

//! The browser's end of the way to the user's own computer: through a relay
//! that only passes sealed frames on. Pairing and sealing are in the crate
//! `sync`; this file carries the frames and keeps what was paired.
//!
//! Inside the sealed channel the browser asks `{"id": 1, "name": "chats",
//! "body": {..}}`, with the names and bodies of the calls that the page on the
//! computer uses. The computer answers with one or more `{"id": 1, "status":
//! 200, "piece": "..", "done": true}`; `done` is only in the last one. The
//! pieces together are the text of the answer.

use crate::api::{Kind, Problem};
use crate::words::t;
use js_sys::{Object, Promise, Reflect, Uint8Array};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    future::poll_fn,
    rc::Rc,
    task::{Poll, Waker},
};
use sync::{LinkClient, LinkStep, PairClient, PairStep, Paired, Refusal, Scope};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{IdbDatabase, IdbRequest, IdbTransactionMode, WebSocket};

/// How long the other side may take for one step.
const PATIENCE: i32 = 20_000;
const DAY: i64 = 24 * 3600;

/// Why there is no connection. The kinds differ in what helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// The code is wrong, used or older than five minutes
    Code,
    /// The user said no at the computer
    Refused,
    /// The user took the access away
    Revoked,
    /// Not used for so long that the computer forgot this browser
    Expired,
    /// The relay works, but the computer is off or asleep
    ComputerOff,
    /// No way to the relay, or no internet at all
    Relay,
    /// The relay does not accept this web page
    Origin,
    Throttled,
    /// A frame was not what it must be: a fault, or somebody in the middle
    Broken,
    /// The connection ended without a reason
    Lost,
    /// Not a problem: a session is replaced before it runs out
    Renew,
}

impl Trouble {
    /// From the number with which the relay ends a connection.
    fn of(code: u16) -> Self {
        match code {
            4001 => Self::Code,
            4002 => Self::ComputerOff,
            4007 => Self::Throttled,
            4009 => Self::Origin,
            4006 | 4008 => Self::Broken,
            1001 => Self::Relay,
            _ => Self::Lost,
        }
    }

    /// Whether trying again by itself can help.
    pub fn passes(self) -> bool {
        matches!(
            self,
            Self::ComputerOff | Self::Relay | Self::Throttled | Self::Lost | Self::Renew
        )
    }
}

/// The computer says only that the access ended. A browser that was away for
/// longer than the access lasts was forgotten; any other was removed.
fn ended(seen: i64, now: i64) -> Trouble {
    if now - seen >= 30 * DAY {
        Trouble::Expired
    } else {
        Trouble::Revoked
    }
}

/// The same reasons as the relay gives them to a request without a WebSocket.
fn code_of(name: &str) -> u16 {
    match name {
        "stopping" => 1001,
        "left" => 1000,
        "no_room" => 4001,
        "away" => 4002,
        "removed" => 4003,
        "too_slow" => 4004,
        "wrong_message" => 4006,
        "too_many" => 4007,
        "too_large" => 4008,
        "origin" => 4009,
        _ => 4010,
    }
}

/// Address of a relay as typed or built in, without a path. Only encrypted
/// ones, except on this device itself.
pub fn relay_address(text: &str) -> Option<String> {
    let text = text.trim();
    let (kind, host) = text.split_once("://").unwrap_or(("https", text));
    let host = host.strip_suffix('/').unwrap_or(host);
    let (name, port) = host.split_once(':').unwrap_or((host, "443"));
    let own = matches!(name, "localhost" | "127.0.0.1");
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-');
    let good = !name.is_empty() && name.bytes().all(plain) && port.parse::<u16>().is_ok();
    (good && (kind == "https" || kind == "http" && own)).then(|| format!("{kind}://{host}"))
}

/// The relay this page was built for, if there is one.
pub fn built_in_relay() -> Option<String> {
    let page = web_sys::window()?.document()?;
    let tag = page
        .query_selector("meta[name=langrad-relay]")
        .ok()
        .flatten()?;
    relay_address(&tag.get_attribute("content")?)
}

pub fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

// ---- waiting

pub async fn sleep(ms: i32) {
    let promise = Promise::new(&mut |done, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms);
        }
    });
    let _ = JsFuture::from(promise).await;
}

struct Line<T> {
    all: VecDeque<T>,
    waiting: Option<Waker>,
    closed: bool,
}

/// Hands things from one task to another.
struct Queue<T>(Rc<RefCell<Line<T>>>);

impl<T> Clone for Queue<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Queue<T> {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(Line {
            all: VecDeque::new(),
            waiting: None,
            closed: false,
        })))
    }

    fn change(&self, act: impl FnOnce(&mut Line<T>)) {
        let waiting = {
            let mut line = self.0.borrow_mut();
            act(&mut line);
            line.waiting.take()
        };
        if let Some(w) = waiting {
            w.wake();
        }
    }

    fn push(&self, thing: T) {
        self.change(|line| {
            if !line.closed {
                line.all.push_back(thing);
            }
        });
    }

    fn close(&self) {
        self.change(|line| line.closed = true);
    }

    fn closed(&self) -> bool {
        self.0.borrow().closed
    }

    /// The next thing; nothing once it is closed and empty.
    async fn next(&self) -> Option<T> {
        poll_fn(|cx| {
            let mut line = self.0.borrow_mut();
            match line.all.pop_front() {
                Some(thing) => Poll::Ready(Some(thing)),
                None if line.closed => Poll::Ready(None),
                None => {
                    line.waiting = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        })
        .await
    }
}

// ---- frames through the relay

enum Event {
    Ready,
    Frame(Vec<u8>),
    End(Trouble),
    /// A time that was set has come
    Alarm(u32),
}

/// One connection to the relay.
struct Wire {
    events: Queue<Event>,
    out: Queue<Vec<u8>>,
    socket: Option<WebSocket>,
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.events.close();
        self.out.close();
        if let Some(s) = &self.socket {
            s.set_onmessage(None);
            s.set_onclose(None);
            s.set_onopen(None);
            let _ = s.close();
        }
    }
}

impl Wire {
    /// Connect with a WebSocket, or with plain requests where a network blocks
    /// those. `hello` says where to.
    async fn open(relay: &str, hello: &Value) -> Result<Self, Trouble> {
        let wire = match Self::socket(relay, hello).await {
            Err(Trouble::Relay) => Self::requests(relay, hello).await?,
            other => other?,
        };
        wire.alarm(PATIENCE, 0);
        loop {
            match wire.events.next().await {
                Some(Event::Ready) => return Ok(wire),
                Some(Event::End(why)) => return Err(why),
                Some(Event::Alarm(0)) | None => return Err(Trouble::Relay),
                Some(_) => {}
            }
        }
    }

    async fn socket(relay: &str, hello: &Value) -> Result<Self, Trouble> {
        let place = format!("ws{}/v1/connect", relay.trim_start_matches("http"));
        let socket = WebSocket::new(&place).map_err(|_| Trouble::Relay)?;
        socket.set_binary_type(web_sys::BinaryType::Arraybuffer);
        let events = Queue::new();
        let opened = Queue::<bool>::new();

        let (to, first) = (opened.clone(), hello.to_string());
        let own = socket.clone();
        let on_open = Closure::<dyn FnMut()>::new(move || {
            to.push(own.send_with_str(&first).is_ok());
        });
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));

        let to = events.clone();
        let on_message = Closure::<dyn FnMut(_)>::new(move |e: web_sys::MessageEvent| {
            let data = e.data();
            to.push(match data.as_string() {
                Some(text) if is_ready(&text) => Event::Ready,
                Some(_) => return,
                None => Event::Frame(Uint8Array::new(&data).to_vec()),
            });
        });
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

        let (to, not_opened) = (events.clone(), opened.clone());
        let on_close = Closure::<dyn FnMut(_)>::new(move |e: web_sys::CloseEvent| {
            not_opened.push(false);
            to.push(Event::End(Trouble::of(e.code())));
        });
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        // The page keeps a connection for hours, and only a few of them.
        on_open.forget();
        on_message.forget();
        on_close.forget();
        let wire = Self {
            events,
            out: Queue::new(),
            socket: Some(socket),
        };
        let late = opened.clone();
        spawn_local(async move {
            sleep(PATIENCE).await;
            late.push(false);
        });
        match opened.next().await {
            Some(true) => Ok(wire),
            _ => Err(Trouble::Relay),
        }
    }

    async fn requests(relay: &str, hello: &Value) -> Result<Self, Trouble> {
        let body = JsValue::from_str(&hello.to_string());
        let reply = post(relay, "open", None, &body).await?;
        let session = reply["session"].as_str().ok_or(Trouble::Relay)?;
        let session: Rc<str> = session.into();
        let (events, out) = (Queue::new(), Queue::<Vec<u8>>::new());

        let (to, from) = (events.clone(), out.clone());
        let (place, name) = (relay.to_string(), session.clone());
        spawn_local(async move {
            let mut number = 0u64;
            while let Some(frame) = from.next().await {
                number += 1;
                let body = JsValue::from(Uint8Array::from(frame.as_slice()));
                if let Err(why) = insist(&place, "send", (&name, number), &body, &from).await {
                    to.push(Event::End(why));
                    return;
                }
            }
            let _ = post(&place, "close", Some((&name, number)), &JsValue::NULL).await;
        });

        let (to, open) = (events.clone(), out.clone());
        let place = relay.to_string();
        spawn_local(async move {
            let mut last = 0u64;
            while !open.closed() {
                let nothing = JsValue::NULL;
                let got = insist(&place, "receive", (&session, last), &nothing, &open);
                let reply = match got.await {
                    Ok(r) => r,
                    Err(why) => {
                        to.push(Event::End(why));
                        return;
                    }
                };
                for m in reply["messages"].as_array().into_iter().flatten() {
                    // Those that were handed out twice are skipped.
                    let number = m["number"].as_u64().unwrap_or_default();
                    if number <= last {
                        continue;
                    }
                    last = number;
                    match (m["text"].as_str(), m["sealed"].as_str()) {
                        (Some(text), _) if is_ready(text) => to.push(Event::Ready),
                        (_, Some(sealed)) => match from_base64(sealed) {
                            Some(frame) => to.push(Event::Frame(frame)),
                            None => to.push(Event::End(Trouble::Broken)),
                        },
                        _ => {}
                    }
                }
            }
        });
        Ok(Self {
            events,
            out,
            socket: None,
        })
    }

    fn send(&self, frame: Vec<u8>) {
        match &self.socket {
            Some(s) => {
                // A closed one also gives an event with the reason.
                let _ = s.send_with_u8_array(&frame);
            }
            None => self.out.push(frame),
        }
    }

    fn alarm(&self, ms: i32, name: u32) {
        let to = self.events.clone();
        spawn_local(async move {
            sleep(ms).await;
            to.push(Event::Alarm(name));
        });
    }
}

fn is_ready(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|v| v["ready"] == json!(true))
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
    let raw = web_sys::window()?.atob(text).ok()?;
    raw.chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect()
}

/// One request to the relay. `Err(Relay)` if there was no answer at all.
async fn post(
    relay: &str,
    path: &str,
    session: Option<(&str, u64)>,
    body: &JsValue,
) -> Result<Value, Trouble> {
    let sent = async {
        let headers = web_sys::Headers::new()?;
        if let Some((name, number)) = session {
            headers.set("x-langrad-session", name)?;
            headers.set("x-langrad-number", &number.to_string())?;
        }
        let options = web_sys::RequestInit::new();
        options.set_method("POST");
        options.set_headers(&headers);
        if !body.is_null() {
            options.set_body(body);
        }
        let window = web_sys::window().ok_or(JsValue::NULL)?;
        let asked = window.fetch_with_str_and_init(&format!("{relay}/v1/{path}"), &options);
        let reply: web_sys::Response = JsFuture::from(asked).await?.dyn_into()?;
        let text = JsFuture::from(reply.text()?).await?;
        Ok::<_, JsValue>((reply.ok(), text.as_string().unwrap_or_default()))
    };
    let (ok, text) = sent.await.map_err(|_| Trouble::Relay)?;
    let reply: Value = serde_json::from_str(&text).unwrap_or_default();
    match reply["error"].as_str() {
        Some(name) => Err(Trouble::of(code_of(name))),
        None if ok => Ok(reply),
        None => Err(Trouble::Relay),
    }
}

/// Like `post`, but a lost answer is asked for again. The number keeps a
/// message from arriving twice.
async fn insist<T>(
    relay: &str,
    path: &str,
    session: (&str, u64),
    body: &JsValue,
    open: &Queue<T>,
) -> Result<Value, Trouble> {
    let mut wait = 1000;
    loop {
        match post(relay, path, Some(session), body).await {
            Err(Trouble::Relay | Trouble::Throttled) if wait < 20_000 && !open.closed() => {
                sleep(wait).await;
                wait *= 2;
            }
            other => return other,
        }
    }
}

// ---- what is kept in this browser

/// Everything needed to connect again.
#[derive(Clone, Serialize, Deserialize)]
pub struct Kept {
    paired: Paired,
    pub relay: String,
    /// What the user calls the computer
    pub computer: String,
    /// Last connection, in seconds since 1970
    seen: i64,
}

const STORE: &str = "access";

async fn wait_for(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let promise = Promise::new(&mut |done, failed| {
        let own = request.clone();
        let good = Closure::once_into_js(move || {
            let _ = done.call1(&JsValue::NULL, &own.result().unwrap_or(JsValue::NULL));
        });
        request.set_onsuccess(Some(good.unchecked_ref()));
        request.set_onerror(Some(&failed));
    });
    JsFuture::from(promise).await
}

async fn database() -> Result<IdbDatabase, JsValue> {
    let factory = web_sys::window()
        .and_then(|w| w.indexed_db().ok().flatten())
        .ok_or(JsValue::NULL)?;
    let request = factory.open_with_u32("langrad-remote", 1)?;
    let own = request.clone();
    let create = Closure::once_into_js(move || {
        if let Ok(db) = own.result().and_then(|r| r.dyn_into::<IdbDatabase>()) {
            let _ = db.create_object_store(STORE);
        }
    });
    request.set_onupgradeneeded(Some(create.unchecked_ref()));
    wait_for(&request).await?.dyn_into()
}

fn object(all: &[(&str, JsValue)]) -> Object {
    let o = Object::new();
    for (name, value) in all {
        let _ = Reflect::set(&o, &(*name).into(), value);
    }
    o
}

fn aes(iv: &Uint8Array) -> Object {
    object(&[("name", "AES-GCM".into()), ("iv", iv.clone().into())])
}

/// Saved encrypted with a key that the browser itself never gives out, not
/// even to this page. Copied files of the browser alone do not open it.
async fn keep(kept: &Kept) -> Result<(), JsValue> {
    let crypto = web_sys::window().ok_or(JsValue::NULL)?.crypto()?;
    let subtle = crypto.subtle();
    let usages = js_sys::Array::of2(&"encrypt".into(), &"decrypt".into());
    let kind = object(&[("name", "AES-GCM".into()), ("length", 256.into())]);
    let key = subtle.generate_key_with_object(&kind, false, &usages)?;
    let key: web_sys::CryptoKey = JsFuture::from(key).await?.dyn_into()?;
    let mut iv = [0u8; 12];
    crypto.get_random_values_with_u8_array(&mut iv)?;
    let iv = Uint8Array::from(iv.as_slice());
    let text = serde_json::to_vec(kept).map_err(|_| JsValue::NULL)?;
    let text = Uint8Array::from(text.as_slice());
    let sealed = subtle.encrypt_with_object_and_buffer_source(&aes(&iv), &key, &text)?;
    let sealed = JsFuture::from(sealed).await?;
    let entry = object(&[("key", key.into()), ("iv", iv.into()), ("sealed", sealed)]);
    let db = database().await?;
    let store = db
        .transaction_with_str_and_mode(STORE, IdbTransactionMode::Readwrite)?
        .object_store(STORE)?;
    wait_for(&store.put_with_key(&entry, &"computer".into())?).await?;
    db.close();
    Ok(())
}

async fn read_kept() -> Result<Kept, JsValue> {
    let db = database().await?;
    let store = db.transaction_with_str(STORE)?.object_store(STORE)?;
    let entry = wait_for(&store.get(&"computer".into())?).await?;
    db.close();
    let part = |name: &str| Reflect::get(&entry, &name.into());
    let key: web_sys::CryptoKey = part("key")?.dyn_into()?;
    let (iv, sealed) = (
        part("iv")?.dyn_into()?,
        part("sealed")?.dyn_into::<Object>()?,
    );
    let subtle = web_sys::window().ok_or(JsValue::NULL)?.crypto()?.subtle();
    let text = subtle.decrypt_with_object_and_buffer_source(&aes(&iv), &key, &sealed)?;
    let text = Uint8Array::new(&JsFuture::from(text).await?).to_vec();
    serde_json::from_slice(&text).map_err(|_| JsValue::NULL)
}

/// What an earlier visit paired, if this browser kept it.
pub async fn kept() -> Option<Kept> {
    read_kept().await.ok()
}

/// Forget the computer. Its list still has this browser until it is removed
/// there, but the key is gone.
pub async fn forget() {
    leave();
    let erase = async {
        let db = database().await?;
        let store = db
            .transaction_with_str_and_mode(STORE, IdbTransactionMode::Readwrite)?
            .object_store(STORE)?;
        wait_for(&store.clear()?).await?;
        db.close();
        Ok::<_, JsValue>(())
    };
    let _ = erase.await;
}

// ---- pairing and sessions

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Loading,
    /// Nothing is paired. With the reason, if there was a try or an access.
    Start(Option<Trouble>),
    Connecting,
    /// Both screens show this number while the user decides at the computer
    Compare(String),
    Open {
        work: bool,
        /// False if the browser could not save the access
        kept: bool,
    },
    /// Tries again by itself at this time
    Waiting(Trouble, i64),
}

thread_local! {
    /// Counts what the user started, so that an older try ends by itself
    static ROUND: Cell<u32> = const { Cell::new(0) };
    static LINK: RefCell<Option<Rc<Link>>> = const { RefCell::new(None) };
    static HURRY: Cell<bool> = const { Cell::new(false) };
    static CANCEL: RefCell<Option<Queue<Event>>> = const { RefCell::new(None) };
}

fn begin() -> u32 {
    leave();
    ROUND.get()
}

/// End the connection and any try, for example when the page is left.
pub fn leave() {
    ROUND.set(ROUND.get().wrapping_add(1));
    if let Some(link) = LINK.take() {
        link.end();
    }
    if let Some(events) = CANCEL.take() {
        events.push(Event::End(Trouble::Renew));
    }
}

/// Try now instead of at the set time.
pub fn hurry() {
    HURRY.set(true);
}

/// Pair with a code and stay connected. `show` gets every state.
pub fn pair(
    relay: String,
    code: String,
    name: String,
    computer: String,
    show: impl Fn(State) + 'static,
) {
    let mine = begin();
    spawn_local(async move {
        show(State::Connecting);
        let done = ask_access(&relay, &code, &name, |number| {
            if ROUND.get() == mine {
                show(State::Compare(number));
            }
        });
        let done = done.await;
        if ROUND.get() != mine {
            return;
        }
        CANCEL.take();
        match done {
            Err(why) => show(State::Start(Some(why))),
            Ok(paired) => {
                let kept = Kept {
                    paired,
                    relay,
                    computer,
                    seen: now(),
                };
                stay(kept, mine, show).await;
            }
        }
    });
}

async fn ask_access(
    relay: &str,
    code: &str,
    name: &str,
    compare: impl Fn(String),
) -> Result<Paired, Trouble> {
    let room = sync::room(code).map_err(|_| Trouble::Code)?;
    let wire = Wire::open(relay, &json!({"room": room})).await?;
    let (mut client, first) = PairClient::start(code, name).map_err(|_| Trouble::Code)?;
    CANCEL.set(Some(wire.events.clone()));
    wire.send(first);
    wire.alarm(PATIENCE, 1);
    let mut asked = false;
    loop {
        let frame = match wire.events.next().await {
            Some(Event::Frame(f)) => f,
            Some(Event::End(why)) => {
                // Tell the computer, so that it stops asking its user.
                if why == Trouble::Renew
                    && let Ok(last) = client.cancel()
                {
                    wire.send(last);
                    sleep(300).await;
                }
                return Err(why);
            }
            Some(Event::Alarm(1)) if !asked => return Err(Trouble::ComputerOff),
            Some(_) => continue,
            None => return Err(Trouble::Lost),
        };
        match client.receive(&frame).map_err(|_| Trouble::Broken)? {
            PairStep::Send(f) => wire.send(f),
            PairStep::Compare(number) => {
                asked = true;
                compare(number);
            }
            PairStep::Paired(p) => return Ok(p),
            PairStep::Refused(why) => return Err(refusal(why, now())),
        }
    }
}

fn refusal(why: Refusal, seen: i64) -> Trouble {
    match why {
        Refusal::WrongCode => Trouble::Code,
        Refusal::Refused => Trouble::Refused,
        Refusal::Ended => ended(seen, now()),
        Refusal::Closed => Trouble::Lost,
    }
}

/// Connect to a computer that was paired before, and stay connected.
pub fn connect(kept: Kept, show: impl Fn(State) + 'static) {
    let mine = begin();
    spawn_local(stay(kept, mine, show));
}

/// Seconds until the next try, after this many in a row did not work.
fn pause(tries: u32) -> i64 {
    2i64.pow(tries.clamp(1, 6)).min(60)
}

async fn stay(mut known: Kept, mine: u32, show: impl Fn(State)) {
    let current = || ROUND.get() == mine;
    let mut tries = 0;
    loop {
        show(State::Connecting);
        let why = match Link::open(&known).await {
            Err(why) => why,
            Ok((link, scope, expires)) => {
                if !current() {
                    link.end();
                    return;
                }
                tries = 0;
                known.seen = now();
                let kept = keep(&known).await.is_ok();
                if !current() {
                    link.end();
                    return;
                }
                LINK.set(Some(link.clone()));
                show(State::Open {
                    work: scope == Scope::Work,
                    kept,
                });
                let why = link.run(expires, known.seen).await;
                link.end();
                why
            }
        };
        if !current() {
            return;
        }
        LINK.take();
        if why == Trouble::Renew {
            continue;
        }
        if !why.passes() {
            // Only the computer itself, inside the sealed channel, can end the
            // access. A relay that lies must not make this browser forget it.
            if matches!(why, Trouble::Revoked | Trouble::Expired) {
                forget().await;
            }
            show(State::Start(Some(why)));
            return;
        }
        tries += 1;
        let until = now() + pause(tries);
        show(State::Waiting(why, until));
        HURRY.set(false);
        while now() < until && !HURRY.get() {
            sleep(500).await;
            if !current() {
                return;
            }
        }
    }
}

/// A part of an answer
#[derive(Debug, PartialEq, Deserialize)]
struct Piece {
    id: u64,
    status: u16,
    #[serde(rename = "piece")]
    text: String,
    #[serde(default)]
    done: bool,
}

/// A longer answer is not from a computer that means well.
const MOST_ANSWER: usize = 32 * 1024 * 1024;

/// A session with the computer.
struct Link {
    wire: Wire,
    client: RefCell<LinkClient>,
    asked: RefCell<HashMap<u64, Queue<Piece>>>,
    next: Cell<u64>,
}

impl Link {
    async fn open(known: &Kept) -> Result<(Rc<Self>, Scope, i64), Trouble> {
        let place = json!({"address": known.paired.address});
        let wire = Wire::open(&known.relay, &place).await?;
        let (mut client, first) = LinkClient::start(&known.paired).map_err(|_| Trouble::Broken)?;
        wire.send(first);
        wire.alarm(PATIENCE, 1);
        loop {
            let frame = match wire.events.next().await {
                Some(Event::Frame(f)) => f,
                Some(Event::End(why)) => return Err(why),
                Some(Event::Alarm(1)) => return Err(Trouble::ComputerOff),
                Some(_) => continue,
                None => return Err(Trouble::Lost),
            };
            match client.receive(&frame).map_err(|_| Trouble::Broken)? {
                LinkStep::Send(f) => wire.send(f),
                LinkStep::Ready { scope, expires } => {
                    let link = Self {
                        wire,
                        client: RefCell::new(client),
                        asked: RefCell::default(),
                        next: Cell::new(1),
                    };
                    return Ok((Rc::new(link), scope, expires));
                }
                LinkStep::Closed(why) => return Err(refusal(why, known.seen)),
                _ => {}
            }
        }
    }

    /// Hand out what comes in, until the session ends.
    async fn run(&self, expires: i64, seen: i64) -> Trouble {
        // The clocks of two devices can differ, so never trust a strange time.
        let left = (expires - now()).clamp(600, 12 * 3600) - 300;
        self.wire.alarm((left * 1000) as i32, 2);
        loop {
            let frame = match self.wire.events.next().await {
                Some(Event::Frame(f)) => f,
                Some(Event::End(why)) => return why,
                Some(Event::Alarm(2)) => {
                    if self.asked.borrow().is_empty() {
                        return Trouble::Renew;
                    }
                    self.wire.alarm(20_000, 2);
                    continue;
                }
                Some(_) => continue,
                None => return Trouble::Lost,
            };
            let step = self.client.borrow_mut().receive(&frame);
            match step {
                Err(_) => return Trouble::Broken,
                Ok(LinkStep::Closed(why)) => return refusal(why, seen),
                Ok(LinkStep::Message(m)) => {
                    if let Ok(piece) = serde_json::from_slice(&m) {
                        self.hand_out(piece);
                    }
                }
                Ok(_) => {}
            }
        }
    }

    fn hand_out(&self, piece: Piece) {
        let to = if piece.done {
            self.asked.borrow_mut().remove(&piece.id)
        } else {
            self.asked.borrow().get(&piece.id).cloned()
        };
        if let Some(to) = to {
            to.push(piece);
        }
    }

    /// Whoever still waits for an answer gets none.
    fn end(&self) {
        if let Ok(last) = self.client.borrow_mut().close() {
            self.wire.send(last);
        }
        for (_, waiting) in self.asked.borrow_mut().drain() {
            waiting.close();
        }
        self.wire.events.push(Event::End(Trouble::Lost));
        self.wire.out.close();
    }
}

/// Why the computer refused, from the status and the text of its answer
fn refused(status: u16, text: &str) -> Problem {
    let sent: Value = serde_json::from_str(text).unwrap_or_default();
    let kind = match status {
        403 => Kind::Denied,
        429 => Kind::Throttled,
        502..=504 => Kind::Offline,
        _ => Kind::Failed,
    };
    match sent["error"].as_str() {
        Some(cause) => Problem::new(kind, cause),
        None => Problem {
            text: t("The program gave no reason."),
            ..Problem::new(kind, "no reason")
        },
    }
}

fn lost() -> Problem {
    Problem {
        text: t(
            "The connection to your computer ended. Work that was started goes on there; look under State.",
        ),
        ..Problem::new(Kind::Offline, "interrupted")
    }
}

/// Ask the computer, and give `on` each part of a good answer.
async fn ask(name: &str, body: Value, mut on: impl FnMut(&str)) -> Result<(), Problem> {
    let link = LINK.with_borrow(Clone::clone).ok_or_else(lost)?;
    let id = link.next.get();
    link.next.set(id + 1);
    let question = json!({"id": id, "name": name, "body": body}).to_string();
    let frames = link.client.borrow_mut().send(question.as_bytes());
    let frames = frames.map_err(|e| Problem::failed(&format!("{e:#}")))?;
    let answers = Queue::new();
    link.asked.borrow_mut().insert(id, answers.clone());
    for f in frames {
        link.wire.send(f);
    }
    let mut why = String::new();
    loop {
        let piece = answers.next().await.ok_or_else(lost)?;
        let good = piece.status == 200;
        if good {
            on(&piece.text);
        } else if why.len() < 100_000 {
            why += &piece.text;
        }
        if piece.done {
            return if good {
                Ok(())
            } else {
                Err(refused(piece.status, &why))
            };
        }
    }
}

/// Whole lines out of parts that end anywhere
#[derive(Default)]
struct Cutter(String);

impl Cutter {
    fn push(&mut self, part: &str) -> Vec<Value> {
        self.0 += part;
        let Some(end) = self.0.rfind('\n') else {
            return Vec::new();
        };
        let rest = self.0.split_off(end + 1);
        let whole = std::mem::replace(&mut self.0, rest);
        whole
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
}

/// The end of an answer in lines, if it is a good one
fn finished(last: Value) -> Result<Value, Problem> {
    if let Some(cause) = last["error"].as_str() {
        return Err(Problem::failed(cause));
    }
    if last["done"] != json!(true) {
        return Err(lost());
    }
    Ok(last)
}

/// Ask the computer for something that answers in lines, like `api::stream`.
pub async fn stream(name: &str, body: Value, mut on: impl FnMut(&Value)) -> Result<Value, Problem> {
    let (mut cutter, mut last) = (Cutter::default(), Value::Null);
    ask(name, body, |part| {
        for line in cutter.push(part) {
            on(&line);
            last = line;
        }
    })
    .await?;
    finished(last)
}

/// Ask the computer, like `api::call`.
pub async fn call<T: DeserializeOwned>(name: &str, body: Value) -> Result<T, Problem> {
    let mut all = String::new();
    let mut long = false;
    ask(name, body, |part| {
        long |= all.len() + part.len() > MOST_ANSWER;
        if !long {
            all += part;
        }
    })
    .await?;
    if long {
        return Err(Problem::failed(
            "this is too large to show; open it on the computer",
        ));
    }
    serde_json::from_str(&all).map_err(|e| Problem::failed(&format!("{name}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_encrypted_relay_is_used() {
        let of = |t: &str| relay_address(t);
        assert_eq!(
            of(" https://r.example/ ").as_deref(),
            Some("https://r.example")
        );
        assert_eq!(
            of("r.example:444").as_deref(),
            Some("https://r.example:444")
        );
        assert_eq!(
            of("http://127.0.0.1:4720").as_deref(),
            Some("http://127.0.0.1:4720")
        );
        for bad in [
            "",
            "https://",
            "http://r.example",
            "ws://r.example",
            "javascript://x",
            "https://a@b",
            "https://r.example/path",
            "https://r example",
            "http://127.0.0.1.evil.example",
            "http://localhost:1@evil.example",
            "https://:80",
            "https://r.example:x",
            "https://a:1:2",
        ] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_relay_cannot_say_that_the_access_ended() {
        for code in 0..=u16::MAX {
            let why = Trouble::of(code);
            assert!(!matches!(
                why,
                Trouble::Revoked | Trouble::Expired | Trouble::Refused
            ));
        }
        assert!(Trouble::of(4002).passes() && Trouble::of(1006).passes());
        assert!(!Trouble::of(4001).passes() && !Trouble::of(4009).passes());
    }

    #[test]
    fn both_ways_to_the_relay_give_the_same_reasons() {
        for (name, why) in [
            ("no_room", Trouble::Code),
            ("away", Trouble::ComputerOff),
            ("too_many", Trouble::Throttled),
            ("origin", Trouble::Origin),
            ("stopping", Trouble::Relay),
            ("anything else", Trouble::Lost),
        ] {
            assert_eq!(Trouble::of(code_of(name)), why, "{name}");
        }
    }

    #[test]
    fn removed_and_forgotten_are_told_apart() {
        let now = 1_800_000_000;
        assert_eq!(ended(now - 60, now), Trouble::Revoked);
        assert_eq!(ended(now - 29 * DAY, now), Trouble::Revoked);
        assert_eq!(ended(now - 30 * DAY, now), Trouble::Expired);
    }

    #[test]
    fn tries_get_rarer_but_never_stop() {
        let all: Vec<_> = (1..9).map(pause).collect();
        assert_eq!(all, [2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(pause(u32::MAX), 60);
    }

    #[test]
    fn answers_are_read_and_nonsense_is_not() {
        let of = |t: &str| serde_json::from_str::<Piece>(t);
        let sent = r#"{"id":1,"on":"your computer","status":200,"piece":"a","job":3}"#;
        let piece = of(sent).unwrap();
        assert_eq!((piece.id, piece.text.as_str(), piece.done), (1, "a", false));
        assert!(
            of(r#"{"id":1,"status":200,"piece":"","done":true}"#)
                .unwrap()
                .done
        );
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"id":1}"#,
            r#"{"id":-1,"status":200,"piece":""}"#,
            r#"{"id":1,"status":99999,"piece":""}"#,
            r#"{"id":1,"status":200,"piece":{}}"#,
        ] {
            assert!(of(bad).is_err(), "{bad}");
        }
        assert!(is_ready(r#"{"ready":true}"#) && !is_ready(r#"{"ready":"x"}"#) && !is_ready("x"));
    }

    #[test]
    fn a_refusal_says_what_kind_it_is() {
        for (status, kind) in [
            (403, Kind::Denied),
            (429, Kind::Throttled),
            (502, Kind::Offline),
            (400, Kind::Failed),
        ] {
            let p = refused(status, r#"{"error":"no"}"#);
            assert_eq!((p.kind, p.cause.as_str()), (kind, "no"));
        }
        assert!(!refused(500, "<html>").text.is_empty());
    }

    #[test]
    fn an_answer_in_lines_must_have_its_end() {
        let whole = "{\"text\":\"বাংলা\"}\n{\"done\":true}\n";
        for at in (0..=whole.len()).filter(|n| whole.is_char_boundary(*n)) {
            let mut cutter = Cutter::default();
            let mut all = cutter.push(&whole[..at]);
            all.extend(cutter.push(&whole[at..]));
            assert_eq!(all, [json!({"text": "বাংলা"}), json!({"done": true})]);
        }
        assert!(finished(json!({"done": true, "chat": 1})).is_ok());
        assert_eq!(
            finished(json!({"error": "stopped"})).unwrap_err().cause,
            "stopped"
        );
        assert_eq!(
            finished(json!({"text": "a"})).unwrap_err().kind,
            Kind::Offline
        );
        assert_eq!(finished(Value::Null).unwrap_err().kind, Kind::Offline);
    }

    #[test]
    fn a_queue_keeps_the_order_and_ends() {
        use std::{future::Future, pin::pin, task::Context};
        let q = Queue::new();
        let mut cx = Context::from_waker(Waker::noop());
        let mut next = |q: &Queue<u8>| pin!(q.next()).poll(&mut cx);
        assert!(next(&q).is_pending());
        q.push(1);
        q.push(2);
        q.close();
        q.push(3);
        assert_eq!(next(&q), Poll::Ready(Some(1)));
        assert_eq!(next(&q), Poll::Ready(Some(2)));
        assert_eq!(next(&q), Poll::Ready(None));
    }
}

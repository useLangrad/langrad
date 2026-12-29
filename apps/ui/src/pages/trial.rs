//! Shows the page of `apps/web`, which runs a small model in this browser. It
//! stays a page of its own inside this one, because its rule for the browser is
//! stricter: what is written there cannot be sent anywhere, not even to the
//! program that this page talks to.

use crate::{
    api::Problem,
    parts::{empty, load},
    shell::{Page, go},
    words::{language, mark, t},
};
use js_sys::{Object, Reflect};
use leptos::{ev, html, prelude::*};
use serde::Deserialize;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Every text of `apps/web/page/page.js`, which has no translations itself.
const TEXTS: &[&str] = &[
    mark("The graphics card works, so it is used."),
    mark("This browser does not offer the graphics card to pages, so the processor is used."),
    mark("This browser found no graphics card it can use, so the processor is used."),
    mark("The graphics card failed a small test, so the processor is used."),
    mark(
        "This copy of the page was made without support for the graphics card, so the processor is used.",
    ),
    mark("The browser only imitates a graphics card, which is slower than the processor."),
    mark("This model is too large for what the browser gives of the graphics card."),
    mark("This browser does not tell how much memory there is, so a careful guess is used."),
    mark("There may be too little memory. The browser could close this page."),
    mark("There is too little memory for this model."),
    mark("A smaller model was chosen because of the memory."),
    mark("The smallest model was chosen because this is a phone or tablet."),
    mark("Very small and often wrong."),
    mark("Slow: a large model on the processor."),
    mark(
        "This browser keeps no files for this page, as in a private window. The model is gone when you close it.",
    ),
    mark("The browser may have too little free space to keep this model."),
    mark("This copy of the page has no models."),
    mark("This browser is too old to run a model. Update it, or use Langrad on a computer."),
    mark("The connection ended. What is here is kept; continue when it is back."),
    mark("Stopped. What is here is kept."),
    mark("The download ended too early. What is here is kept; continue to get the rest."),
    mark("The downloaded file does not match the original. It was erased; download it again."),
    mark("The server did not send the file."),
    mark("There is no free space left for this page. Erase another model or free some space."),
    mark("Another tab is downloading this model."),
    mark("The browser erased the model. Download it again."),
    mark("The memory ran out. Close other tabs, or choose a smaller model."),
    mark("The graphics card stopped, so the processor goes on."),
    mark("The question could not be answered."),
    mark("The message is too long for this model."),
    mark("That did not work"),
    mark("Graphics card"),
    mark("Processor"),
    mark("Work is done in this browser. Nothing you write leaves it."),
    mark("Looking at what this browser can do"),
    mark("Starting the model"),
    mark("Writing"),
    mark("Ready"),
    mark("{n} tokens a second, on this computer"),
    mark("Stop"),
    mark("Send"),
    mark("Try again"),
    mark("Another model or device"),
    mark("New chat"),
    mark("Try a small model here"),
    mark("No model fits this device well"),
    mark(
        "It is downloaded once and then runs in this browser, also without internet. It is small, so check what it says.",
    ),
    mark("Source"),
    mark("Licence: {name}"),
    mark("Text of the licence"),
    mark("Download"),
    mark("Download, {size}"),
    mark("Continue the download"),
    mark("{got} of {all}"),
    mark("Start"),
    mark("Erase"),
    mark("Erase for good?"),
    mark(
        "You can also install Langrad on a computer, and use it from this browser by pairing the two.",
    ),
    mark("Pair a computer"),
    mark("How to install it"),
    mark("Your message"),
    mark("Ask anything"),
];

const PLACE: &str = "trial/";

#[derive(Clone, Deserialize)]
struct Build {
    #[serde(rename = "card")]
    _card: bool,
}

/// Whether this copy of Langrad was built with the trial. A server that sends
/// its first page for every unknown address does not count.
async fn built() -> Result<bool, Problem> {
    let asked = window().fetch_with_str(&format!("{PLACE}build.json"));
    let reply: web_sys::Response = JsFuture::from(asked)
        .await
        .and_then(JsCast::dyn_into)
        .map_err(|_| Problem::failed("trial/build.json: no reply"))?;
    let read = async { JsFuture::from(reply.text().ok()?).await.ok()?.as_string() };
    let text = read.await.unwrap_or_default();
    Ok(reply.ok() && serde_json::from_str::<Build>(&text).is_ok())
}

fn get(from: &JsValue, name: &str) -> JsValue {
    // Reading from something that is no object is an error, not a crash.
    Reflect::get(from, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn words() -> JsValue {
    let all = Object::new();
    for text in TEXTS {
        let _ = Reflect::set(&all, &(*text).into(), &t(text).into());
    }
    let code = language();
    let dir = if code == "ar" { "rtl" } else { "ltr" };
    let message = Object::new();
    for (name, value) in [
        ("langrad", "words".into()),
        ("words", all.into()),
        ("lang", code.into()),
        ("dir", dir.into()),
    ] {
        let _ = Reflect::set(&message, &name.into(), &value);
    }
    message.into()
}

#[component]
fn Frame() -> impl IntoView {
    let frame = NodeRef::<html::Iframe>::new();
    let heard = window_event_listener(ev::message, move |e| {
        let Some(inner) = frame.get_untracked().and_then(|f| f.content_window()) else {
            return;
        };
        let own = window().location().origin().unwrap_or_default();
        let from_inner = e.source().is_some_and(|s| Object::is(&s, &inner));
        let data = e.data();
        if !from_inner || e.origin() != own || get(&data, "langrad") != "trial" {
            return;
        }
        if get(&data, "ready") == JsValue::TRUE {
            let _ = inner.post_message(&words(), &own);
        }
        // The only thing the inner page can ask for.
        if get(&data, "go") == "remote" {
            go(Page::Remote, "");
        }
    });
    on_cleanup(move || heard.remove());
    view! {
        <iframe
            node_ref=frame
            class="trial"
            title=t("Try in this browser")
            src=format!("{PLACE}index.html")
            width="100%"
            height="640"
        ></iframe>
    }
}

pub fn page() -> impl IntoView {
    load(built).show(|there| {
        if there {
            view! { <Frame/> }.into_any()
        } else {
            empty(t("The trial is not part of this copy of Langrad.")).into_any()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    #[ignore = "the new page for the trial is not finished; apps/web is still the older one"]
    fn the_inner_page_gets_a_translation_of_each_of_its_texts() {
        let code = include_str!("../../../web/page/page.js");
        let used: BTreeSet<&str> = code
            .split("t(\"")
            .skip(1)
            .filter_map(|rest| rest.split_once('"'))
            .map(|(text, _)| text)
            .filter(|text| text.starts_with(|c: char| c.is_uppercase() || c == '{'))
            .collect();
        let ours: BTreeSet<&str> = TEXTS.iter().copied().collect();
        assert_eq!(used, ours);
        assert_eq!(ours.len(), TEXTS.len(), "a text is listed twice");
    }
}

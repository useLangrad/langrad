//! Every offered model, also those not downloaded yet: what it is good for,
//! and whether this computer can run it.

use super::{
    home::{self, System},
    workers::{self, model_card},
};
use crate::{api, parts::*, shell::app, words::t};
use leptos::prelude::*;
use serde_json::json;
use wasm_bindgen_futures::spawn_local;

pub fn page() -> impl IntoView {
    let app = app();
    let system = load(|| api::call::<System>("system", json!({})));
    let models = workers::models();
    let again = Callback::new(move |()| {
        models.again();
        spawn_local(async move {
            if let Err(p) = app.refresh().await {
                trouble(&p.text);
            }
        });
    });
    // `#/models/NAME` goes to the card of that model once it is drawn.
    Effect::new(move |_| {
        let name = app.route.get().rest;
        if models.get().is_some() && !name.is_empty() {
            to_card(&name);
        }
    });
    view! {
        {intro(
            t("Models"),
            t(
                "Download one or more. Each runs on this computer, also without internet. Choose one at the top of the window.",
            ),
        )}
        {models
            .show(move |all| {
                all.into_iter()
                    .map(|m| {
                        let about = m.clone();
                        // Drawn when the computer has been looked at.
                        let fits = move || system.get().map(|s| home::fit_text(&about, &s));
                        model_card(m, Some(fits.into_any()), again)
                    })
                    .collect_view()
            })}
    }
}

//! Public addresses on Robinhood Chain and what happened to them.

use crate::{
    api,
    parts::*,
    words::{amount, t, tf, when},
};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Deserialize)]
struct Watched {
    id: i64,
    name: String,
    address: String,
    network: u64,
    balance: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Event {
    name: String,
    kind: String,
    other: String,
    token: String,
    symbol: String,
    amount: String,
    transaction: String,
    state: String,
    risk: String,
    seen: i64,
}

#[derive(Clone, Deserialize)]
struct All {
    watched: Vec<Watched>,
    events: Vec<Event>,
}

impl Event {
    fn text(&self) -> String {
        let (name, other) = (&self.name, &self.other);
        let coin = &if self.symbol.is_empty() {
            let short: String = self.token.chars().take(8).collect();
            tf(
                "Token contract: {address}",
                &[("address", &format!("{short}…"))],
            )
        } else {
            self.symbol.clone()
        };
        let amount = || match self.amount.as_str() {
            "item" => format!("1 {coin}"),
            exact => format!("{} {coin}", amount(exact)),
        };
        match self.kind.as_str() {
            "received" => tf(
                "{name} received {amount}",
                &[("name", name), ("amount", &amount())],
            ),
            "sent" => tf(
                "{name} sent {amount}",
                &[("name", name), ("amount", &amount())],
            ),
            "balance" => tf(
                "The ETH of {name} changed by {amount}",
                &[
                    ("name", name),
                    (
                        "amount",
                        &format!("{} ETH", crate::words::amount(&self.amount)),
                    ),
                ],
            ),
            "outgoing" => tf(
                "New transactions sent by {name}: {n}",
                &[("name", name), ("n", &self.amount)],
            ),
            k if k.starts_with("may spend") => match self.amount.as_str() {
                "0" => tf(
                    "{other} may no longer spend {coin} of {name}",
                    &[("other", other), ("coin", coin), ("name", name)],
                ),
                "all" => tf(
                    "{other} may now spend ALL {coin} of {name}",
                    &[("other", other), ("coin", coin), ("name", name)],
                ),
                _ => tf(
                    "{other} may now spend {amount} of {name}",
                    &[("other", other), ("amount", &amount()), ("name", name)],
                ),
            },
            _ if self.risk == "wallet has code" => tf(
                "{name} was a plain wallet and now has program code",
                &[("name", name)],
            ),
            _ => tf("The contract {name} was changed", &[("name", name)]),
        }
    }

    fn dangerous(&self) -> bool {
        self.state != "reversed"
            && (self.kind == "outgoing"
                || self.risk == "wallet has code"
                || self.risk.starts_with("can take"))
    }
}

fn event_card(e: Event) -> impl IntoView {
    let state = match e.state.as_str() {
        "new" => t("Not final yet"),
        "reversed" => t("Taken back: this did not happen in the end"),
        _ => String::new(),
    };
    let known = |text: &str, name: &str, value: &str| {
        (!value.is_empty()).then(|| told(tf(text, &[(name, &value)])))
    };
    let advice = if e.dangerous() {
        look(t(
            "If you did not do this, your wallet may be in danger. Move what is left to a new wallet.",
        ))
        .into_any()
    } else if e.kind == "received" || e.kind == "sent" {
        told(t(
            "Anyone can give a token any name. Compare the contract address.",
        ))
        .into_any()
    } else {
        ().into_any()
    };
    let token = if e.symbol.is_empty() { "" } else { &e.token };
    card(
        e.text(),
        view! {
            {told(line(&[when(e.seen), state]))}
            {known("Other address: {address}", "address", &e.other)}
            {known("Token contract: {address}", "address", token)}
            {known("Transaction: {id}", "id", &e.transaction)}
            {advice}
        },
    )
}

pub fn page() -> impl IntoView {
    let all = load(|| api::call::<All>("watch", json!({})));
    // New events show by themselves; the form below is not drawn again.
    if let Ok(timer) = set_interval_with_handle(
        move || {
            if !reading_card() {
                all.again()
            }
        },
        Duration::from_secs(30),
    ) {
        on_cleanup(move || timer.clear());
    }
    let (address, name) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let eth = RwSignal::new("0.1".to_string());
    let test = RwSignal::new(false);
    let add = move || {
        let body = json!({"address": address.get_untracked(), "name": name.get_untracked(),
                          "eth": eth.get_untracked().replace(',', "."), "test": test.get_untracked()});
        async move {
            if let Err(p) = api::tell("watch-add", body).await {
                if p.cause.contains("private key") {
                    address.set(String::new()); // never leave it on the screen
                }
                return Err(p);
            }
            address.set(String::new());
            name.set(String::new());
            // Looked at again every minute, so a failure now does not matter.
            let _ = api::tell("watch-check", json!({})).await;
            all.again();
            Ok(())
        }
    };
    let watched = move |w: Watched| {
        let network = match w.network {
            4663 => "Robinhood Chain",
            _ => "Robinhood Chain Testnet",
        };
        let balance = w.balance.map(|b| format!("{} ETH", amount(&b)));
        let id = w.id;
        let stop = action(
            t("Stop watching"),
            w.name.clone(),
            Look::Sure(t("Stop and erase what was found?")),
            move || async move {
                api::tell("watch-remove", json!({ "id": id })).await?;
                all.again();
                Ok(())
            },
        );
        card(
            w.name,
            view! {
                {told(line(&[balance.unwrap_or_default(), network.into()]))}
                <p class="told" dir="ltr">
                    {w.address}
                </p>
                {acts(stop)}
            },
        )
    };
    view! {
        {intro(
            t("Crypto watch"),
            t(
                "Watches public addresses on Robinhood Chain and tells you about transfers, permissions and changed contracts. It only looks: it never needs a key and cannot move money.",
            ),
        )}
        {form(
            t("Watch"),
            view! {
                {field("watch-address", t("Address to watch"), address)}
                {field("watch-name", t("Name"), name)}
                {field("watch-eth", t("Tell me when its ETH changes by"), eth)}
                {check(t("This address is on the test network"), test)}
                {told(t("The chain service sees which addresses you watch."))}
            },
            add,
        )}
        {all
            .show(move |all_now| {
                let none = all_now.watched.is_empty();
                let nothing = all_now.events.is_empty();
                view! {
                    {none.then(|| empty(t("Nothing is watched yet.")))}
                    {all_now.watched.into_iter().map(watched).collect_view()}
                    <h2>{t("Events")}</h2>
                    {(!none)
                        .then(|| {
                            acts(
                                action(
                                    t("Check now"),
                                    String::new(),
                                    Look::Quiet,
                                    move || async move {
                                        api::tell("watch-check", json!({})).await?;
                                        all.again();
                                        Ok(())
                                    },
                                ),
                            )
                        })}
                    {nothing
                        .then(|| {
                            empty(
                                t(
                                    "Nothing found yet. New events appear here while Langrad is open.",
                                ),
                            )
                        })}
                    {all_now.events.into_iter().map(event_card).collect_view()}
                }
            })}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_cost_money_is_dangerous() {
        let event = |kind: &str, risk: &str, state: &str| Event {
            kind: kind.into(),
            risk: risk.into(),
            state: state.into(),
            ..Event::default()
        };
        assert!(event("outgoing", "", "final").dangerous());
        assert!(event("may spend", "can take everything", "new").dangerous());
        assert!(event("code", "wallet has code", "final").dangerous());
        assert!(!event("outgoing", "", "reversed").dangerous());
        assert!(!event("received", "", "final").dangerous());
    }
}

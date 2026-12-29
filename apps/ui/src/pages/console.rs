//! Keys, names of models, a playground and receipts of the public API.

pub mod v1;

use crate::{
    api::Problem,
    parts::*,
    shell::app,
    words::{amount, number, t, tf, when},
};
use leptos::prelude::*;
use v1::{Answer, Ask, Key, Message, Model, Receipt};
use wasm_bindgen_futures::{JsFuture, spawn_local};

/// Millionths of a dollar as an exact decimal amount.
pub fn dollars(millionths: u64) -> String {
    format!("{}.{:06}", millionths / 1_000_000, millionths % 1_000_000)
}

pub fn not_set_up() -> impl IntoView {
    empty(t(
        "This needs a Langrad server, and none is set up here. Work on this computer does not need one.",
    ))
}

fn missing() -> Problem {
    let text = t("No Langrad server is set up here.");
    Problem {
        text,
        ..Problem::failed("no server")
    }
}

/// The request as a command, without the key itself.
fn command(ask: &Ask) -> String {
    let body = serde_json::to_string_pretty(ask).unwrap_or_default();
    // Inside single quotes a shell changes nothing but the quote itself.
    let body = body.replace('\'', r"'\''");
    let (name, value) = v1::FUNDING;
    format!(
        "curl --fail-with-body \"$LANGRAD_BASE_URL/v1/chat/completions\" \\\n  \
         -H \"Authorization: Bearer $LANGRAD_API_KEY\" \\\n  \
         -H \"Content-Type: application/json\" \\\n  \
         -H \"Idempotency-Key: $(uuidgen)\" \\\n  \
         -H \"{name}: {value}\" \\\n  -d '{body}'"
    )
}

fn copy(about: String, text: String) -> impl IntoView {
    action(t("Copy"), about, Look::Quiet, move || {
        let text = text.clone();
        async move {
            let copied = window().navigator().clipboard().write_text(&text);
            JsFuture::from(copied)
                .await
                .map_err(|_| Problem::failed("the browser did not allow copying"))?;
            say(&t("Copied"));
            Ok(())
        }
    })
}

/// Everything that the parts of this page share. Keys live only in here: they
/// are gone when the page is left.
#[derive(Clone, Copy)]
struct Desk {
    secret: RwSignal<String>,
    /// A key that was just made, shown once
    fresh: RwSignal<Option<String>>,
    model: RwSignal<String>,
    keys: Loaded<Option<Vec<Key>>>,
    receipts: Loaded<Option<Vec<Receipt>>>,
}

pub fn page() -> impl IntoView {
    let models = load(v1::models);
    let asked = app().route.get_untracked().rest;
    let desk = Desk {
        secret: RwSignal::new(String::new()),
        fresh: RwSignal::new(None),
        model: RwSignal::new(if v1::plain(&asked) {
            asked
        } else {
            String::new()
        }),
        keys: load(v1::keys),
        receipts: load(v1::receipts),
    };
    view! {
        {intro(
            t("Use models from your own programs"),
            t("One key works for all models of the catalog. What you send goes to the server, not only to this computer."),
        )}
        {models
            .show(move |all| match all {
                None => not_set_up().into_any(),
                Some(all) => {
                    view! {
                        <h2>{t("Keys")}</h2>
                        {keys(desk)}
                        <h2>{t("Playground")}</h2>
                        {playground(desk, &all)}
                        <h2>{t("Names of models")}</h2>
                        {names(all)}
                        <h2>{t("Receipts")}</h2>
                        {desk.receipts.show(|all| receipts(all.unwrap_or_default()))}
                    }
                        .into_any()
                }
            })}
    }
}

fn make_key(
    desk: Desk,
    name: String,
    old: Option<String>,
) -> impl Future<Output = Result<(), Problem>> {
    let wish = v1::wish();
    async move {
        let new = v1::new_key(&name, &wish).await?.ok_or_else(missing)?;
        desk.fresh.try_set(Some(new.secret));
        // The old one ends only once the new one is here.
        if let Some(old) = old {
            v1::revoke(&old).await?.ok_or_else(missing)?;
        }
        desk.keys.again();
        Ok(())
    }
}

fn keys(desk: Desk) -> impl IntoView {
    let name = RwSignal::new(String::new());
    view! {
        {move || {
            desk.fresh
                .get()
                .map(|secret| {
                    let take = secret.clone();
                    card(
                        t("Your new key"),
                        view! {
                            {look(t("It is shown only now. Keep it in a safe place, never in code that others see."))}
                            <pre tabindex="0">
                                <code>{secret.clone()}</code>
                            </pre>
                            {acts(
                                view! {
                                    {copy(t("Your new key"), secret)}
                                    {action(
                                        t("Use it in the playground"),
                                        String::new(),
                                        Look::Quiet,
                                        move || {
                                            desk.secret.set(take.clone());
                                            async { Ok(()) }
                                        },
                                    )}
                                    {action(
                                        t("Close"),
                                        t("Your new key"),
                                        Look::Quiet,
                                        move || {
                                            desk.fresh.set(None);
                                            async { Ok(()) }
                                        },
                                    )}
                                },
                            )}
                        },
                    )
                })
        }}
        {desk
            .keys
            .show(move |all| {
                let all = all.unwrap_or_default();
                if all.is_empty() {
                    return empty(t("No keys yet.")).into_any();
                }
                all.into_iter().map(|k| key(desk, k)).collect_view().into_any()
            })}
        {form(
            t("Create a key"),
            field("key-name", t("Name"), name),
            move || async move {
                make_key(desk, name.get_untracked().trim().into(), None).await?;
                name.try_set(String::new());
                Ok(())
            },
        )}
    }
}

fn key(desk: Desk, k: Key) -> impl IntoView {
    let time = |at: Option<i64>| at.map_or_else(|| t("Never"), when);
    let (id, again, name) = (k.id.clone(), k.id, k.name.clone());
    card(
        line(&[k.name.clone(), k.hint]),
        view! {
            {facts(vec![(t("Ends"), time(k.expires)), (t("Last used"), time(k.used))])}
            {acts(
                view! {
                    {action(
                        t("Replace"),
                        k.name.clone(),
                        Look::Sure(t("Programs with the old key stop working. Replace it?")),
                        move || make_key(desk, name.clone(), Some(again.clone())),
                    )}
                    {action(
                        t("Revoke"),
                        k.name,
                        Look::Sure(t("Programs with this key stop working. Revoke it?")),
                        move || {
                            let id = id.clone();
                            async move {
                                v1::revoke(&id).await?.ok_or_else(missing)?;
                                desk.keys.again();
                                Ok(())
                            }
                        },
                    )}
                },
            )}
        },
    )
}

fn names(all: Vec<Model>) -> impl IntoView {
    if all.is_empty() {
        return empty(t("The catalog has no models yet.")).into_any();
    }
    all.into_iter()
        .map(|m| {
            let name = m.exact().to_string();
            card(name.clone(), acts(copy(name.clone(), name)))
        })
        .collect_view()
        .into_any()
}

fn playground(desk: Desk, all: &[Model]) -> impl IntoView + use<> {
    let choices: Vec<_> = all
        .iter()
        .map(|m| (m.exact().to_string(), m.exact().to_string()))
        .collect();
    let known = |id: &str| all.iter().find(|m| m.exact() == id || m.id == id);
    let first = known(&desk.model.get_untracked()).or(all.first());
    desk.model
        .set(first.map(|m| m.exact().to_string()).unwrap_or_default());
    let text = RwSignal::new(String::new());
    let most = RwSignal::new("256".to_string());
    let stream = RwSignal::new(true);
    let answer = RwSignal::new(None::<Answer>);
    let running = RwSignal::new(false);
    let receipt = RwSignal::new(None::<Receipt>);
    // A request that got no reply keeps its name, so that it cannot count twice.
    let open = StoredValue::new(None::<(Ask, String)>);
    let ask = move || Ask {
        model: desk.model.get(),
        messages: vec![Message {
            role: "user",
            content: text.get(),
        }],
        max_tokens: most.get().trim().parse().unwrap_or(0),
        stream: stream.get(),
    };
    let run = move || async move {
        let ask = untrack(ask);
        let secret = desk.secret.get_untracked().trim().to_string();
        let wrong = if secret.is_empty() {
            Some(t("Enter a key first."))
        } else if ask.messages[0].content.trim().is_empty() {
            Some(t("Write a message first."))
        } else if ask.max_tokens == 0 {
            Some(t("Enter how long the answer may be, in tokens."))
        } else {
            None
        };
        if let Some(text) = wrong {
            return Err(Problem {
                text,
                ..Problem::failed("input")
            });
        }
        let wish = match open.get_value() {
            Some((old, wish)) if old == ask => wish,
            _ => v1::wish(),
        };
        open.set_value(Some((ask.clone(), wish.clone())));
        answer.set(None);
        receipt.set(None);
        running.set(true);
        let done = v1::chat(&secret, &wish, &ask, move |a| {
            answer.try_set(Some(a.clone()));
        })
        .await;
        running.try_set(false);
        let done = done?.ok_or_else(missing)?;
        open.try_set_value(None);
        let request = done.request_id.clone();
        answer.try_set(Some(done));
        say(&t("The answer is ready."));
        desk.receipts.again();
        spawn_local(async move {
            if let Ok(Some(r)) = v1::receipt(&request).await {
                receipt.try_set(Some(r));
            }
        });
        Ok(())
    };
    view! {
        {form(
            t("Send"),
            view! {
                <label for="play-key">{t("Key")}</label>
                <input
                    id="play-key"
                    type="password"
                    autocomplete="off"
                    spellcheck="false"
                    prop:value=desk.secret
                    on:input=move |e| desk.secret.set(event_target_value(&e))
                />
                {told(t("The key is forgotten when you leave this page."))}
                {choice("play-model", t("Model"), choices, desk.model)}
                {area("play-text", t("Your message"), text)}
                {field("play-most", t("Longest answer, in tokens"), most)}
                {check(t("Show the answer while it is written"), stream)}
                {told(t("Only what is included is used. A request here never spends money."))}
            },
            run,
        )}
        {move || {
            running
                .get()
                .then(|| acts(action(t("Stop"), String::new(), Look::Quiet, || {
                    v1::stop();
                    async { Ok(()) }
                })))
        }}
        {move || answer.get().map(|a| card(t("Answer"), result(a, running.get())))}
        {move || receipt.get().map(one_receipt)}
        <details>
            <summary>{t("The request as a command")}</summary>
            {move || {
                let text = command(&ask());
                view! {
                    <pre tabindex="0">
                        <code>{text.clone()}</code>
                    </pre>
                    {acts(copy(t("The request as a command"), text))}
                }
            }}
        </details>
    }
}

fn result(a: Answer, running: bool) -> impl IntoView {
    let mut all = Vec::new();
    if !a.model.is_empty() {
        all.push((t("Model"), a.model));
    }
    if let Some(u) = a.usage {
        all.push((t("Tokens"), tokens(u)));
    }
    if !a.request_id.is_empty() {
        all.push((t("Request"), a.request_id));
    }
    view! {
        {rich(&a.text)}
        {(!running && !a.whole)
            .then(|| look(t("The answer is not complete. Its receipt shows what it used.")))}
        {facts(all)}
    }
}

fn tokens(u: v1::Tokens) -> String {
    tf(
        "{read} read, {written} written",
        &[
            ("read", &number(u.input as f64, 0)),
            ("written", &number(u.output as f64, 0)),
        ],
    )
}

fn receipts(all: Vec<Receipt>) -> impl IntoView {
    if all.is_empty() {
        return empty(t("No receipts yet.")).into_any();
    }
    all.into_iter().map(one_receipt).collect_view().into_any()
}

fn one_receipt(r: Receipt) -> impl IntoView {
    let units = r.service_units;
    let count = |n: u64| number(n as f64, 0);
    card(
        tf("Receipt {id}", &[("id", &r.request_id)]),
        facts(vec![
            (t("Model"), r.revision),
            (t("Tokens"), tokens(r.model_tokens)),
            (
                t("Units"),
                tf(
                    "{used} used of {reserved} set aside, {released} given back",
                    &[
                        ("used", &count(units.used)),
                        ("reserved", &count(units.reserved)),
                        ("released", &count(units.released)),
                    ],
                ),
            ),
            (
                t("You pay"),
                r.charge.map_or_else(
                    || t("Not known"),
                    |c| format!("{} USD", amount(&dollars(c))),
                ),
            ),
            // As the server names them.
            (t("Paid from"), r.funding),
            (t("Price list"), r.price_version),
            (t("State"), r.state),
        ]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_amounts_are_exact() {
        for (n, text) in [
            (0, "0.000000"),
            (4_000, "0.004000"),
            (12_000_001, "12.000001"),
        ] {
            assert_eq!(dollars(n), text);
        }
    }

    #[test]
    fn the_command_holds_no_key_and_cannot_be_broken_out_of() {
        let ask = Ask {
            model: "test/a@v1".into(),
            messages: vec![Message {
                role: "user",
                content: "it's $(touch x) `y`".into(),
            }],
            max_tokens: 5,
            stream: false,
        };
        let text = command(&ask);
        assert!(text.contains("$LANGRAD_API_KEY") && text.contains("included_only"));
        let (_, body) = text.split_once("-d '").unwrap();
        let body = body.strip_suffix('\'').unwrap();
        assert!(!body.replace(r"'\''", "").contains('\''));
        let sent: serde_json::Value = serde_json::from_str(&body.replace(r"'\''", "'")).unwrap();
        assert_eq!(sent["messages"][0]["content"], "it's $(touch x) `y`");
    }
}

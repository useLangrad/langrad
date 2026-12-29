//! Models that others offer: find, compare, look at the evidence, try.

use super::console::{
    dollars, not_set_up,
    v1::{self, Evidence, Model},
};
use crate::{
    parts::*,
    shell::{Page, go},
    words::{amount, number, percent, t, tf, when},
};
use leptos::prelude::*;

/// Most models that are compared at once
const MOST: usize = 3;

pub fn page() -> impl IntoView {
    let models = load(v1::models);
    let find = RwSignal::new(String::new());
    let tested = RwSignal::new(false);
    let marked = RwSignal::new(Vec::<String>::new());
    view! {
        {intro(
            t("Models and workers from others"),
            t("Look at what was tested, and by whom, before you use one."),
        )}
        {models
            .show(move |all| match all {
                None => not_set_up().into_any(),
                Some(all) if all.is_empty() => {
                    empty(t("The catalog has no models yet.")).into_any()
                }
                Some(all) => {
                    let compared = all.clone();
                    view! {
                        <div class="job">
                            {field("catalog-find", t("Search"), find)}
                            {check(t("Only with independent tests"), tested)}
                        </div>
                        {move || {
                            let of: Vec<_> = marked
                                .get()
                                .iter()
                                .filter_map(|id| compared.iter().find(|m| m.exact() == id))
                                .cloned()
                                .collect();
                            (of.len() > 1).then(|| comparison(&of))
                        }}
                        {move || {
                            let some = matching(&all, &find.get(), tested.get());
                            if some.is_empty() {
                                return empty(t("Nothing found")).into_any();
                            }
                            some.into_iter().map(|m| entry(m, marked)).collect_view().into_any()
                        }}
                    }
                        .into_any()
                }
            })}
    }
}

/// All words must appear. The order stays the server's.
fn matching(all: &[Model], find: &str, tested: bool) -> Vec<Model> {
    let find = find.to_lowercase();
    all.iter()
        .filter(|m| !tested || m.evidence.iter().any(|e| e.independent))
        .filter(|m| {
            let text = format!("{} {} {}", m.exact(), m.summary, m.license).to_lowercase();
            find.split_whitespace().all(|word| text.contains(word))
        })
        .cloned()
        .collect()
}

fn price(m: &Model) -> String {
    let usd = |n| format!("{} USD", amount(&dollars(n)));
    match &m.price {
        None => t("Not known"),
        Some(p) => tf(
            "{read} for a million tokens read, {written} written",
            &[("read", &usd(p.input)), ("written", &usd(p.output))],
        ),
    }
}

fn context(m: &Model) -> String {
    m.context.map_or_else(
        || t("Not known"),
        |n| tf("{n} tokens", &[("n", &number(n as f64, 0))]),
    )
}

fn or_unknown(text: &str) -> String {
    if text.is_empty() {
        t("Not known")
    } else {
        text.into()
    }
}

/// Numbers that cannot be right are not shown as a result.
fn valid(e: &Evidence) -> bool {
    e.total > 0 && e.passed <= e.total
}

fn score(e: &Evidence) -> String {
    tf(
        "{passed} of {total} ({percent})",
        &[
            ("passed", &number(e.passed as f64, 0)),
            ("total", &number(e.total as f64, 0)),
            ("percent", &percent(e.passed as f64 / e.total as f64)),
        ],
    )
}

fn evidence(m: &Model) -> AnyView {
    let all: Vec<_> = m
        .evidence
        .iter()
        .filter(|e| valid(e))
        .map(|e| {
            let by = if e.independent {
                t("tested by others")
            } else {
                t("tested by its creator")
            };
            let at = e.at.map(when).unwrap_or_default();
            (e.suite.clone(), line(&[score(e), by, at]))
        })
        .collect();
    if all.is_empty() {
        look(t("There are no test results for it.")).into_any()
    } else {
        facts(all).into_any()
    }
}

fn entry(m: Model, marked: RwSignal<Vec<String>>) -> impl IntoView {
    let name = m.exact().to_string();
    let (here, change, tried) = (name.clone(), name.clone(), name.clone());
    let is_marked = move || marked.with(|all| all.contains(&here));
    let full = {
        let is_marked = is_marked.clone();
        move || marked.with(|all| all.len() >= MOST) && !is_marked()
    };
    let permissions = if m.permissions.is_empty() {
        t("Nothing")
    } else {
        m.permissions.join(", ")
    };
    let usable = m.available != Some(false);
    card(
        name.clone(),
        view! {
            {(!m.summary.is_empty()).then(|| rich(&m.summary))}
            {evidence(&m)}
            {facts(
                vec![
                    (t("Licence"), or_unknown(&m.license)),
                    (t("Price"), price(&m)),
                    (t("Longest conversation"), context(&m)),
                    (t("May use"), permissions),
                ],
            )}
            <label class="check">
                <input
                    type="checkbox"
                    prop:checked=is_marked
                    disabled=full
                    on:change=move |_| {
                        marked
                            .update(|all| match all.iter().position(|m| *m == change) {
                                Some(at) => {
                                    all.remove(at);
                                }
                                None => all.push(change.clone()),
                            });
                    }
                />
                {t("Compare")}
            </label>
            {if usable {
                acts(
                        action(
                            t("Try it"),
                            name,
                            Look::Quiet,
                            move || {
                                go(Page::Console, &tried);
                                async { Ok(()) }
                            },
                        ),
                    )
                    .into_any()
            } else {
                look(t("Not available at the moment")).into_any()
            }}
        },
    )
}

/// The results of each test that at least two of the models took.
fn shared(of: &[Model]) -> Vec<(String, Vec<Option<Evidence>>)> {
    let mut suites: Vec<&str> = of
        .iter()
        .flat_map(|m| m.evidence.iter().filter(|e| valid(e)))
        .map(|e| e.suite.as_str())
        .collect();
    suites.sort_unstable();
    suites.dedup();
    suites
        .into_iter()
        .map(|suite| {
            let results: Vec<_> = of
                .iter()
                .map(|m| {
                    let mut own = m.evidence.iter().filter(|e| e.suite == suite && valid(e));
                    // What others measured counts more than a creator's own.
                    let first = own.clone().next();
                    own.find(|e| e.independent).or(first).cloned()
                })
                .collect();
            (suite.to_string(), results)
        })
        .filter(|(_, r)| r.iter().flatten().count() > 1)
        .collect()
}

fn comparison(of: &[Model]) -> impl IntoView + use<> {
    let row = |name: String, cells: Vec<String>| {
        view! {
            <tr>
                <th scope="row">{name}</th>
                {cells.into_iter().map(|c| view! { <td dir="auto">{c}</td> }).collect_view()}
            </tr>
        }
    };
    let each = |f: fn(&Model) -> String| of.iter().map(f).collect::<Vec<_>>();
    let tests = shared(of);
    let none = tests.is_empty();
    let results: Vec<_> = tests
        .into_iter()
        .map(|(suite, all)| {
            let cells = all
                .iter()
                .map(|e| match e {
                    None => t("Not tested"),
                    Some(e) if e.independent => line(&[score(e), t("tested by others")]),
                    Some(e) => line(&[score(e), t("tested by its creator")]),
                })
                .collect();
            row(suite, cells)
        })
        .collect();
    let heads: Vec<_> = of
        .iter()
        .map(|m| view! { <th scope="col">{m.exact().to_string()}</th> })
        .collect();
    card(
        t("Comparison"),
        view! {
            {none.then(|| look(t("These models did not take the same tests, so their results cannot be compared.")))}
            <div class="wide" tabindex="0" role="group" aria-label=t("Comparison")>
                <table>
                    <thead>
                        <tr>
                            <td></td>
                            {heads}
                        </tr>
                    </thead>
                    <tbody>
                        {results} {row(t("Licence"), each(|m| or_unknown(&m.license)))}
                        {row(t("Price"), each(price))}
                        {row(t("Longest conversation"), each(context))}
                    </tbody>
                </table>
            </div>
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test data, no real model.
    fn model(id: &str, evidence: &[(&str, u64, u64, bool)]) -> Model {
        Model {
            id: id.into(),
            summary: "Repairs Rust".into(),
            evidence: evidence
                .iter()
                .map(|(suite, passed, total, independent)| Evidence {
                    suite: (*suite).into(),
                    passed: *passed,
                    total: *total,
                    independent: *independent,
                    at: None,
                })
                .collect(),
            ..Model::default()
        }
    }

    #[test]
    fn search_needs_every_word() {
        let all = [
            model("test/a", &[("s", 1, 2, false)]),
            model("test/b", &[("s", 1, 2, true)]),
        ];
        let ids = |find, tested| -> Vec<String> {
            matching(&all, find, tested)
                .into_iter()
                .map(|m| m.id)
                .collect()
        };
        assert_eq!(ids("", false), ["test/a", "test/b"]);
        assert_eq!(ids(" RUST  test/a ", false), ["test/a"]);
        assert_eq!(ids("", true), ["test/b"]);
        assert!(ids("rust python", false).is_empty());
    }

    #[test]
    fn only_results_of_the_same_test_are_compared() {
        let of = [
            model(
                "test/a",
                &[
                    ("x v1", 1, 4, false),
                    ("x v1", 2, 4, true),
                    ("own", 9, 9, false),
                ],
            ),
            model("test/b", &[("x v1", 3, 4, false), ("x v2", 4, 4, true)]),
            model("test/c", &[("x v1", 9, 4, true), ("x v2", 0, 0, true)]),
        ];
        let all = shared(&of);
        assert_eq!(all.len(), 1);
        let passed: Vec<_> = all[0]
            .1
            .iter()
            .map(|e| e.as_ref().map(|e| e.passed))
            .collect();
        assert_eq!(
            (all[0].0.as_str(), passed),
            ("x v1", vec![Some(2), Some(3), None])
        );
        assert!(shared(&of[2..]).is_empty());
    }
}

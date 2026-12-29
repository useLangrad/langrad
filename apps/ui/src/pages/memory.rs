//! Notes that saved chats use.

use crate::{api, parts::*, words::t};
use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;

#[derive(Clone, Deserialize)]
pub struct Note {
    pub id: i64,
    pub text: String,
}

pub fn notes() -> Loaded<Vec<Note>> {
    load(|| api::call("notes", json!({})))
}

pub fn page() -> impl IntoView {
    let notes = notes();
    let text = RwSignal::new(String::new());
    let save = move || {
        let body = json!({ "text": text.get_untracked() });
        async move {
            if text.get_untracked().trim().is_empty() {
                focus("note-text");
                return Ok(());
            }
            api::tell("note", body).await?;
            text.set(String::new());
            notes.again();
            say(&t("The note is saved."));
            Ok(())
        }
    };
    view! {
        {intro(
            t("Memory"),
            t("Notes used in every saved chat. Temporary chats do not use them."),
        )}
        {notes
            .show(move |all| {
                if all.is_empty() {
                    return empty(t("No notes yet.")).into_any();
                }
                all.into_iter()
                    .map(|n| {
                        let id = n.id;
                        let erase = action(
                            t("Erase"),
                            n.text.clone(),
                            Look::Sure(t("Erase for good?")),
                            move || async move {
                                api::tell("note-forget", json!({ "note": id })).await?;
                                notes.again();
                                Ok(())
                            },
                        );
                        view! {
                            <article class="card" aria-label=n.text.clone()>
                                <span dir="auto">{n.text.clone()}</span>
                                {acts(erase)}
                            </article>
                        }
                    })
                    .collect_view()
                    .into_any()
            })}
        {form(
            t("Remember"),
            view! {
                {field("note-text", t("New note"), text)}
                {told(t("For example: I prefer short answers"))}
            },
            save,
        )}
    }
}

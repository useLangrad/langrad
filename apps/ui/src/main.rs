//! The pages of Langrad, for the Mac, Windows and Linux app and for browsers.

mod api;
mod pages;
mod parts;
mod shell;
mod words;

use wasm_bindgen_futures::spawn_local;

fn main() {
    std::panic::set_hook(Box::new(|why| {
        web_sys::console::error_1(&why.to_string().into());
        parts::trouble(&words::t(
            "Something in this page broke. Load it again; saved work is kept.",
        ));
    }));
    api::take_key();
    spawn_local(async {
        words::load().await;
        leptos::mount::mount_to_body(shell::Shell);
    });
}

//! The newer pages of the window, made from `apps/ui`. They are served under
//! `/new/` and are only there if the program was built with them.

include!(concat!(env!("OUT_DIR"), "/pages.rs"));

/// The program of the pages is WebAssembly, and one page shows another of ours.
const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self'; connect-src 'self'; img-src 'self' blob:; font-src 'self'; \
    base-uri 'none'; form-action 'none'; frame-src 'self'; frame-ancestors 'none'";

/// The trial of `apps/trial` runs inside that page. Nothing written there may
/// leave it, so only the two files that fetch the model may connect.
const TRIAL: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
    worker-src 'self' blob:; style-src 'self'; font-src 'self'; connect-src 'none'; \
    img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
const TRIAL_LOADS: &str =
    "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'";

pub struct File {
    pub policy: &'static str,
    pub kind: &'static str,
    pub data: &'static [u8],
}

pub fn there() -> bool {
    !FILES.is_empty()
}

/// A file by its address.
pub fn find(path: &str) -> Option<File> {
    let name = match path.strip_prefix("/new/")? {
        "" => "index.html",
        name => name,
    };
    let (_, data) = FILES.iter().find(|(n, _)| *n == name)?;
    let kind = match name.rsplit('.').next()? {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript",
        "css" => "text/css",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "bin" => "application/octet-stream",
        _ => "text/plain; charset=utf-8",
    };
    let policy = match name.strip_prefix("trial/") {
        Some("loader.js" | "sw.js") => TRIAL_LOADS,
        Some(_) => TRIAL,
        None => POLICY,
    };
    Some(File { policy, kind, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_the_pages_are_found() {
        for path in ["/", "/new", "/new/../app.js", "/new/nothing.js", "/new//"] {
            assert!(find(path).is_none(), "{path}");
        }
        assert_eq!(find("/new/").is_some(), there());
        for (name, data) in FILES {
            assert_eq!(find(&format!("/new/{name}")).unwrap().data, *data);
        }
    }
}

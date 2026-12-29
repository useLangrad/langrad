//! Builds the pages of `apps/ui` to static files.

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use wasm_bindgen_cli_support::Bindgen;

/// What a server must send with the page. The WebAssembly permission allows
/// no script text. A server for browsers adds the address it relays to under
/// `connect-src`.
const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self'; connect-src 'self'; img-src 'self' blob:; base-uri 'none'; \
    form-action 'none'; frame-src 'self'; frame-ancestors 'none'";

/// `ui [FOLDER]`: build the pages, by default into `pages` in the target
/// folder.
pub fn run(args: &[String]) -> Result<()> {
    let root = crate::root();
    let out = match args {
        [] => target(&root).join("pages"),
        [out] if !out.starts_with('-') => std::path::absolute(out)?,
        _ => bail!("usage: cargo run -p xtask -- ui [FOLDER]"),
    };
    build(&root, &out)?;
    println!("built {}", out.display());
    println!("a server must send this Content-Security-Policy with it:\n{POLICY}");
    Ok(())
}

fn target(root: &Path) -> PathBuf {
    match std::env::var_os("CARGO_TARGET_DIR") {
        Some(folder) => root.join(folder),
        None => root.join("target"),
    }
}

/// Compile the pages and write them to `out`, which must be new or an earlier
/// build. Nothing is replaced unless everything worked.
fn build(root: &Path, out: &Path) -> Result<()> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let target = target(root);
    let done = Command::new(cargo)
        .current_dir(root)
        .args(["build", "--locked", "-p", "ui", "--bin", "ui"])
        .args(["--profile", "web", "--target", "wasm32-unknown-unknown"])
        .env("CARGO_PROFILE_WEB_OPT_LEVEL", "s")
        // Names are removed below; the list of used features must stay.
        .env("CARGO_PROFILE_WEB_STRIP", "debuginfo")
        .env("CARGO_TARGET_DIR", &target)
        .status()
        .context("starting cargo")?;
    ensure!(
        done.success(),
        "the pages did not compile; if the target is missing, run: rustup target add wasm32-unknown-unknown"
    );
    let wasm = fs::read(target.join("wasm32-unknown-unknown/web/ui.wasm"))?;
    write(root, out, &bind(wasm)?)
}

#[derive(Default)]
struct Bound {
    /// Connects the program to the browser
    script: String,
    wasm: Vec<u8>,
    /// Small scripts of libraries, by the path under which `script` imports them
    parts: Vec<(String, String)>,
}

fn bind(wasm: Vec<u8>) -> Result<Bound> {
    let mut output = Bindgen::new()
        .input_bytes("ui", wasm)
        .web(true)?
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .omit_default_module_path(true)
        .generate_output()?;
    ensure!(
        output.local_modules().is_empty(),
        "a library brings script files, which this build does not copy: {:?}",
        output.local_modules().keys()
    );
    let mut parts = Vec::new();
    for (id, texts) in output.snippets() {
        for (i, text) in texts.iter().enumerate() {
            parts.push((format!("./snippets/{id}/inline{i}.js"), text.clone()));
        }
    }
    Ok(Bound {
        script: output.js().to_string(),
        wasm: output.wasm_mut().emit_wasm(),
        parts,
    })
}

/// `app.css` as `app.0123456789abcdef.css`: a file with this name never
/// changes, so a browser can keep it.
fn named(name: &str, data: &[u8]) -> String {
    let digest: String = Sha256::digest(data)
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    match name.rsplit_once('.') {
        Some((stem, end)) => format!("{stem}.{digest}.{end}"),
        None => format!("{name}.{digest}"),
    }
}

/// Put `new` where `old` stands exactly once.
fn swap(text: &str, old: &str, new: &str) -> Result<String> {
    ensure!(
        text.matches(old).count() == 1,
        "{old} must stand exactly once in the page"
    );
    Ok(text.replace(old, new))
}

fn write(root: &Path, out: &Path, bound: &Bound) -> Result<()> {
    let from = root.join("apps/ui/static");
    let read =
        |name: &str| fs::read_to_string(from.join(name)).with_context(|| format!("reading {name}"));
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add = |name: &str, data: Vec<u8>| {
        let named = named(name, &data);
        files.push((named.clone(), data));
        named
    };
    let mut script = bound.script.clone();
    for (path, text) in &bound.parts {
        // One that nothing imports is left out.
        if script.contains(path) {
            let part = add("part.js", text.clone().into_bytes());
            script = script.replace(path, &format!("./{part}"));
        }
    }
    ensure!(
        !script.contains("./snippets/"),
        "the script imports a file that was not written"
    );
    let script = add("ui.js", script.into_bytes());
    let program = add("ui.wasm", bound.wasm.clone());
    let start = swap(&read("start.js")?, "ui.js", &script)?;
    let start = swap(&start, "ui.wasm", &program)?;
    let start = add("start.js", start.into_bytes());
    let style = add("app.css", read("app.css")?.into_bytes());
    let loading = add("loading.css", read("loading.css")?.into_bytes());
    let icon = add("icon.svg", read("icon.svg")?.into_bytes());
    let folder = root.join("apps/cli/src/app/languages");
    let mut words = Vec::new();
    for entry in fs::read_dir(&folder)? {
        let path = entry?.path();
        let code = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("a language file has a strange name")?;
        let name = add(&format!("words-{code}.txt"), fs::read(&path)?);
        words.push(format!("{code}={name}"));
    }
    words.sort();
    let mut page = read("index.html")?;
    for (old, new) in [
        ("src=\"start.js\"", format!("src=\"{start}\"")),
        ("href=\"app.css\"", format!("href=\"{style}\"")),
        ("href=\"loading.css\"", format!("href=\"{loading}\"")),
        ("href=\"icon.svg\"", format!("href=\"{icon}\"")),
        (
            "data-words=\"\"",
            format!("data-words=\"{}\"", words.join(" ")),
        ),
    ] {
        page = swap(&page, old, &new)?;
    }
    replace(out, &files, &page)
}

/// Write everything next to `out` first, then change the folders over.
fn replace(out: &Path, files: &[(String, Vec<u8>)], page: &str) -> Result<()> {
    ensure!(
        !out.exists() || fs::read_dir(out)?.next().is_none() || out.join("index.html").is_file(),
        "{} holds something else; choose a new folder",
        out.display()
    );
    let name = out
        .file_name()
        .and_then(|n| n.to_str())
        .context("give a folder")?;
    let (new, old) = (
        out.with_file_name(format!(".{name}.new")),
        out.with_file_name(format!(".{name}.old")),
    );
    for rest in [&new, &old] {
        if rest.exists() {
            fs::remove_dir_all(rest)?;
        }
    }
    fs::create_dir_all(&new)?;
    for (name, data) in files {
        fs::write(new.join(name), data)?;
    }
    fs::write(new.join("index.html"), page)?;
    if out.exists() {
        fs::rename(out, &old)?;
    }
    if let Err(e) = fs::rename(&new, out) {
        let _ = fs::rename(&old, out);
        return Err(e.into());
    }
    if old.exists() {
        fs::remove_dir_all(&old)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("langrad-ui-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .find(|p| p.join("apps/ui/static").is_dir())
            .unwrap()
            .to_path_buf()
    }

    fn bound(script: &str) -> Bound {
        Bound {
            script: script.into(),
            wasm: b"\0asm".to_vec(),
            parts: vec![
                ("./snippets/a/inline0.js".into(), "export let a".into()),
                ("./snippets/b/inline0.js".into(), "export let b".into()),
            ],
        }
    }

    #[test]
    fn a_script_of_a_library_is_copied_only_when_it_is_used() {
        let dir = folder("parts");
        let out = dir.join("ui");
        let script = "import { a } from './snippets/a/inline0.js'";
        write(&root(), &out, &bound(script)).unwrap();
        let read = |start: &str| -> Vec<String> {
            fs::read_dir(&out)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with(start))
                .map(|p| fs::read_to_string(p).unwrap())
                .collect()
        };
        assert_eq!(read("part."), ["export let a"]);
        let part = named("part.js", b"export let a");
        assert_eq!(read("ui.").len(), 2);
        assert!(read("ui.").contains(&format!("import {{ a }} from './{part}'")));
        let unknown = "import { c } from './snippets/c/inline0.js'";
        assert!(write(&root(), &out, &bound(unknown)).is_err());
        assert_eq!(read("part."), ["export let a"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_name_in_the_page_is_a_file_with_its_digest() {
        let dir = folder("names");
        let out = dir.join("ui");
        for _ in 0..2 {
            write(&root(), &out, &bound("export default 1")).unwrap();
        }
        let page = fs::read_to_string(out.join("index.html")).unwrap();
        let mut count = 0;
        for entry in fs::read_dir(&out).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            if name == "index.html" {
                continue;
            }
            count += 1;
            let mut parts: Vec<_> = name.split('.').collect();
            let digest = parts.remove(parts.len() - 2);
            assert_eq!(named(&parts.join("."), &fs::read(&path).unwrap()), name);
            assert_eq!(digest.len(), 16);
            let start = page.split("src=\"").nth(1).unwrap();
            let start = fs::read_to_string(out.join(start.split('"').next().unwrap())).unwrap();
            assert!(page.contains(&name) || start.contains(&name), "{name}");
        }
        assert_eq!(count, 6 + 17);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_page_needs_nothing_the_policy_forbids() {
        let page = fs::read_to_string(root().join("apps/ui/static/index.html")).unwrap();
        for bad in ["<style", "style=", " on", "http:", "https:"] {
            assert!(!page.contains(bad), "{bad}");
        }
        assert!(
            page.split("<script")
                .skip(1)
                .all(|s| s.contains("></script>"))
        );
        assert!(!POLICY.contains("unsafe-inline") && !POLICY.contains("'unsafe-eval'"));
        for name in ["app.css", "loading.css"] {
            let style = fs::read_to_string(root().join("apps/ui/static").join(name)).unwrap();
            assert!(!style.contains("url(") && !style.contains("@import"));
        }
    }

    #[test]
    fn a_folder_with_other_things_is_left_alone() {
        let dir = folder("other");
        let out = dir.join("mine");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("letter.txt"), "keep").unwrap();
        assert!(replace(&out, &[], "page").is_err());
        assert_eq!(fs::read_to_string(out.join("letter.txt")).unwrap(), "keep");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_broken_earlier_try_does_not_matter() {
        let dir = folder("again");
        let out = dir.join("ui");
        fs::create_dir(dir.join(".ui.new")).unwrap();
        fs::write(dir.join(".ui.new/half"), "x").unwrap();
        replace(&out, &[("a".into(), b"1".to_vec())], "page").unwrap();
        assert!(!out.join("half").exists() && out.join("a").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_without_a_known_place_is_refused() {
        assert!(swap("a b", "c", "d").is_err());
        assert!(swap("a a", "a", "d").is_err());
        assert_eq!(swap("a b", "a", "d").unwrap(), "d b");
    }

    /// Lightness of `#rrggbb` as people see it, from 0 to 1.
    fn light(colour: &str) -> f64 {
        let part = |i: usize| {
            let v = f64::from(u8::from_str_radix(&colour[i..i + 2], 16).unwrap()) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
    }

    #[test]
    fn text_can_be_read_on_every_background() {
        let style = fs::read_to_string(root().join("apps/ui/static/app.css")).unwrap();
        let themes: Vec<_> = style.split("--page:").skip(1).collect();
        assert_eq!(themes.len(), 2);
        for theme in themes {
            let theme = format!("--page:{}", theme.split('}').next().unwrap());
            let get = |name: &str| {
                let start = theme.split(&format!("--{name}: ")).nth(1).unwrap();
                light(&start[..7])
            };
            let ratio = |a: &str, b: &str| {
                let (a, b) = (get(a), get(b));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            for back in ["page", "side", "card", "mine", "code"] {
                for text in ["ink", "soft", "accent", "bad"] {
                    assert!(
                        ratio(text, back) >= 4.5,
                        "{text} on {back}: {}",
                        ratio(text, back)
                    );
                }
            }
            for (text, back) in [
                ("on-add", "add"),
                ("ink", "cut"),
                ("on-accent", "accent"),
                ("on-accent", "press"),
            ] {
                assert!(ratio(text, back) >= 4.5, "{text} on {back}");
            }
            assert!(ratio("edge", "card") >= 3.0 && ratio("edge", "page") >= 3.0);
        }
    }
}

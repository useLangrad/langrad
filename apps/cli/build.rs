//! Puts the pages of `apps/ui` into the program, if `LANGRAD_PAGES` names the
//! folder that `tools/pages.sh FOLDER` made. Without it the program
//! has only its older window.

use std::{env, fmt::Write, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-env-changed=LANGRAD_PAGES");
    let mut code = String::from("pub const FILES: &[(&str, &[u8])] = &[\n");
    if let Some(folder) = env::var_os("LANGRAD_PAGES").filter(|f| !f.is_empty()) {
        let folder = fs::canonicalize(&folder)
            .unwrap_or_else(|e| panic!("LANGRAD_PAGES, {}: {e}", folder.display()));
        println!("cargo::rerun-if-changed={}", folder.display());
        assert!(
            folder.join("index.html").is_file(),
            "LANGRAD_PAGES has no index.html; make it with: tools/pages.sh FOLDER"
        );
        add(&folder, "", &mut code);
    }
    code.push_str("];\n");
    let out = env::var_os("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("pages.rs"), code).expect("writing pages.rs");
}

/// Every file in `folder`, named by its path from the first folder.
fn add(folder: &Path, before: &str, code: &mut String) {
    let mut all: Vec<_> = fs::read_dir(folder)
        .expect("a folder of the pages")
        .map(|f| f.expect("a file of the pages").path())
        .collect();
    all.sort();
    for path in all {
        let name = path.file_name().and_then(|n| n.to_str()).expect("a name");
        let name = format!("{before}{name}");
        if path.is_dir() {
            add(&path, &format!("{name}/"), code);
        } else {
            let path = path.to_str().expect("a path in UTF-8");
            writeln!(code, "    ({name:?}, include_bytes!({path:?})),").expect("text");
        }
    }
}

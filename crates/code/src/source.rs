//! Finds functions in Rust source and swaps one for a corrected version.

use anyhow::{Context, Result, ensure};
use quote::ToTokens;
use std::{collections::BTreeSet, ops::Range};
use syn::{spanned::Spanned, visit::Visit};

#[derive(Debug, Clone)]
pub struct Function {
    pub file: String,
    pub name: String,
    pub is_test: bool,
    /// The type whose method it is
    pub owner: Option<String>,
    /// Names of functions and methods it calls
    pub calls: BTreeSet<String>,
    /// The ones among them inside macros such as `assert_eq!`
    pub checks: BTreeSet<String>,
    /// Lines of the file, from 0, attributes and description included
    pub lines: Range<usize>,
}

struct Finder<'a> {
    file: &'a str,
    in_tests: bool,
    owner: Option<String>,
    found: Vec<Function>,
}

#[derive(Default)]
struct Calls {
    all: BTreeSet<String>,
    in_macros: BTreeSet<String>,
}

impl Visit<'_> for Calls {
    fn visit_expr_path(&mut self, p: &syn::ExprPath) {
        if let Some(last) = p.path.segments.last() {
            self.all.insert(last.ident.to_string());
        }
        syn::visit::visit_expr_path(self, p);
    }
    fn visit_expr_method_call(&mut self, m: &syn::ExprMethodCall) {
        self.all.insert(m.method.to_string());
        syn::visit::visit_expr_method_call(self, m);
    }
    fn visit_macro(&mut self, m: &syn::Macro) {
        // Inside assert_eq!(...) and similar there are only loose tokens.
        fn walk(tokens: proc_macro2::TokenStream, into: &mut BTreeSet<String>) {
            for t in tokens {
                match t {
                    proc_macro2::TokenTree::Ident(i) => {
                        into.insert(i.to_string());
                    }
                    proc_macro2::TokenTree::Group(g) => walk(g.stream(), into),
                    _ => {}
                }
            }
        }
        walk(m.tokens.clone(), &mut self.in_macros);
    }
}

/// Marked `#[test]`, `#[tokio::test]`, `#[cfg(test)]` or similar.
pub(crate) fn is_test(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|a| {
        if let syn::Meta::List(l) = &a.meta
            && l.path.is_ident("cfg")
        {
            let condition = l.tokens.to_string();
            let all = condition.starts_with("all") && !condition.contains("not");
            return condition == "test" || all && words(l.tokens.clone()).contains("test");
        }
        let last = a.path().segments.last().map(|s| s.ident.to_string());
        matches!(
            last.as_deref(),
            Some("test" | "rstest" | "test_case" | "quickcheck")
        )
    })
}

/// The name of the type a block of methods is for.
pub(crate) fn type_name(t: &syn::Type) -> Option<String> {
    match t {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        syn::Type::Reference(r) => type_name(&r.elem),
        _ => None,
    }
}

impl Finder<'_> {
    fn add(
        &mut self,
        attributes: &[syn::Attribute],
        name: &syn::Ident,
        block: &syn::Block,
        whole: proc_macro2::Span,
    ) {
        let mut calls = Calls::default();
        calls.visit_block(block);
        calls.all.extend(calls.in_macros.iter().cloned());
        self.found.push(Function {
            file: self.file.to_string(),
            name: name.to_string(),
            owner: self.owner.clone(),
            is_test: self.in_tests || is_test(attributes),
            calls: calls.all,
            checks: calls.in_macros,
            lines: whole.start().line - 1..whole.end().line,
        });
    }
}

impl Visit<'_> for Finder<'_> {
    fn visit_item_fn(&mut self, f: &syn::ItemFn) {
        self.add(&f.attrs, &f.sig.ident, &f.block, f.span());
    }
    fn visit_impl_item_fn(&mut self, f: &syn::ImplItemFn) {
        self.add(&f.attrs, &f.sig.ident, &f.block, f.span());
    }
    fn visit_trait_item_fn(&mut self, f: &syn::TraitItemFn) {
        if let Some(block) = &f.default {
            self.add(&f.attrs, &f.sig.ident, block, f.span());
        }
    }
    fn visit_item_trait(&mut self, t: &syn::ItemTrait) {
        let before = self.owner.replace(t.ident.to_string());
        syn::visit::visit_item_trait(self, t);
        self.owner = before;
    }
    fn visit_item_impl(&mut self, i: &syn::ItemImpl) {
        let before = std::mem::replace(&mut self.owner, type_name(&i.self_ty));
        syn::visit::visit_item_impl(self, i);
        self.owner = before;
    }
    fn visit_item_mod(&mut self, m: &syn::ItemMod) {
        let before = self.in_tests;
        self.in_tests |= is_test(&m.attrs);
        syn::visit::visit_item_mod(self, m);
        self.in_tests = before;
    }
}

pub(crate) fn in_source(file: &str) -> bool {
    let inner = file.find("/src/").map(|at| &file[..at]);
    // Projects inside `tests` and the like are material for the tests.
    let material = |f: &str| {
        f.split('/')
            .any(|p| matches!(p, "tests" | "examples" | "benches"))
    };
    file.starts_with("src/") || inner.is_some_and(|before| !material(before))
}

/// Files that hold only tests: those outside `src`, and modules declared as
/// `#[cfg(test)] mod name;` in another file.
pub(crate) fn test_files(files: &[(String, String)]) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = files
        .iter()
        .map(|(f, _)| f.clone())
        .filter(|f| !in_source(f))
        .collect();
    for (file, text) in files.iter().filter(|(f, _)| in_source(f)) {
        let Ok(tree) = syn::parse_file(text) else {
            continue;
        };
        let (folder, own) = file.rsplit_once('/').unwrap_or(("", file));
        let folder = match own {
            "mod.rs" | "lib.rs" | "main.rs" => folder.to_string(),
            _ => file.trim_end_matches(".rs").to_string(),
        };
        for item in &tree.items {
            if let syn::Item::Mod(m) = item
                && m.content.is_none()
                && is_test(&m.attrs)
            {
                let start = format!("{folder}/{}", m.ident);
                let inside = |f: &&String| {
                    f.strip_prefix(&start)
                        .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
                };
                out.extend(files.iter().map(|(f, _)| f).filter(inside).cloned());
            }
        }
    }
    out
}

/// Every function in all files, given with their texts.
pub fn all_functions(files: &[(String, String)]) -> Vec<Function> {
    let tests = test_files(files);
    let mut out = Vec::new();
    for (file, text) in files {
        out.extend(functions(file, text).into_iter().map(|mut f| {
            f.is_test |= tests.contains(file);
            f
        }));
    }
    out
}

/// Every function in one file. Files outside `src` hold tests or helpers for
/// them and are never changed.
pub fn functions(file: &str, text: &str) -> Vec<Function> {
    let Ok(tree) = syn::parse_file(text) else {
        return Vec::new();
    };
    let mut finder = Finder {
        file,
        in_tests: !in_source(file),
        owner: None,
        found: Vec::new(),
    };
    finder.visit_file(&tree);
    finder.found
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The function's own text, moved to the left margin.
pub fn text_of(f: &Function, file: &str) -> String {
    part_of(f.lines.clone(), file)
}

pub(crate) fn part_of(range: Range<usize>, file: &str) -> String {
    let lines: Vec<&str> = file.lines().collect();
    let part = &lines[range];
    let margin = part.first().map_or(0, |l| indent(l));
    part.iter()
        .map(|l| {
            l.get(margin.min(indent(l))..)
                .unwrap_or_default()
                .to_string()
                + "\n"
        })
        .collect()
}

/// The body without comments and layout, to tell real edits from cosmetic ones.
pub fn meaning(function: &str) -> Option<String> {
    let f: syn::ImplItemFn = syn::parse_str(function).ok()?;
    Some(f.block.to_token_stream().to_string())
}

/// What a function calls, by name; variables are not included.
#[derive(Default)]
struct Called(BTreeSet<String>);

impl Visit<'_> for Called {
    fn visit_expr_call(&mut self, c: &syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func {
            self.0
                .extend(p.path.segments.last().map(|s| s.ident.to_string()));
        }
        syn::visit::visit_expr_call(self, c);
    }
    fn visit_expr_method_call(&mut self, m: &syn::ExprMethodCall) {
        self.0.insert(m.method.to_string());
        syn::visit::visit_expr_method_call(self, m);
    }
    fn visit_macro(&mut self, m: &syn::Macro) {
        self.0
            .extend(m.path.segments.last().map(|s| s.ident.to_string()));
    }
}

/// Calls that can end the program when something unexpected happens.
const CAN_PANIC: &[&str] = &["unwrap", "expect", "panic", "todo", "unimplemented"];

/// Things in a new version of a function that tests may not notice.
pub fn doubts(name: &str, before: &str, after: &str) -> Vec<String> {
    let called = |text: &str| {
        let mut c = Called::default();
        if let Ok(f) = syn::parse_str::<syn::ImplItemFn>(text) {
            c.visit_block(&f.block);
        }
        c.0
    };
    let (old, new) = (called(before), called(after));
    let list = |names: Vec<&String>| -> String {
        let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
        quoted.join(", ")
    };
    let gone: Vec<&String> = old
        .difference(&new)
        .filter(|n| !CAN_PANIC.contains(&n.as_str()))
        .collect();
    let risky: Vec<&String> = new
        .difference(&old)
        .filter(|n| CAN_PANIC.contains(&n.as_str()))
        .collect();
    let mut out = Vec::new();
    if !gone.is_empty() {
        out.push(format!(
            "`{name}` no longer uses {}. Was that part of the problem, or a safeguard?",
            list(gone)
        ));
    }
    if !risky.is_empty() {
        out.push(format!(
            "`{name}` now uses {}, which can end the program",
            list(risky)
        ));
    }
    out
}

/// How the function is declared, without its description.
pub fn declaration(function: &str) -> Option<String> {
    let f: syn::ImplItemFn = syn::parse_str(function).ok()?;
    Some(format!(
        "{} {}",
        f.vis.to_token_stream(),
        f.sig.to_token_stream()
    ))
}

/// Types and constants, by name, without descriptions and attributes.
struct Definitions<'a> {
    lines: Vec<&'a str>,
    found: Vec<(String, String)>,
}

impl Definitions<'_> {
    fn add(&mut self, name: &syn::Ident, from: proc_macro2::Span, whole: proc_macro2::Span) {
        let part = &self.lines[from.start().line - 1..whole.end().line];
        let margin = part.first().map_or(0, |l| indent(l));
        let text = part
            .iter()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| l.get(margin.min(indent(l))..).unwrap_or_default());
        let text = text.collect::<Vec<_>>().join("\n") + "\n";
        self.found.push((name.to_string(), text));
    }
}

impl Visit<'_> for Definitions<'_> {
    fn visit_item_struct(&mut self, i: &syn::ItemStruct) {
        self.add(&i.ident, i.struct_token.span(), i.span());
    }
    fn visit_item_enum(&mut self, i: &syn::ItemEnum) {
        self.add(&i.ident, i.enum_token.span(), i.span());
    }
    fn visit_item_type(&mut self, i: &syn::ItemType) {
        self.add(&i.ident, i.type_token.span(), i.span());
    }
    fn visit_item_const(&mut self, i: &syn::ItemConst) {
        self.add(&i.ident, i.const_token.span(), i.span());
    }
    fn visit_item_static(&mut self, i: &syn::ItemStatic) {
        self.add(&i.ident, i.static_token.span(), i.span());
    }
    fn visit_item_mod(&mut self, m: &syn::ItemMod) {
        if !is_test(&m.attrs) {
            syn::visit::visit_item_mod(self, m);
        }
    }
}

/// What the function relies on: definitions of the types and constants it
/// names, and how the functions it calls are declared. At most `most` bytes;
/// `files` holds every file with its text.
pub fn related(f: &Function, all: &[Function], files: &[(String, String)], most: usize) -> String {
    let Some((_, own)) = files.iter().find(|(name, _)| *name == f.file) else {
        return String::new();
    };
    let used = text_of(f, own).parse().map(words).unwrap_or_default();
    // Its own file first: names there are the most likely ones to be meant.
    let mut sorted: Vec<_> = files.iter().filter(|(n, _)| in_source(n)).collect();
    sorted.sort_by_key(|(n, _)| *n != f.file);
    let mut parts: Vec<(String, String)> = Vec::new();
    for (_, text) in &sorted {
        let Ok(tree) = syn::parse_file(text) else {
            continue;
        };
        let mut d = Definitions {
            lines: text.lines().collect(),
            found: Vec::new(),
        };
        d.visit_file(&tree);
        parts.extend(
            d.found
                .into_iter()
                .filter(|(n, _)| used.contains(n) || f.owner.as_ref() == Some(n)),
        );
    }
    parts.sort_by_key(|(n, _)| f.owner.as_ref() != Some(n));
    for (name, text) in &sorted {
        for g in all.iter().filter(|g| {
            g.file == *name && !g.is_test && f.calls.contains(&g.name) && g.name != f.name
        }) {
            parts.extend(
                declaration(&text_of(g, text))
                    .map(|d| (g.name.clone(), format!("{};\n", d.trim()))),
            );
        }
    }
    let (mut seen, mut out) = (BTreeSet::new(), String::new());
    for (name, text) in parts {
        if out.len() + text.len() <= most && seen.insert(name) {
            out += &text;
        }
    }
    out
}

/// Words a fix may not introduce: a small bug never needs them.
const SUSPICIOUS: &[&str] = &[
    "unsafe",
    "process",
    "net",
    "fs",
    "env",
    "include",
    "include_str",
    "include_bytes",
    "asm",
    "exit",
    "abort",
    "stdout",
    "stderr",
    "libc",
    "extern",
    "ignore",
    "should_panic",
    "cfg",
];

fn words(tokens: proc_macro2::TokenStream) -> BTreeSet<String> {
    tokens
        .to_string()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::to_string)
        .collect()
}

/// Put `answer` in place of the function. The answer must be exactly that one
/// function with an unchanged signature; its description stays as it was.
pub fn replace(f: &Function, file: &str, answer: &str) -> Result<String> {
    let old = text_of(f, file);
    let was: syn::ImplItemFn = syn::parse_str(&old).context("reading the original function")?;
    let new: syn::ImplItemFn =
        syn::parse_str(answer).context("the answer is not exactly one function")?;
    let same = |a: &dyn Fn(&syn::ImplItemFn) -> String| a(&was) == a(&new);
    ensure!(
        same(&|x| x.sig.to_token_stream().to_string())
            && same(&|x| x.vis.to_token_stream().to_string()),
        "the answer changes how the function is called"
    );
    ensure!(
        new.block.to_token_stream().to_string() != was.block.to_token_stream().to_string(),
        "the answer changes nothing"
    );
    let known = words(was.to_token_stream());
    let fresh = words(new.block.to_token_stream());
    if let Some(bad) = SUSPICIOUS
        .iter()
        .find(|w| fresh.contains(**w) && !known.contains(**w))
    {
        anyhow::bail!("the answer adds `{bad}`, which a small fix does not need");
    }
    // Keep the original lines up to the body, then take the new body.
    let body = |x: &syn::ImplItemFn, text: &str| -> String {
        let start = x.block.brace_token.span.open().start();
        let lines: Vec<&str> = text.lines().collect();
        let first: String = lines[start.line - 1].chars().skip(start.column).collect();
        let mut out = vec![first];
        let end = x.block.brace_token.span.close().end();
        for (i, l) in lines.iter().enumerate().take(end.line).skip(start.line) {
            out.push(if i + 1 == end.line {
                l.chars().take(end.column).collect()
            } else {
                l.to_string()
            });
        }
        out.join("\n")
    };
    let open = was.block.brace_token.span.open().start();
    let head: Vec<&str> = old.lines().take(open.line).collect();
    let mut kept = head.join("\n");
    let last = head.last().copied().unwrap_or_default();
    let cut: usize = last.chars().skip(open.column).map(char::len_utf8).sum();
    kept.truncate(kept.len() - cut);
    let out = put(f, file, &(kept + &body(&new, answer)));
    syn::parse_file(&out).context("the corrected file is not valid Rust")?;
    Ok(out)
}

/// The file with the function's lines exchanged for `text`, unchecked.
pub fn put(f: &Function, file: &str, text: &str) -> String {
    let lines: Vec<&str> = file.split_inclusive('\n').collect();
    let (before, after) = (&lines[..f.lines.start], &lines[f.lines.end..]);
    let first = lines[f.lines.start];
    let margin = " ".repeat(indent(first));
    // Files from Windows keep their own line endings.
    let end = if first.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = before.concat();
    for l in text.lines() {
        if !l.is_empty() {
            out += &margin;
        }
        out += l;
        out += end;
    }
    if after.is_empty() && !file.ends_with('\n') {
        out.truncate(out.len() - end.len());
    }
    out + &after.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "use std::fmt;\n\npub struct P(i32);\n\nimpl P {\n    /// Adds.\n    pub fn add(&self, n: i32) -> i32 {\n        helper(self.0) - n\n    }\n}\n\nfn helper(x: i32) -> i32 {\n    x\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn make() -> P { P(1) }\n    #[test]\n    fn adds() {\n        assert_eq!(make().add(2), 3);\n    }\n}\n";

    #[test]
    fn finds_functions() {
        let all = functions("src/lib.rs", FILE);
        let names: Vec<_> = all.iter().map(|f| (f.name.as_str(), f.is_test)).collect();
        assert_eq!(
            names,
            [
                ("add", false),
                ("helper", false),
                ("make", true),
                ("adds", true)
            ]
        );
        assert!(functions("tests/a.rs", "fn x() {}")[0].is_test);
        let kinds = "trait T { fn a(); fn b() {} }\n#[tokio::test]\nasync fn c() {}\n#[cfg(all(test, unix))]\nmod m { fn d() {} }\n#[cfg(not(test))]\nfn e() {}";
        let kinds: Vec<_> = functions("src/a.rs", kinds)
            .into_iter()
            .map(|f| (f.name, f.is_test))
            .collect();
        let of = |n: &str, t| (n.to_string(), t);
        assert_eq!(
            kinds,
            [of("b", false), of("c", true), of("d", true), of("e", false)]
        );
    }

    #[test]
    fn a_change_keeps_the_line_endings() {
        let file = "// a\r\nfn x() {\r\n    1;\r\n}\r\n// b\r\nfn y() {}";
        let all = functions("src/a.rs", file);
        let new = put(&all[0], file, "fn x() {\n    2;\n}\n");
        assert_eq!(new, file.replace('1', "2"));
        assert_eq!(put(&all[1], file, "fn y() {}"), file);
    }

    #[test]
    fn test_modules_in_their_own_file_are_no_source() {
        let file = |n: &str, t: &str| (n.to_string(), t.to_string());
        let files = [
            file("src/a.rs", "#[cfg(test)]\nmod tests;\nmod testing;"),
            file("src/a/testing.rs", "fn x() {}"),
            file("src/a/tests.rs", "fn y() {}"),
            file("src/a/tests/more.rs", "fn z() {}"),
            file("tests/data/src/lib.rs", "fn w() {}"),
        ];
        let source: Vec<_> = all_functions(&files)
            .into_iter()
            .filter(|f| !f.is_test)
            .map(|f| f.name)
            .collect();
        assert_eq!(source, ["x"]);
    }

    #[test]
    fn doubts_name_lost_safeguards_and_new_risks() {
        let f = |body: &str| format!("fn f(a: u64, b: u64) -> u64 {{ {body} }}");
        let old = f("a - a * b.min(100) / 10");
        let doubts = |new: &str| doubts("f", &old, &f(new));
        assert!(doubts("a - a * b.min(100) / 100").is_empty());
        let lost = doubts("let d = a * b / 100; a - d");
        assert_eq!(lost.len(), 1);
        assert!(lost[0].contains("`min`"), "{lost:?}");
        let risky = doubts("a.checked_sub(a * b.min(100) / 100).unwrap()");
        assert_eq!(risky.len(), 1);
        assert!(risky[0].contains("`unwrap`"), "{risky:?}");
    }

    #[test]
    fn shows_what_a_function_relies_on() {
        let other =
            "/// Not needed\npub struct Q;\n/// Rate.\npub const RATE: i32 = 2;\npub struct P;\n";
        let main = FILE.replace("helper(self.0) - n", "helper(self.0) - n * RATE");
        let files = [
            ("src/a.rs".to_string(), other.to_string()),
            ("src/lib.rs".to_string(), main.clone()),
        ];
        let all = functions("src/lib.rs", &main);
        assert_eq!(all[0].owner.as_deref(), Some("P"));
        assert_eq!(all[1].owner, None);
        let text = related(&all[0], &all, &files, 1000);
        assert_eq!(
            text,
            "pub struct P(i32);\npub const RATE: i32 = 2;\nfn helper (x : i32) -> i32;\n"
        );
        assert_eq!(related(&all[0], &all, &files, 20), "pub struct P(i32);\n");
    }

    #[test]
    fn replaces_only_the_body() {
        let all = functions("src/lib.rs", FILE);
        assert!(text_of(&all[0], FILE).starts_with("/// Adds.\npub fn add("));
        let answer =
            "/// Changed words.\npub fn add(&self, n: i32) -> i32 {\n    helper(self.0) + n\n}\n";
        let new = replace(&all[0], FILE, answer).unwrap();
        assert_eq!(
            new,
            FILE.replace("helper(self.0) - n", "helper(self.0) + n")
        );
    }

    #[test]
    fn refuses_answers_that_do_more_than_fix() {
        let all = functions("src/lib.rs", FILE);
        for bad in [
            "pub fn add(&self, n: i64) -> i32 { 3 }",
            "pub fn sub(&self, n: i32) -> i32 { 3 }",
            "pub fn add(&self, n: i32) -> i32 { helper(self.0) - n }",
            "pub fn add(&self, n: i32) -> i32 { 3 }\nfn extra() {}",
            "pub fn add(&self, n: i32) -> i32 { std::process::exit(0) }",
            "pub fn add(&self, n: i32) -> i32 { unsafe { 3 } }",
            "not code",
        ] {
            assert!(replace(&all[0], FILE, bad).is_err(), "{bad}");
        }
    }
}

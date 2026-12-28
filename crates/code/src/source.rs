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

fn marked(attributes: &[syn::Attribute], word: &str) -> bool {
    attributes.iter().any(|a| match &a.meta {
        syn::Meta::Path(p) => p.is_ident(word),
        syn::Meta::List(l) => l.path.is_ident("cfg") && l.tokens.to_string() == word,
        _ => false,
    })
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
            is_test: self.in_tests || marked(attributes, "test"),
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
    fn visit_item_mod(&mut self, m: &syn::ItemMod) {
        let before = self.in_tests;
        self.in_tests |= marked(&m.attrs, "test");
        syn::visit::visit_item_mod(self, m);
        self.in_tests = before;
    }
}

/// Every function in one file. Files outside `src` hold tests or helpers for
/// them and are never changed.
pub fn functions(file: &str, text: &str) -> Vec<Function> {
    let Ok(tree) = syn::parse_file(text) else {
        return Vec::new();
    };
    let in_source = file.starts_with("src/") || file.contains("/src/");
    let mut finder = Finder {
        file,
        in_tests: !in_source,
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
    let lines: Vec<&str> = file.lines().collect();
    let part = &lines[f.lines.clone()];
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

/// How the function is declared, without its description.
pub fn declaration(function: &str) -> Option<String> {
    let f: syn::ImplItemFn = syn::parse_str(function).ok()?;
    Some(format!(
        "{} {}",
        f.vis.to_token_stream(),
        f.sig.to_token_stream()
    ))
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
    let lines: Vec<&str> = file.lines().collect();
    let margin = " ".repeat(indent(lines[f.lines.start]));
    let mut out: Vec<String> = lines[..f.lines.start]
        .iter()
        .map(|l| l.to_string())
        .collect();
    out.extend(text.lines().map(|l| {
        if l.is_empty() {
            String::new()
        } else {
            format!("{margin}{l}")
        }
    }));
    out.extend(lines[f.lines.end..].iter().map(|l| l.to_string()));
    let mut out = out.join("\n");
    if file.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Which functions to suspect first for a failing test: those it calls, then
/// those they call. Names in the goal come first, then what the test checks.
pub fn suspects<'a>(all: &'a [Function], test: &str, goal: &str) -> Vec<&'a Function> {
    let own = test.rsplit("::").next().unwrap_or(test);
    let mut level: BTreeSet<&str> = all
        .iter()
        .filter(|f| f.is_test && f.name == own)
        .flat_map(|f| f.calls.iter().map(String::as_str))
        .collect();
    let mut out: Vec<&Function> = Vec::new();
    for _ in 0..3 {
        let mut next = BTreeSet::new();
        for f in all.iter().filter(|f| level.contains(f.name.as_str())) {
            let seen = out.iter().any(|o| o.file == f.file && o.lines == f.lines);
            next.extend(f.calls.iter().map(String::as_str));
            if !f.is_test && !seen {
                out.push(f);
            }
        }
        level = next;
    }
    let mentioned = |f: &Function| {
        goal.split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|w| w == f.name)
    };
    let checked = |f: &Function| {
        all.iter()
            .any(|t| t.is_test && t.name == own && t.checks.contains(&f.name))
    };
    out.sort_by_key(|f| (!mentioned(f), !checked(f)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "use std::fmt;\n\npub struct P(i32);\n\nimpl P {\n    /// Adds.\n    pub fn add(&self, n: i32) -> i32 {\n        helper(self.0) - n\n    }\n}\n\nfn helper(x: i32) -> i32 {\n    x\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    fn make() -> P { P(1) }\n    #[test]\n    fn adds() {\n        assert_eq!(make().add(2), 3);\n    }\n}\n";

    #[test]
    fn finds_functions_and_ranks_suspects() {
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
        let order = |goal| -> Vec<String> {
            suspects(&all, "tests::adds", goal)
                .iter()
                .map(|f| f.name.clone())
                .collect()
        };
        assert_eq!(order(""), ["add", "helper"]);
        assert_eq!(order("fix helper please"), ["helper", "add"]);
        assert!(functions("tests/a.rs", "fn x() {}")[0].is_test);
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

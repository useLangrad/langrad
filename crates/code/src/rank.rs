//! Decides which functions to try first for the failing tests. It follows
//! calls by name through the source, without building anything, and reads
//! what the tests printed. All of it is a guess: names can be shared.

use crate::{
    project::{Place, TestRun},
    source::{self, Function},
};
use proc_macro2::{Spacing, TokenStream, TokenTree};
use quote::ToTokens;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
};
use syn::{Token, parse::Parser, punctuated::Punctuated, spanned::Spanned, visit, visit::Visit};

type Words = BTreeSet<String>;
type Files = [(String, String)];

/// How sure it is that one more call still leads to the bug
const PER_CALL: f64 = 0.85;
const MOST_CALLS: usize = 10;

pub struct Suspect {
    pub function: Function,
    /// The failing test that leads to it most directly
    pub test: String,
    pub test_code: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// `name(..)`, `a::name(..)`, or the name handed on as a value
    Plain,
    Method,
    /// Not written as a call: `a + b`, `x.parse()`, `{}` in a text
    Hidden,
}

#[derive(Clone, Debug)]
struct Call {
    name: String,
    /// What stands before `::`, or `Self` for a method of `self`
    of: Option<String>,
    kind: Kind,
    line: usize,
}

/// A function, a macro, or the use of a macro outside functions.
#[derive(Default)]
struct Node {
    file: String,
    name: String,
    /// Modules and name, as the test program prints them
    path: String,
    owner: Option<String>,
    /// The trait it belongs to
    of_trait: Option<String>,
    lines: Range<usize>,
    is_test: bool,
    /// Written by a macro, so the type it belongs to is not known
    made: bool,
    function: Option<usize>,
    calls: Vec<Call>,
    /// Types it names, and those in what it returns
    types: Words,
    gives: Words,
    words: Words,
    texts: Vec<String>,
    /// Its statements: lines and the words in them
    parts: Vec<(Range<usize>, Words)>,
    size: usize,
}

fn is_type(word: &str) -> bool {
    word.starts_with(|c: char| c.is_uppercase())
        && !matches!(word, "Self" | "Some" | "None" | "Ok" | "Err")
}

fn lines_of(span: proc_macro2::Span) -> Range<usize> {
    span.start().line - 1..span.end().line
}

fn words_and_texts(tokens: TokenStream, words: &mut Words, texts: &mut Vec<String>) -> usize {
    let mut size = 0;
    for t in tokens {
        size += 1;
        match t {
            TokenTree::Ident(i) => {
                words.insert(i.to_string());
            }
            TokenTree::Group(g) => size += words_and_texts(g.stream(), words, texts),
            TokenTree::Literal(l) => {
                if let Ok(s) = syn::parse_str::<syn::LitStr>(&l.to_string()) {
                    // Only the fixed pieces between `{}` are printed as they are.
                    texts.extend(
                        s.value()
                            .split(['{', '}'])
                            .map(|p| p.trim().to_string())
                            .filter(|p| p.len() >= 5),
                    );
                }
            }
            TokenTree::Punct(_) => {}
        }
    }
    size
}

/// Traits that these methods use without naming them
fn behind(method: &str) -> &'static [&'static str] {
    match method {
        "to_string" => &["fmt"],
        "parse" => &["from_str"],
        "into" => &["from"],
        "try_into" => &["try_from"],
        "sort" | "sort_unstable" | "max" | "min" | "binary_search" => &["cmp", "partial_cmp"],
        "contains" | "dedup" => &["eq"],
        "collect" | "map" | "filter" | "filter_map" | "take" | "skip" | "zip" | "chain"
        | "enumerate" | "count" | "last" | "nth" | "fold" | "sum" | "for_each" | "all" | "any"
        | "extend" => &["next"],
        _ => &[],
    }
}

/// Methods that nearly always belong to the standard library
fn is_common(method: &str) -> bool {
    const COMMON: &str = " len get push pop iter next map insert remove clone new default from into contains is_empty \
        as_str as_ref as_bytes to_string split join find first last take replace min max extend clear \
        get_mut iter_mut write read lines chars trim parse eq cmp count position filter fold sum and_then \
        unwrap_or ok_or map_err to_vec sort ";
    COMMON.contains(&format!(" {method} "))
}

#[derive(Default)]
struct Calls {
    found: Vec<Call>,
    /// Variables, which can be named like functions
    bound: Words,
    parts: Vec<(Range<usize>, Words)>,
    depth: usize,
}

impl Calls {
    fn add(&mut self, name: &str, of: Option<String>, kind: Kind, span: proc_macro2::Span) {
        self.found.push(Call {
            name: name.to_string(),
            of,
            kind,
            line: span.start().line,
        });
    }

    fn hidden(&mut self, names: &[&str], span: proc_macro2::Span) {
        for n in names {
            self.add(n, None, Kind::Hidden, span);
        }
    }

    fn path(&mut self, path: &syn::Path) {
        let before = path.segments.iter().rev().nth(1);
        if let Some(last) = path.segments.last() {
            let of = before.map(|s| s.ident.to_string());
            self.add(&last.ident.to_string(), of, Kind::Plain, last.span());
        }
    }

    /// Calls among tokens that are no complete Rust, as in most macros.
    fn loose(&mut self, tokens: TokenStream) {
        let all: Vec<TokenTree> = tokens.into_iter().collect();
        let punct =
            |i: usize, c: char| matches!(all.get(i), Some(TokenTree::Punct(p)) if p.as_char() == c);
        for (i, t) in all.iter().enumerate() {
            match t {
                TokenTree::Group(g) => self.loose(g.stream()),
                TokenTree::Ident(name) => {
                    let name = name.to_string();
                    if i > 0 && punct(i - 1, '.') {
                        self.hidden(behind(&name), t.span());
                        self.add(&name, None, Kind::Method, t.span());
                    } else if punct(i + 1, '!') {
                        self.add(&format!("{name}!"), None, Kind::Plain, t.span());
                    } else if !(punct(i + 1, ':') && punct(i + 2, ':')) {
                        let of = (i > 2 && punct(i - 1, ':') && punct(i - 2, ':'))
                            .then(|| all[i - 3].to_string());
                        self.add(&name, of, Kind::Plain, t.span());
                    }
                }
                _ => {}
            }
        }
    }
}

impl<'a> Visit<'a> for Calls {
    fn visit_pat_ident(&mut self, p: &'a syn::PatIdent) {
        self.bound.insert(p.ident.to_string());
        visit::visit_pat_ident(self, p);
    }
    fn visit_expr_path(&mut self, p: &'a syn::ExprPath) {
        self.path(&p.path);
        visit::visit_expr_path(self, p);
    }
    fn visit_expr_method_call(&mut self, m: &'a syn::ExprMethodCall) {
        let name = m.method.to_string();
        let own = matches!(&*m.receiver, syn::Expr::Path(p) if p.path.is_ident("self"));
        self.hidden(behind(&name), m.method.span());
        self.add(
            &name,
            own.then(|| "Self".into()),
            Kind::Method,
            m.method.span(),
        );
        visit::visit_expr_method_call(self, m);
    }
    fn visit_expr_binary(&mut self, b: &'a syn::ExprBinary) {
        use syn::BinOp::*;
        let names: &[&str] = match b.op {
            Add(_) => &["add"],
            Sub(_) => &["sub"],
            Mul(_) => &["mul"],
            Div(_) => &["div"],
            Rem(_) => &["rem"],
            AddAssign(_) => &["add_assign"],
            SubAssign(_) => &["sub_assign"],
            MulAssign(_) => &["mul_assign"],
            DivAssign(_) => &["div_assign"],
            BitAnd(_) => &["bitand"],
            BitOr(_) => &["bitor"],
            BitXor(_) => &["bitxor"],
            Shl(_) => &["shl"],
            Shr(_) => &["shr"],
            Eq(_) | Ne(_) => &["eq"],
            Lt(_) | Le(_) | Gt(_) | Ge(_) => &["partial_cmp", "cmp"],
            _ => &[],
        };
        self.hidden(names, b.op.span());
        visit::visit_expr_binary(self, b);
    }
    fn visit_expr_unary(&mut self, u: &'a syn::ExprUnary) {
        self.hidden(
            match u.op {
                syn::UnOp::Deref(_) => &["deref"],
                syn::UnOp::Not(_) => &["not"],
                _ => &["neg"],
            },
            u.span(),
        );
        visit::visit_expr_unary(self, u);
    }
    fn visit_expr_index(&mut self, i: &'a syn::ExprIndex) {
        self.hidden(&["index", "index_mut"], i.span());
        visit::visit_expr_index(self, i);
    }
    fn visit_expr_try(&mut self, t: &'a syn::ExprTry) {
        self.hidden(&["from"], t.question_token.span());
        visit::visit_expr_try(self, t);
    }
    fn visit_expr_for_loop(&mut self, f: &'a syn::ExprForLoop) {
        self.hidden(&["next", "into_iter"], f.expr.span());
        visit::visit_expr_for_loop(self, f);
    }
    fn visit_macro(&mut self, m: &'a syn::Macro) {
        let Some(name) = m.path.segments.last().map(|s| s.ident.to_string()) else {
            return;
        };
        match name.as_str() {
            "assert_eq" | "assert_ne" => self.hidden(&["eq"], m.span()),
            "format" | "write" | "writeln" | "print" | "println" | "panic" => {
                self.hidden(&["fmt"], m.span())
            }
            _ => {}
        }
        self.add(&format!("{name}!"), None, Kind::Plain, m.span());
        match Punctuated::<syn::Expr, Token![,]>::parse_terminated.parse2(m.tokens.clone()) {
            // The parsed copy lives shorter than `'a`, so it gets its own visit.
            Ok(all) => {
                let mut inner = Calls {
                    depth: 1,
                    ..Calls::default()
                };
                all.iter().for_each(|e| inner.visit_expr(e));
                self.found.extend(inner.found);
                self.bound.extend(inner.bound);
            }
            Err(_) => self.loose(m.tokens.clone()),
        }
    }
    fn visit_block(&mut self, b: &'a syn::Block) {
        self.depth += 1;
        if self.depth == 1 {
            for s in &b.stmts {
                let mut words = Words::new();
                words_and_texts(s.to_token_stream(), &mut words, &mut Vec::new());
                self.parts.push((lines_of(s.span()), words));
            }
        }
        visit::visit_block(self, b);
        self.depth -= 1;
    }
}

/// What all files together say
#[derive(Default)]
struct Project {
    nodes: Vec<Node>,
    by_name: HashMap<String, Vec<usize>>,
    /// Types named inside each type
    fields: HashMap<String, Words>,
    /// Traits written in the project
    traits: Words,
    /// file and name there -> what stands before it, and its own name
    imports: HashMap<(String, String), (String, String)>,
    /// The same for names passed on with `pub use`
    exports: HashMap<String, Vec<(String, String)>>,
}

struct Reader<'a> {
    file: &'a str,
    modules: Vec<String>,
    in_tests: bool,
    owner: Option<String>,
    of_trait: Option<String>,
    into: &'a mut Project,
}

/// The modules a file stands for, as in `a::b` for `src/a/b.rs`.
fn modules(file: &str) -> Vec<String> {
    let inner = match file.rfind("src/").filter(|_| source::in_source(file)) {
        Some(at) => &file[at + 4..],
        None => match file.rfind("tests/") {
            Some(at) if file[at + 6..].contains('/') => &file[at + 6..],
            _ => return Vec::new(),
        },
    };
    let mut out: Vec<String> = inner
        .trim_end_matches(".rs")
        .split('/')
        .map(str::to_string)
        .collect();
    if matches!(out.last().map(String::as_str), Some("mod" | "lib" | "main")) {
        out.pop();
    }
    out
}

impl Reader<'_> {
    fn node(&self, name: &str, whole: proc_macro2::Span) -> Node {
        let mut path = self.modules.clone();
        path.push(name.to_string());
        Node {
            file: self.file.to_string(),
            name: name.to_string(),
            path: path.join("::"),
            owner: self.owner.clone(),
            of_trait: self.of_trait.clone(),
            lines: lines_of(whole),
            is_test: self.in_tests,
            ..Node::default()
        }
    }

    fn function(
        &mut self,
        attributes: &[syn::Attribute],
        sig: &syn::Signature,
        block: &syn::Block,
        whole: proc_macro2::Span,
    ) {
        let mut calls = Calls::default();
        calls.visit_signature(sig);
        calls.visit_block(block);
        let mut n = self.node(&sig.ident.to_string(), whole);
        n.is_test |= source::is_test(attributes);
        let bound = &calls.bound;
        calls
            .found
            .retain(|c| !(c.kind == Kind::Plain && c.of.is_none() && bound.contains(&c.name)));
        (n.calls, n.parts) = (calls.found, calls.parts);
        n.size = words_and_texts(block.to_token_stream(), &mut n.words, &mut n.texts);
        n.types = n.words.iter().filter(|w| is_type(w)).cloned().collect();
        let mut words = Words::new();
        words_and_texts(sig.to_token_stream(), &mut words, &mut Vec::new());
        n.types.extend(words.into_iter().filter(|w| is_type(w)));
        if let syn::ReturnType::Type(_, t) = &sig.output {
            let mut words = Words::new();
            words_and_texts(t.to_token_stream(), &mut words, &mut Vec::new());
            if words.contains("Self") {
                n.gives.extend(self.owner.clone());
            }
            n.gives.extend(words.into_iter().filter(|w| is_type(w)));
        }
        self.into.nodes.push(n);
    }

    fn uses(&mut self, tree: &syn::UseTree, before: &str, public: bool) {
        let (name, real) = match tree {
            syn::UseTree::Path(p) => return self.uses(&p.tree, &p.ident.to_string(), public),
            syn::UseTree::Group(g) => {
                return g.items.iter().for_each(|t| self.uses(t, before, public));
            }
            syn::UseTree::Glob(_) => return,
            syn::UseTree::Name(n) => (n.ident.to_string(), n.ident.to_string()),
            syn::UseTree::Rename(r) => (r.rename.to_string(), r.ident.to_string()),
        };
        let from = (before.to_string(), real);
        if public {
            let all = self.into.exports.entry(name.clone()).or_default();
            all.push(from.clone());
        }
        self.into
            .imports
            .insert((self.file.to_string(), name), from);
    }

    fn definition(&mut self, name: &syn::Ident, tokens: TokenStream) {
        let mut words = Words::new();
        words_and_texts(tokens, &mut words, &mut Vec::new());
        let fields = self.into.fields.entry(name.to_string()).or_default();
        fields.extend(words.into_iter().filter(|w| is_type(w)));
    }
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        self.function(&f.attrs, &f.sig, &f.block, f.span());
    }
    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        self.function(&f.attrs, &f.sig, &f.block, f.span());
    }
    fn visit_trait_item_fn(&mut self, f: &'a syn::TraitItemFn) {
        if let Some(block) = &f.default {
            self.function(&f.attrs, &f.sig, block, f.span());
        }
    }
    fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
        self.owner = source::type_name(&i.self_ty);
        self.of_trait = i
            .trait_
            .as_ref()
            .and_then(|(_, p, _)| Some(p.segments.last()?.ident.to_string()));
        visit::visit_item_impl(self, i);
        (self.owner, self.of_trait) = (None, None);
    }
    fn visit_item_trait(&mut self, t: &'a syn::ItemTrait) {
        self.into.traits.insert(t.ident.to_string());
        self.owner = Some(t.ident.to_string());
        self.of_trait = self.owner.clone();
        visit::visit_item_trait(self, t);
        (self.owner, self.of_trait) = (None, None);
    }
    fn visit_item_struct(&mut self, i: &'a syn::ItemStruct) {
        self.definition(&i.ident, i.fields.to_token_stream());
    }
    fn visit_item_enum(&mut self, i: &'a syn::ItemEnum) {
        self.definition(&i.ident, i.variants.to_token_stream());
    }
    fn visit_item_type(&mut self, i: &'a syn::ItemType) {
        self.definition(&i.ident, i.ty.to_token_stream());
    }
    fn visit_item_use(&mut self, u: &'a syn::ItemUse) {
        self.uses(
            &u.tree,
            "crate",
            !matches!(u.vis, syn::Visibility::Inherited),
        );
    }
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        let before = self.in_tests;
        self.in_tests |= source::is_test(&m.attrs);
        self.modules.push(m.ident.to_string());
        visit::visit_item_mod(self, m);
        self.modules.pop();
        self.in_tests = before;
    }
    fn visit_item_macro(&mut self, m: &'a syn::ItemMacro) {
        let mut calls = Calls::default();
        calls.loose(m.mac.tokens.clone());
        let name = match (&m.ident, m.mac.path.segments.last()) {
            (Some(i), _) => format!("{i}!"),
            // What a macro is given can be called from what it writes.
            (None, Some(s)) => {
                calls.add(&format!("{}!", s.ident), None, Kind::Plain, m.span());
                format!("{}!()", s.ident)
            }
            _ => return,
        };
        let mut n = self.node(&name, m.span());
        words_and_texts(m.mac.tokens.clone(), &mut n.words, &mut n.texts);
        n.types = n.words.iter().filter(|w| is_type(w)).cloned().collect();
        n.calls = calls.found;
        if m.ident.is_some() {
            for written in functions_in(m.mac.tokens.clone()) {
                let mut f = self.node(&written, m.span());
                (f.made, f.calls, f.types) = (true, n.calls.clone(), n.types.clone());
                f.calls.push(Call {
                    name: format!("{name}()"),
                    of: None,
                    kind: Kind::Plain,
                    line: f.lines.start,
                });
                self.into.nodes.push(f);
            }
        }
        self.into.nodes.push(n);
    }
}

/// Names after `fn` anywhere in the tokens.
fn functions_in(tokens: TokenStream) -> Words {
    let (mut out, mut after_fn) = (Words::new(), false);
    for t in tokens {
        match t {
            TokenTree::Ident(i) => {
                if after_fn {
                    out.insert(i.to_string());
                }
                after_fn = i == "fn";
            }
            TokenTree::Group(g) => out.extend(functions_in(g.stream())),
            TokenTree::Punct(p) => after_fn &= p.spacing() == Spacing::Joint,
            TokenTree::Literal(_) => {}
        }
    }
    out
}

impl Project {
    fn read(files: &Files, all: &[Function]) -> Self {
        let mut project = Self::default();
        let test_files = source::test_files(files);
        for (file, text) in files {
            let Ok(tree) = syn::parse_file(text) else {
                continue;
            };
            let mut reader = Reader {
                file,
                modules: modules(file),
                in_tests: test_files.contains(file),
                owner: None,
                of_trait: None,
                into: &mut project,
            };
            reader.visit_file(&tree);
        }
        for (i, f) in all.iter().enumerate().filter(|(_, f)| !f.is_test) {
            let same = |n: &&mut Node| {
                n.file == f.file && n.lines == f.lines && n.name == f.name && !n.is_test
            };
            if let Some(n) = project.nodes.iter_mut().find(same) {
                n.function = Some(i);
            }
        }
        for (i, n) in project.nodes.iter().enumerate() {
            project.by_name.entry(n.name.clone()).or_default().push(i);
        }
        project
    }

    /// Types that values in this function can have.
    fn seen(&self, n: &Node) -> Words {
        let mut out = n.types.clone();
        out.extend(n.owner.clone());
        for c in n.calls.iter().filter(|c| c.kind != Kind::Hidden) {
            for i in self.by_name.get(&c.name).into_iter().flatten() {
                let t = &self.nodes[*i];
                // `Stack::new` says nothing about what `Ring::new` gives.
                if c.of
                    .as_deref()
                    .is_none_or(|q| !is_type(q) || t.owner.as_deref() == Some(q))
                {
                    out.extend(t.gives.iter().cloned());
                }
            }
        }
        let inner: Vec<&Words> = out.iter().filter_map(|t| self.fields.get(t)).collect();
        let inner: Words = inner.into_iter().flatten().cloned().collect();
        out.extend(inner);
        out
    }

    /// Functions a call may mean, and how likely that is.
    fn targets(&self, n: &Node, call: &Call, seen: &Words) -> Vec<(usize, f64)> {
        let mut name = call.name.clone();
        let mut of = match call.of.as_deref() {
            Some("Self") => n.owner.clone(),
            _ => call.of.clone(),
        };
        let find = |name: &str, fits: &dyn Fn(&Node) -> bool| -> Vec<usize> {
            let named = self.by_name.get(name).into_iter().flatten().copied();
            named
                .filter(|i| {
                    let t = &self.nodes[*i];
                    // Source code does not call the tests.
                    (n.is_test || !t.is_test || t.file == n.file) && fits(t)
                })
                .collect()
        };
        let share = |found: Vec<usize>, sure: f64| -> Vec<(usize, f64)> {
            let each = sure / (found.len() as f64).sqrt();
            found.into_iter().map(|i| (i, each)).collect()
        };
        let is_seen = |t: &Node| {
            let has = |o: &Option<String>| o.as_ref().is_some_and(|o| seen.contains(o));
            t.made || has(&t.owner) || has(&t.of_trait)
        };
        match call.kind {
            Kind::Hidden => share(
                find(&name, &|t| (t.of_trait.is_some() || t.made) && is_seen(t)),
                0.6,
            ),
            Kind::Method => {
                if call.of.is_some() {
                    let own = find(&name, &|t| {
                        t.owner == of || t.of_trait.is_some() && t.of_trait == of
                    });
                    if !own.is_empty() {
                        return share(own, 1.0);
                    }
                }
                let method = |t: &Node| t.owner.is_some() || t.made;
                let known = find(&name, &|t| method(t) && is_seen(t));
                if !known.is_empty() {
                    return share(known, 1.0);
                }
                let sure = if is_common(&name) { 0.15 } else { 0.5 };
                share(find(&name, &method), sure)
            }
            Kind::Plain => {
                // Follow `use a::b as c` to where it is written.
                if of.is_none() {
                    let here = find(&name, &|t| {
                        t.owner.is_none() && t.file == n.file && t.is_test <= n.is_test
                    });
                    if !here.is_empty() {
                        return share(here, 1.0);
                    }
                    if let Some((q, real)) = self.imports.get(&(n.file.clone(), name.clone())) {
                        (of, name) = (Some(q.clone()), real.clone());
                    }
                }
                let Some(of) = of else {
                    return share(find(&name, &|t| t.owner.is_none()), 0.8);
                };
                let of = match self.imports.get(&(n.file.clone(), of.clone())) {
                    Some((_, real)) => real.clone(),
                    None => of,
                };
                let owned = |of: &str, name: &str| {
                    find(name, &|t| {
                        t.owner.as_deref() == Some(of) || t.of_trait.as_deref() == Some(of)
                    })
                };
                let found = owned(&of, &name);
                if !found.is_empty() {
                    return share(found, 1.0);
                }
                if is_type(&of) {
                    // `T::read` for some `T`, or a type from elsewhere
                    let any = find(&name, &|t| t.of_trait.is_some() && is_seen(t));
                    return share(any, 0.6);
                }
                let inside = |of: &str, name: &str| {
                    find(name, &|t| {
                        t.owner.is_none() && t.path.rsplit("::").nth(1) == Some(of)
                    })
                };
                let found = inside(&of, &name);
                if !found.is_empty() {
                    return share(found, 1.0);
                }
                let mut found = Vec::new();
                for (q, real) in self.exports.get(&name).into_iter().flatten() {
                    found.extend(inside(q, real));
                    // Passed on twice: `pub use a::x` of `pub use b::x`
                    for (q, real) in self.exports.get(real).into_iter().flatten() {
                        found.extend(inside(q, real));
                    }
                }
                found.sort();
                found.dedup();
                if !found.is_empty() {
                    return share(found, 1.0);
                }
                let sure = if matches!(of.as_str(), "crate" | "self" | "super") {
                    1.0
                } else {
                    0.5
                };
                share(find(&name, &|t| t.owner.is_none()), sure)
            }
        }
    }

    /// The function or macro a test comes from.
    fn test(&self, name: &str, places: &[Place]) -> Option<usize> {
        let (program, name) = name.rsplit_once(' ').unwrap_or(("", name));
        let program = program.trim_start_matches("unittests ");
        let best = |fits: &dyn Fn(&Node) -> bool| {
            let found = (0..self.nodes.len()).filter(|i| self.nodes[*i].is_test);
            found.filter(|i| fits(&self.nodes[*i])).max_by_key(|i| {
                let n = &self.nodes[*i];
                let printed = places
                    .iter()
                    .any(|p| p.file == n.file && n.lines.contains(&(p.line - 1)));
                let known = !source::in_source(&n.file) && n.file.ends_with(program);
                (printed, n.path == name, known, usize::MAX - i)
            })
        };
        // The parts before it are modules, or a test with several cases.
        let parts: Vec<&str> = name.rsplit("::").collect();
        best(&|n| n.name == parts[0] && !n.made)
            .or_else(|| best(&|n| n.name.ends_with("!()") && n.words.contains(parts[0])))
            .or_else(|| {
                let mut outer = parts[1..].iter();
                outer.find_map(|p| best(&|n| n.name == **p && !n.made))
            })
    }

    /// What a node calls, worked out once.
    fn links<'a>(
        &self,
        from: usize,
        links: &'a mut Links,
    ) -> &'a (Words, Vec<(usize, f64, usize)>) {
        links.entry(from).or_insert_with(|| {
            let n = &self.nodes[from];
            let seen = self.seen(n);
            let all = n.calls.iter().flat_map(|c| {
                let found = self.targets(n, c, &seen);
                found.into_iter().map(|(t, sure)| (t, sure, c.line))
            });
            let mut all: Vec<(usize, f64, usize)> = all.collect();
            // Libraries call what a type does for their traits: `Visit`, `Drop`.
            for (i, t) in self.nodes.iter().enumerate() {
                let foreign = t
                    .of_trait
                    .as_ref()
                    .is_some_and(|o| !self.traits.contains(o));
                if foreign && t.owner.as_ref().is_some_and(|o| n.types.contains(o)) {
                    all.push((i, 0.3, n.lines.start + 1));
                }
            }
            (seen, all)
        })
    }

    /// How directly a test leads to each function, from 0 to 1.
    fn reach(&self, start: usize, line: Option<usize>, links: &mut Links) -> HashMap<usize, f64> {
        let mut out = HashMap::from([(start, 1.0)]);
        let mut live = Words::new();
        let mut now = BTreeSet::from([start]);
        for _ in 0..MOST_CALLS {
            let mut next = BTreeSet::new();
            for from in std::mem::take(&mut now) {
                let n = &self.nodes[from];
                let (seen, targets) = self.links(from, links);
                live.extend(seen.iter().cloned());
                let useful = (from == start).then_some(line).flatten();
                let useful = useful.map(|l| n.used_for(l));
                let loss = if n.function.is_some() { PER_CALL } else { 1.0 };
                for (to, sure, at) in targets.iter() {
                    let t = &self.nodes[*to];
                    let mut value = out[&from] * sure * loss;
                    value *= useful.as_ref().map_or(1.0, |u| u.of(*at));
                    // A type that the test never comes across
                    if t.owner.as_ref().is_some_and(|o| !live.contains(o)) {
                        value *= 0.5;
                    }
                    if value > 0.01 && out.get(to).is_none_or(|old| value > old + 1e-9) {
                        out.insert(*to, value);
                        next.insert(*to);
                    }
                }
            }
            now = next;
        }
        out
    }
}

/// Types seen in a node, and what it calls: node, how sure, and the line
type Links = HashMap<usize, (Words, Vec<(usize, f64, usize)>)>;

/// How much the statements before a failure have to do with it
struct Useful {
    /// The statement that failed
    failed: Range<usize>,
    /// Earlier ones that share a variable with it, directly or not
    before: Vec<Range<usize>>,
}

impl Useful {
    fn of(&self, line: usize) -> f64 {
        let at = line - 1;
        if self.failed.contains(&at) {
            1.0
        } else if self.before.iter().any(|r| r.contains(&at)) {
            0.7
        } else if at < self.failed.start {
            0.4
        } else {
            // It was not reached any more.
            0.2
        }
    }
}

impl Node {
    fn used_for(&self, line: usize) -> Useful {
        let variables = |w: &Words| -> Words {
            const NONE: &[&str] = &["let", "mut", "self", "unwrap", "assert_eq", "assert"];
            w.iter()
                .filter(|w| !is_type(w) && !NONE.contains(&w.as_str()))
                .cloned()
                .collect()
        };
        let failed = |(r, _): &(Range<usize>, Words)| r.contains(&(line - 1));
        let Some(at) = self.parts.iter().position(failed) else {
            return Useful {
                failed: self.lines.clone(),
                before: Vec::new(),
            };
        };
        let mut wanted = variables(&self.parts[at].1);
        let mut before = Vec::new();
        for (r, words) in self.parts[..at].iter().rev() {
            let words = variables(words);
            if !words.is_disjoint(&wanted) {
                before.push(r.clone());
                wanted.extend(words);
            }
        }
        Useful {
            failed: self.parts[at].0.clone(),
            before,
        }
    }
}

/// `parses_two_lines` -> parses, two, lines; `BadMoney` -> bad, money
fn pieces(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut small = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && small) {
            out.push(String::new());
        }
        small = c.is_lowercase();
        if c.is_alphanumeric() {
            out.last_mut()
                .expect("never empty")
                .extend(c.to_lowercase());
        }
    }
    out.retain(|p| p.len() > 1 && !matches!(p.as_str(), "test" | "tests" | "rs" | "src"));
    out
}

/// Which part of the pieces of `name` also occurs in `others`, endings aside.
fn shared(name: &str, others: &[String]) -> f64 {
    let own = pieces(name);
    let alike = |a: &str, b: &str| {
        let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
        short == long
            || short.len() >= 3 && long.len() - short.len() <= 3 && long.starts_with(short)
    };
    let hits = own.iter().filter(|p| others.iter().any(|o| alike(p, o)));
    hits.count() as f64 / own.len().max(1) as f64
}

/// The functions to try, the most likely one first. `files` holds every Rust
/// file with its text and `all` the functions in them.
pub fn suspects(files: &Files, all: &[Function], run: &TestRun, goal: &str) -> Vec<Suspect> {
    let project = Project::read(files, all);
    let nodes = &project.nodes;
    let mut links = Links::new();
    let none = Vec::new();
    // Tests that pass speak for the functions they use.
    let mut passing: HashMap<usize, f64> = HashMap::new();
    for (name, _) in run.tests.iter().filter(|(_, ok)| **ok) {
        if let Some(t) = project.test(name, &none) {
            for (i, value) in project.reach(t, None, &mut links) {
                *passing.entry(i).or_default() += value;
            }
        }
    }
    // function -> sum over tests, best test and its value
    let mut failing: BTreeMap<usize, (f64, f64, &str, usize)> = BTreeMap::new();
    let mut reached: HashMap<usize, f64> = HashMap::new();
    // When nearly everything fails, a part of it tells enough.
    for name in run.failing().into_iter().take(100) {
        let places = run.places.get(name).unwrap_or(&none);
        let places: Vec<Place> = places.iter().filter_map(|p| located(p, nodes)).collect();
        let Some(t) = project.test(name, &places) else {
            continue;
        };
        let test = &nodes[t];
        let inside = |n: &Node, p: &Place| p.file == n.file && n.lines.contains(&(p.line - 1));
        let line = places.iter().find(|p| inside(test, p)).map(|p| p.line);
        let reach = project.reach(t, line, &mut links);
        let printed = run.messages.get(name).map_or("", String::as_str);
        let mut said = Words::new();
        said.extend(
            printed
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|w| is_type(w) && !test.words.contains(*w))
                .map(str::to_string),
        );
        // A panic in the source: what was called just before can be wrong too.
        let crash = places.iter().find_map(|p| {
            let at = |n: &Node| n.function.is_some() && inside(n, p);
            Some((nodes.iter().position(at)?, p.line))
        });
        let mut helped: HashMap<usize, f64> = HashMap::new();
        if let Some((at, line)) = crash {
            let useful = nodes[at].used_for(line);
            for (to, sure, from) in &project.links(at, &mut links).1 {
                let value = helped.entry(*to).or_default();
                *value = value.max(sure * useful.of(*from));
            }
        }
        let mut about = pieces(name.rsplit(' ').next().unwrap_or(name));
        about.extend(pieces(test.file.rsplit('/').next().unwrap_or_default()));
        for (i, n) in nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.function.is_some())
        {
            let mut value = reach.get(&i).copied().unwrap_or(0.0);
            *reached.entry(i).or_default() += value;
            // Running when the test failed, the first one where it happened
            let place = places.iter().position(|p| inside(n, p));
            if place.is_some() {
                value = value.max(0.8);
            }
            let helped = helped.get(&i).copied().unwrap_or(0.0);
            value = value.max(0.7 * helped);
            let near = n.file == test.file;
            let named = shared(&n.name, &about);
            if value == 0.0 {
                // Calls can be missed; stay close to the test then.
                value = if near || named == 1.0 { 0.03 } else { continue };
            }
            value *= match place {
                Some(_) if crash.is_some_and(|(at, _)| at == i) => 2.5,
                Some(_) => 1.6,
                None => 1.0 + 0.8 * helped,
            };
            value *= 1.0 + named + if near { 0.3 } else { 0.0 };
            let file = n.file.rsplit('/').next().unwrap_or_default();
            let owner = n.owner.as_deref().unwrap_or_default();
            value *=
                1.0 + 0.3 * shared(owner, &about).max(shared(file.trim_end_matches(".rs"), &about));
            if n.texts
                .iter()
                .any(|t| printed.contains(t.as_str()) && !test.texts.contains(t))
            {
                value *= 1.6;
            }
            if !n.words.is_disjoint(&said) {
                value *= 1.4;
            }
            let e = failing.entry(i).or_insert((0.0, 0.0, name, t));
            e.0 += value;
            if value > e.1 {
                (e.1, e.2, e.3) = (value, name, t);
            }
        }
    }
    let mentioned = |f: &Function| {
        goal.split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|w| w == f.name)
    };
    let mut out: Vec<(bool, f64, usize, &str, usize)> = failing
        .into_iter()
        .map(|(i, (sum, _, name, test))| {
            let n = &nodes[i];
            let (bad, good) = (reached[&i], passing.get(&i).copied().unwrap_or(0.0));
            let blame = if bad > 0.0 { bad / (bad + good) } else { 1.0 };
            // A getter has less room for a mistake than a long function.
            let room = n.size.clamp(2, 200) as f64 / 40.0;
            let value = sum * blame.powf(0.3) * room.powf(0.3);
            let named = n.function.is_some_and(|f| mentioned(&all[f]));
            (!named, -value, i, name, test)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out.into_iter()
        .filter_map(|(_, _, i, name, test)| {
            let t = &nodes[test];
            let (_, text) = files.iter().find(|(f, _)| *f == t.file)?;
            Some(Suspect {
                function: all[nodes[i].function?].clone(),
                test: name.to_string(),
                test_code: source::part_of(t.lines.clone(), text),
            })
        })
        .collect()
}

/// The project's own file for a printed place. Programs of different packages
/// print paths from different folders, so the function's name decides.
fn located(p: &Place, nodes: &[Node]) -> Option<Place> {
    let path = p.file.trim_start_matches("./");
    if path.starts_with("/rustc/") || path.contains("/registry/") || path.contains("/rustlib/") {
        return None;
    }
    let inside = |n: &&Node| {
        n.lines
            .contains(&p.line.checked_sub(1).unwrap_or(usize::MAX))
            && (p.function.is_empty() || p.function.split("::").any(|s| s == n.name))
    };
    let fits = |n: &&Node| n.file == path || path.ends_with(&format!("/{}", n.file));
    let close = |n: &&Node| n.file.ends_with(&format!("/{path}"));
    let exact = nodes.iter().filter(inside).find(fits);
    let n = exact.or_else(|| nodes.iter().filter(inside).find(close))?;
    Some(Place {
        file: n.file.clone(),
        ..p.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = "pub mod shop;\npub use shop::total as sum_of;\n";
    const SHOP: &str = "pub struct Cart(Vec<u32>);\n\nimpl Cart {\n    pub fn new() -> Self {\n        Cart(Vec::new())\n    }\n    pub fn len(&self) -> usize {\n        self.0.len()\n    }\n}\n\npub struct Shelf(u32);\n\nimpl Shelf {\n    pub fn len(&self) -> usize {\n        0\n    }\n}\n\npub fn total(all: &[u32]) -> u32 {\n    all.iter().map(|a| rounded(*a)).sum()\n}\n\nfn rounded(a: u32) -> u32 {\n    a / 5 * 5\n}\n";
    const TESTS: &str = "use demo::{shop::Cart, sum_of};\n\n#[test]\nfn adds() {\n    assert_eq!(sum_of(&[5]), 5);\n}\n\n#[test]\nfn starts_empty() {\n    let c = Cart::new();\n    assert_eq!(c.len(), 0);\n}\n";

    fn order(goal: &str, run: &TestRun) -> Vec<String> {
        let file = |n: &str, t: &str| (n.to_string(), t.to_string());
        let files = [
            file("src/lib.rs", LIB),
            file("src/shop.rs", SHOP),
            file("tests/a.rs", TESTS),
        ];
        let all = source::all_functions(&files);
        let found = suspects(&files, &all, run, goal);
        assert!(found.iter().all(|s| s.test_code.starts_with("#[test]\n")));
        let name = |f: &Function| match &f.owner {
            Some(o) => format!("{o}::{}", f.name),
            None => f.name.clone(),
        };
        found.iter().map(|s| name(&s.function)).collect()
    }

    fn failing(name: &str) -> TestRun {
        let mut run = TestRun::default();
        run.tests.insert(format!("tests/a.rs {name}"), false);
        run
    }

    #[test]
    fn follows_new_names_and_types() {
        assert_eq!(order("", &failing("adds")), ["total", "rounded"]);
        // The other `len` belongs to a type this test never uses.
        assert_eq!(
            order("", &failing("starts_empty")),
            ["Cart::new", "Cart::len"]
        );
        assert!(order("", &failing("unknown")).is_empty());
    }

    #[test]
    fn the_goal_and_the_place_of_a_panic_come_first() {
        let mut run = failing("adds");
        assert_eq!(order("fix rounded please", &run)[0], "rounded");
        let place = |file: &str, line| Place {
            file: file.into(),
            line,
            function: String::new(),
        };
        let places = vec![place("/rustc/1/src/shop.rs", 20), place("src/shop.rs", 24)];
        run.places.insert("tests/a.rs adds".into(), places);
        assert_eq!(order("", &run)[0], "rounded");
    }

    #[test]
    fn names_are_compared_by_their_pieces() {
        assert_eq!(pieces("BadMoney_test2x"), ["bad", "money", "test2x"]);
        let about = pieces("parses_empty_lines");
        assert_eq!(shared("parse_line", &about), 1.0);
        assert_eq!(shared("parse_word", &about), 0.5);
    }
}

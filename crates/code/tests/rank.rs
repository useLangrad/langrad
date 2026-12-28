//! How soon the function with the bug is tried, on small projects written for
//! this purpose. They cover known difficulties and say little about how often
//! real bugs are found.
#![cfg(target_os = "macos")]

use code::{project::Copy, rank, source};
use std::{fs, path::Path, time::Duration};

const LIMIT: Duration = Duration::from_secs(200);

/// Plants each bug listed at the top of the file and returns its rank.
fn ranks(name: &str) -> Vec<(String, Option<usize>)> {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/rank/{name}.txt"));
    let text = fs::read_to_string(from).unwrap();
    let mut parts = text.split("\n=== ");
    let bugs = parts.next().unwrap();
    let root = std::env::temp_dir().join(format!("langrad-rank-{name}-{}", std::process::id()));
    for part in parts {
        let (file, text) = part.split_once('\n').unwrap();
        let file = root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, format!("{text}\n")).unwrap();
    }
    let copy = Copy::new(&root);
    fs::remove_dir_all(&root).unwrap();
    let copy = copy.unwrap();
    let run = copy.test(LIMIT, &|| false).unwrap();
    assert!(run.finished && run.failing().is_empty(), "{}", run.log);
    let mut out = Vec::new();
    for bug in bugs.lines().filter_map(|l| l.strip_prefix("bug ")) {
        let (place, change) = bug.split_once(" | ").unwrap();
        let (file, function) = place.split_once(' ').unwrap();
        let (old, new) = change.split_once(" => ").unwrap();
        let good = copy.read(file).unwrap();
        assert_eq!(good.matches(old).count(), 1, "{bug}");
        copy.write(file, &good.replace(old, new)).unwrap();
        let run = copy.test(LIMIT, &|| false).unwrap();
        assert!(run.finished && !run.failing().is_empty(), "{bug}");
        // These fail below the test, so the calls that led there are printed.
        let mut places = run.places.values().flatten();
        let below = places.any(|p| p.function.contains("Search::"));
        assert!(name != "panics" || below || function == "cut", "{bug}");
        let files = copy.files().unwrap();
        let all = source::all_functions(&files);
        let found = rank::suspects(&files, &all, &run, "");
        let (owner, own) = match function.split_once("::") {
            Some((o, f)) => (Some(o), f),
            None => (None, function),
        };
        let at = found.iter().position(|s| {
            let f = &s.function;
            f.file == file && f.name == own && f.owner.as_deref() == owner
        });
        out.push((place.to_string(), at.map(|i| i + 1)));
        copy.write(file, &good).unwrap();
    }
    out
}

#[test]
fn most_bugs_are_among_the_first_five() {
    let names = [
        "deep", "hidden", "macros", "names", "panics", "traits", "work",
    ];
    let all: Vec<_> = names.into_iter().flat_map(ranks).collect();
    for (bug, rank) in &all {
        println!("{bug}: {rank:?}");
    }
    assert!(all.iter().all(|(_, r)| r.is_some()), "{all:?}");
    let early = all.iter().filter(|(_, r)| r.is_some_and(|r| r <= 5));
    assert!(early.count() * 5 >= all.len() * 4, "{all:?}");
}

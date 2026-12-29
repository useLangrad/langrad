//! Compares a list of features with the code. The list is not part of this
//! repository, so its folder is given: `coverage.json` holds the features and
//! `SPEC.md` their names, as headings like `#### ID · Name`.

use crate::report::Report;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Component, Path},
    process::Command,
};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
enum Status {
    Planned,
    Implementing,
    Blocked,
    Implemented,
    Verified,
    Released,
}

#[derive(Deserialize)]
struct Feature {
    id: String,
    name: String,
    status: Status,
    depends_on: Vec<String>,
    integration_links: Vec<String>,
    entry_points: Vec<String>,
    code_paths: Vec<String>,
    acceptance: Vec<String>,
    /// `path/to/file.rs::name_of_test`
    positive_tests: Vec<String>,
    failure_tests: Vec<String>,
    evidence: Vec<String>,
    blockers: Vec<String>,
    /// Every other field.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

impl Feature {
    fn done(&self) -> bool {
        self.status >= Status::Implemented
    }
    fn proven(&self) -> bool {
        self.status >= Status::Verified
    }
}

pub fn run(root: &Path, folder: &Path, plan: Option<&Path>) -> Result<()> {
    let read = |path: &Path| {
        fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    };
    let raw = read(&folder.join("coverage.json"))?;
    let spec = read(&folder.join("SPEC.md"))?;
    let features: Vec<Feature> = serde_json::from_str(&raw).context("coverage.json")?;
    ensure!(!features.is_empty(), "coverage.json lists nothing");
    let mut problems = shape(&serde_json::from_str::<Vec<_>>(&raw)?);
    problems.extend(links(&features, &spec));
    problems.extend(code(&features, root));
    let mut r = Report::default();
    if let Some(plan) = plan {
        problems.extend(ticks(&features, &read(plan)?));
    } else {
        r.skip("the plan", "give its file as the second argument");
    }
    let mut counts = BTreeMap::new();
    for f in &features {
        *counts.entry(f.status).or_insert(0) += 1;
        let mine: Vec<&str> = problems
            .iter()
            .filter(|(id, _)| *id == f.id)
            .map(|(_, p)| p.as_str())
            .collect();
        let name = format!("{} {}", f.id, f.name);
        if !mine.is_empty() {
            r.fail(&name, &mine.join("; "));
        } else if f.status == Status::Planned {
            r.skip(&name, "planned, there is nothing to check yet");
        } else {
            r.pass(&name, &format!("{:?}", f.status).to_lowercase());
        }
    }
    for (_, p) in problems.iter().filter(|(id, _)| id.is_empty()) {
        r.fail("the list", p);
    }
    let counts: Vec<String> = counts
        .iter()
        .map(|(s, n)| format!("{n} {}", format!("{s:?}").to_lowercase()))
        .collect();
    println!("\n{} features: {}", features.len(), counts.join(", "));
    println!("This compares files and names. It does not run the tests that are named.");
    r.finish()
}

type Problems = Vec<(String, String)>;

/// Every record has the same fields, and no text is empty.
fn shape(records: &[Map<String, Value>]) -> Problems {
    let mut bad = Vec::new();
    let fields = |r: &Map<String, Value>| r.keys().cloned().collect::<BTreeSet<_>>();
    let first = records.first().map(fields).unwrap_or_default();
    for r in records {
        let id = r.get("id").and_then(Value::as_str).unwrap_or_default();
        if fields(r) != first {
            bad.push((id.into(), "has other fields than the first record".into()));
        }
        for (key, value) in r {
            if value.as_str().is_some_and(|s| s.trim().is_empty()) {
                bad.push((id.into(), format!("{key} is empty")));
            }
        }
    }
    bad
}

fn links(features: &[Feature], spec: &str) -> Problems {
    let mut bad: Problems = Vec::new();
    let expected: Vec<(&str, &str)> = spec
        .lines()
        .filter_map(|l| l.strip_prefix("#### ")?.split_once(" · "))
        .map(|(id, name)| (id.trim(), name.trim()))
        .collect();
    let actual: Vec<(&str, &str)> = features
        .iter()
        .map(|f| (f.id.as_str(), f.name.as_str()))
        .collect();
    if expected.is_empty() {
        bad.push((String::new(), "SPEC.md names no features".into()));
    } else if actual != expected {
        let wrong: Vec<&str> = expected
            .iter()
            .filter(|e| actual.iter().filter(|a| a == e).count() != 1)
            .chain(actual.iter().filter(|a| !expected.contains(a)))
            .map(|(id, _)| *id)
            .collect();
        bad.push((
            String::new(),
            format!(
                "it must have the features of SPEC.md once each, with the same names, in order; look at {}",
                if wrong.is_empty() { "the order".into() } else { wrong.join(", ") }
            ),
        ));
    }
    let by_id: HashMap<&str, &Feature> = features.iter().map(|f| (f.id.as_str(), f)).collect();
    let digits = |s: &str| {
        s.trim_start_matches(|c: char| !c.is_ascii_digit())
            .to_string()
    };
    // The field that says when a feature ships, whatever it is called.
    let phase = |f: &Feature| {
        let key = f.rest.keys().find(|k| k.ends_with("phase"))?;
        f.rest[key].as_str().map(str::to_string)
    };
    for f in features {
        let mut add = |p: String| bad.push((f.id.clone(), p));
        for d in f.depends_on.iter().chain(&f.integration_links) {
            if !by_id.contains_key(d.as_str()) {
                add(format!("unknown feature {d}"));
            }
        }
        for d in f.depends_on.iter().filter_map(|d| by_id.get(d.as_str())) {
            if phase(d) > phase(f) {
                add(format!("depends on {}, which ships later", d.id));
            }
            if f.done() && !d.done() {
                add(format!("is done, but {} is not", d.id));
            }
        }
        if reaches(&f.id, &f.id, &by_id, &mut Vec::new()) {
            add("depends on itself".into());
        }
        if !f
            .acceptance
            .iter()
            .any(|a| a.contains('-') && digits(a) == digits(&f.id))
        {
            add("has no acceptance test of its own".into());
        }
        if f.status == Status::Blocked && f.blockers.is_empty() {
            add("is blocked without a reason".into());
        }
        if f.done()
            && [
                &f.entry_points,
                &f.code_paths,
                &f.positive_tests,
                &f.failure_tests,
            ]
            .iter()
            .any(|v| v.is_empty())
        {
            add("is done, so it needs entry points, code and both kinds of test".into());
        }
        if f.proven() && f.evidence.is_empty() {
            add("is verified without evidence".into());
        }
    }
    bad
}

fn reaches<'a>(
    from: &str,
    target: &str,
    by_id: &HashMap<&'a str, &'a Feature>,
    seen: &mut Vec<&'a str>,
) -> bool {
    by_id.get(from).is_some_and(|f| {
        f.depends_on.iter().any(|d| {
            d == target
                || (!seen.contains(&d.as_str()) && {
                    seen.push(d);
                    reaches(d, target, by_id, seen)
                })
        })
    })
}

fn code(features: &[Feature], root: &Path) -> Problems {
    let mut bad = Vec::new();
    for f in features {
        let mut add = |p: String| bad.push((f.id.clone(), p));
        for p in f.code_paths.iter().chain(&f.evidence) {
            if !inside(p) || !root.join(p).exists() {
                add(format!("missing file {p}"));
            }
        }
        for t in f.positive_tests.iter().chain(&f.failure_tests) {
            let found = t.split_once("::").is_some_and(|(path, name)| {
                inside(path)
                    && fs::read_to_string(root.join(path)).is_ok_and(|s| has_test(&s, name))
            });
            if !found {
                add(format!("missing test {t}"));
            }
        }
        if f.done() {
            for p in f
                .code_paths
                .iter()
                .filter(|p| p.ends_with(".rs") && inside(p))
            {
                let text = fs::read_to_string(root.join(p)).unwrap_or_default();
                if ["todo!(", "unimplemented!("]
                    .iter()
                    .any(|t| text.contains(t))
                {
                    add(format!("is done, but {p} has unfinished code"));
                }
            }
        }
        if f.proven() {
            match (newest(root, &f.code_paths), newest(root, &f.evidence)) {
                (Some(code), Some(proof)) if proof >= code => {}
                (Some(_), Some(_)) => {
                    add("its code changed after its evidence was recorded".into())
                }
                _ => add("its code or evidence was never committed".into()),
            }
        }
    }
    bad
}

fn inside(path: &str) -> bool {
    let mut parts = Path::new(path).components().peekable();
    parts.peek().is_some() && parts.all(|c| matches!(c, Component::Normal(_)))
}

/// A function of this name with `#[test]` among the lines right above it.
fn has_test(text: &str, name: &str) -> bool {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.iter().enumerate().any(|(i, l)| {
        l.starts_with(&format!("fn {name}("))
            && lines[..i]
                .iter()
                .rev()
                .take_while(|l| l.starts_with("#[") || l.starts_with("//"))
                .any(|l| l.starts_with("#[test]"))
    })
}

/// When any of these files was last changed in a commit.
fn newest(root: &Path, paths: &[String]) -> Option<u64> {
    let out = Command::new("git")
        .current_dir(root)
        .args(["log", "-1", "--format=%ct", "--"])
        .args(paths)
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

/// The plan lists every feature once, ticked only when it is verified.
fn ticks(features: &[Feature], plan: &str) -> Problems {
    let mut bad = Vec::new();
    for f in features {
        let count = |mark: &str| {
            let start = format!("- [{mark}] **{} {}**", f.id, f.name);
            plan.lines().filter(|l| l.starts_with(&start)).count()
        };
        let done = f.proven();
        if (count("x"), count(" ")) != (usize::from(done), usize::from(!done)) {
            let how = if done { "ticked" } else { "not ticked" };
            bad.push((f.id.clone(), format!("must be in the plan once and {how}")));
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Two made-up features that are all right.
    fn records() -> Value {
        json!([
            {"id": "X01", "name": "One", "status": "implemented", "ship_phase": "1", "note": "n",
             "depends_on": [], "integration_links": ["X02"], "entry_points": ["run"],
             "code_paths": ["xtask/src/report.rs"], "acceptance": ["T-01"],
             "positive_tests": ["xtask/src/report.rs::one_failure_fails_the_whole_report"],
             "failure_tests": ["xtask/src/report.rs::nothing_checked_is_not_a_pass"],
             "evidence": [], "blockers": []},
            {"id": "X02", "name": "Two", "status": "planned", "ship_phase": "2", "note": "n",
             "depends_on": ["X01"], "integration_links": [], "entry_points": [],
             "code_paths": [], "acceptance": ["T-02"], "positive_tests": [], "failure_tests": [],
             "evidence": [], "blockers": []}
        ])
    }
    const SPEC: &str = "# Title\n#### X01 · One\ntext\n#### X02 · Two\n";

    fn problems(change: impl FnOnce(&mut Value)) -> String {
        let mut v = records();
        change(&mut v);
        let features: Vec<Feature> = serde_json::from_value(v.clone()).unwrap();
        let mut p = shape(&serde_json::from_value(v).unwrap_or_else(|_| Vec::new()));
        p.extend(links(&features, SPEC));
        p.extend(code(&features, &crate::root()));
        p.into_iter()
            .map(|(id, p)| format!("{id}: {p}\n"))
            .collect()
    }

    #[test]
    fn a_good_list_passes() {
        assert_eq!(problems(|_| ()), "");
    }

    #[test]
    fn every_mistake_is_found() {
        type Change = fn(&mut Value);
        let cases: [(Change, &str); 17] = [
            (|v| drop(v.as_array_mut().unwrap().pop()), "look at X02"),
            (|v| v.as_array_mut().unwrap().swap(0, 1), "the order"),
            (|v| v[1] = v[0].clone(), "X01"),
            (|v| v[1]["name"] = json!("Too"), "same names"),
            (|v| v[0]["note"] = json!(" "), "note is empty"),
            (
                |v| drop(v[1].as_object_mut().unwrap().remove("note")),
                "other fields",
            ),
            (
                |v| v[0]["integration_links"] = json!(["X09"]),
                "unknown feature X09",
            ),
            (|v| v[0]["depends_on"] = json!(["X02"]), "depends on itself"),
            (|v| v[0]["ship_phase"] = json!("3"), "ships later"),
            (|v| v[1]["status"] = json!("blocked"), "without a reason"),
            (
                |v| v[0]["acceptance"] = json!(["T-02"]),
                "no acceptance test",
            ),
            (|v| v[0]["failure_tests"] = json!([]), "both kinds of test"),
            (|v| v[0]["status"] = json!("verified"), "without evidence"),
            (
                |v| v[0]["code_paths"] = json!(["src/none.rs"]),
                "missing file src/none.rs",
            ),
            (
                |v| v[0]["code_paths"] = json!(["../../../etc"]),
                "missing file",
            ),
            (
                |v| v[0]["positive_tests"] = json!(["xtask/src/report.rs::finish"]),
                "missing test",
            ),
            (
                |v| {
                    v[0]["status"] = json!("released");
                    v[0]["evidence"] = json!(["xtask/none"]);
                },
                "never committed",
            ),
        ];
        for (i, (change, says)) in cases.into_iter().enumerate() {
            let found = problems(change);
            assert!(
                found.contains(says),
                "case {i}: wanted {says:?} in {found:?}"
            );
        }
    }

    #[test]
    fn a_normal_function_is_not_a_test() {
        assert!(has_test("#[test]\n#[ignore]\nfn a() {", "a"));
        assert!(!has_test("#[test]\nfn b() {}\nfn a() {", "a"));
        assert!(!has_test("// fn a() {", "a"));
    }

    #[test]
    fn the_plan_must_agree() {
        let f: Vec<Feature> = serde_json::from_value(records()).unwrap();
        let plan = "- [ ] **X01 One** text\n- [ ] **X02 Two**\n";
        assert!(ticks(&f, plan).is_empty());
        assert_eq!(ticks(&f, &plan.replacen("[ ]", "[x]", 1)).len(), 1);
        assert_eq!(ticks(&f, "").len(), 2);
    }

    #[test]
    fn a_missing_or_empty_list_is_an_error() {
        let dir = std::env::temp_dir().join(format!("langrad-list-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(run(&crate::root(), &dir, None).is_err());
        fs::write(dir.join("SPEC.md"), SPEC).unwrap();
        fs::write(dir.join("coverage.json"), "[]").unwrap();
        assert!(run(&crate::root(), &dir, None).is_err());
        fs::write(dir.join("coverage.json"), records().to_string()).unwrap();
        run(&crate::root(), &dir, None).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}

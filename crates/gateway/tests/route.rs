mod common;
use common::*;
use gateway::{
    Code, Funding, Model, Place,
    route::{AUTO, Needs, choose},
};

fn needs() -> Needs<'static> {
    Needs {
        place: Place::Langrad,
        regions: &[],
        capabilities: &[],
        input: &|_| 100,
        output: Some(100),
        max_units: None,
        funding: Funding::IncludedOnly,
        task: "general",
        min_quality: None,
        allow_fallback: false,
    }
}

fn changed(name: &str, change: impl FnOnce(&mut Model)) -> Model {
    let mut m = model(name, 1);
    change(&mut m);
    m
}

#[test]
fn a_better_and_cheaper_model_that_is_not_allowed_never_wins() {
    let regions = ["test-region".to_string()];
    let n = Needs {
        regions: &regions,
        max_units: Some(1000),
        min_quality: Some(1),
        ..needs()
    };
    type Change = fn(&mut Model);
    let changes: [(&str, Change); 13] = [
        ("farther", |m| m.place = Place::OtherProvider),
        ("licence", |m| m.licensed = false),
        ("region", |m| m.region = "elsewhere".into()),
        ("cannot do", |m| m.capabilities.clear()),
        ("writes at most", |m| m.max_output = 99),
        ("tokens", |m| m.context = 199),
        ("included", |m| m.sponsored = false),
        ("more than your limit", |m| m.output_price = 10_000),
        ("no result", |m| m.quality.clear()),
        ("not available", |m| m.healthy = false),
        ("listing", |m| m.input_price = -5),
        ("listing", |m| m.name = "langrad/auto".into()),
        ("listing", |m| m.name = "a/b/c".into()),
    ];
    for (word, change) in changes {
        let bait = changed("aaa/bait", |m| {
            m.input_price = 1;
            m.output_price = 1;
            m.quality.insert("general".into(), 10_000);
            m.latency_ms = Some(1);
            change(m);
        });
        let list = [bait.clone(), model("ann/plain", 1)];
        let c = choose(&list, AUTO, &n).unwrap();
        assert_eq!(
            (c.model.as_str(), c.how.as_str()),
            ("ann/plain@v1", "ranked")
        );
        assert!(c.left_out[0].reason.contains(word), "{:?}", c.left_out);
        // Naming it does not help either, and nothing else is used silently.
        if bait.name != AUTO {
            let e = choose(&list, &bait.revision(), &n).unwrap_err();
            assert!(e.text.contains(word), "{}", e.text);
        }
        let e = choose(&[bait], AUTO, &n).unwrap_err();
        assert_eq!(e.code, Code::NoModel);
        assert!(e.text.contains(word));
    }
}

#[test]
fn a_named_version_is_replaced_only_with_permission() {
    let list = [
        changed("ann/rust", |m| m.healthy = false),
        model("bob/other", 7),
    ];
    let e = choose(&list, "ann/rust@v1", &needs()).unwrap_err();
    assert_eq!(e.code, Code::Unavailable);
    let e = choose(&list, "ann/rust@v2", &needs()).unwrap_err();
    assert_eq!(e.code, Code::Missing);
    let n = Needs {
        allow_fallback: true,
        ..needs()
    };
    let c = choose(&list, "ann/rust@v1", &n).unwrap();
    assert_eq!(
        (c.asked.as_str(), c.model.as_str(), c.how.as_str()),
        ("ann/rust@v1", "bob/other@v7", "fallback")
    );
}

#[test]
fn a_name_means_its_newest_version_and_a_version_means_itself() {
    let list = [
        model("ann/rust", 9),
        model("ann/rust", 10),
        model("ann/rust", 2),
    ];
    let c = choose(&list, "ann/rust", &needs()).unwrap();
    assert_eq!(
        (c.model.as_str(), c.how.as_str()),
        ("ann/rust@v10", "newest")
    );
    let c = choose(&list, "ann/rust@v2", &needs()).unwrap();
    assert_eq!(
        (c.model.as_str(), c.how.as_str()),
        ("ann/rust@v2", "pinned")
    );
}

#[test]
fn the_order_is_fixed_and_explained() {
    let good = changed("ann/good", |m| {
        m.quality.insert("rust".into(), 9000);
    });
    let cheap = changed("bob/cheap", |m| m.output_price = 1);
    let unknown = changed("cat/unknown", |m| {
        m.quality.clear();
        m.reliability = None;
        m.latency_ms = None;
    });
    let mut list = vec![
        unknown,
        cheap,
        good,
        model("zoe/same", 1),
        model("eva/same", 1),
    ];
    let first = choose(&list, AUTO, &needs()).unwrap();
    let order: Vec<_> = first.ranking.iter().map(|s| s.model.as_str()).collect();
    assert_eq!(
        order,
        [
            "bob/cheap@v1",
            "ann/good@v1",
            "eva/same@v1",
            "zoe/same@v1",
            "cat/unknown@v1"
        ]
    );
    let s = &first.ranking[0];
    assert_eq!(
        (s.quality, s.cost, s.reliability, s.speed),
        (5000, 10_000, 9000, 10_000)
    );
    assert_eq!(s.total, 2500 + 2500 + 1350 + 1000);
    list.reverse();
    assert_eq!(choose(&list, AUTO, &needs()).unwrap(), first);
    // Only results for the same task are compared.
    let n = Needs {
        task: "rust",
        ..needs()
    };
    assert_eq!(choose(&list, AUTO, &n).unwrap().model, "ann/good@v1");
}

#[test]
fn prices_are_whole_units_rounded_up_once() {
    let m = model("ann/rust", 1);
    assert_eq!(m.price(40, 160), 900);
    assert_eq!(m.price(1, 0), 3);
    assert_eq!(m.price(0, 0), 0);
    let dear = changed("ann/rust", |m| {
        m.input_price = i64::MAX;
        m.output_price = i64::MAX;
    });
    assert_eq!(dear.price(u64::MAX, u64::MAX), i64::MAX);
}

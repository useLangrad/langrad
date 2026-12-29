//! Turns the text a manager wrote into steps, or refuses it. A manager is
//! often a small model, so its text is not trusted: nothing in it is trimmed
//! or guessed, and no step gets more than the one it belongs to.

use crate::{Budget, Role};
use policy::Action;
use serde::{Deserialize, Serialize, Serializer};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub const MOST_STEPS: usize = 32;
/// Steps inside steps inside steps
pub const MOST_DEPTH: usize = 3;
/// Steps of one group that could run at the same moment
pub const MOST_BESIDE: usize = 8;
pub const MOST_ATTEMPTS: u32 = 5;
pub const MOST_PLAN_BYTES: usize = 64 * 1024;
pub const MOST_GOAL_BYTES: usize = 4000;
/// Keeps every sum far away from overflow
pub const MOST_OF_ANYTHING: u64 = 1 << 40;

/// Why a plan was not accepted.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub step: Option<String>,
    /// Set when the step asked for an action it may not have
    pub action: Option<Action>,
    pub why: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.step {
            Some(id) => write!(f, "plan refused, step {id}: {}", self.why),
            None => write!(f, "plan refused: {}", self.why),
        }
    }
}

impl std::error::Error for Refusal {}

type Checked<T> = std::result::Result<T, Refusal>;

fn refuse<T>(step: Option<&str>, why: impl Into<String>) -> Checked<T> {
    Err(Refusal {
        step: step.map(String::from),
        action: None,
        why: why.into(),
    })
}

/// What a manager may write.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub steps: Vec<Proposed>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposed {
    pub id: String,
    pub role: Role,
    pub goal: String,
    /// Steps whose outputs this one reads
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub allowed: Vec<String>,
    /// For all attempts of the step and the steps inside it together
    pub budget: Limit,
    /// Seconds from now until the step must be finished
    #[serde(default)]
    pub within: Option<u64>,
    #[serde(default)]
    pub attempts: Option<u32>,
    /// What to do with the checked output
    #[serde(default)]
    pub then: Option<Then>,
    /// The worker of this step may answer with a plan of smaller steps, once
    #[serde(default)]
    pub may_split: bool,
    /// Smaller steps, done before this one, which then reads their outputs
    #[serde(default)]
    pub steps: Vec<Proposed>,
}

/// `Budget` ignores unknown fields; what a manager writes may not have any.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub seconds: u64,
    pub tokens: u64,
    pub tool_calls: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Then {
    pub action: String,
    /// The file, person or place it is done to
    pub target: String,
}

/// An accepted step.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub id: String,
    pub parent: Option<String>,
    pub role: Role,
    pub worker: String,
    pub goal: String,
    pub needs: Vec<String>,
    pub allowed: Vec<Action>,
    pub budget: Budget,
    pub deadline: i64,
    pub attempts: u32,
    pub then: Option<(Action, String)>,
    pub may_split: bool,
}

/// Who can be given steps, as set up by the user's program.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub role: Role,
    /// Which version of the worker; a step stays with the one it was planned for
    pub version: String,
    /// The only actions this role is able to do
    pub tools: Vec<Action>,
    /// False if using it sends the task to another computer
    pub here: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Crew {
    /// One for each role
    pub members: Vec<Member>,
    /// Whether something is set up to carry out `then`
    pub acts: bool,
}

impl Crew {
    pub fn member(&self, role: Role) -> Option<&Member> {
        self.members.iter().find(|m| m.role == role)
    }
}

/// What the new steps have to fit in.
pub struct Room<'a> {
    pub crew: &'a Crew,
    pub parent: Option<&'a str>,
    pub allowed: &'a [Action],
    pub budget: Budget,
    pub deadline: i64,
    pub now: i64,
    /// 1 for the steps of the run itself
    pub depth: usize,
    /// Names that are in use already
    pub taken: BTreeSet<String>,
    /// Steps outside this group that may be read: what the parent reads
    pub readable: Vec<String>,
}

pub fn action(name: &str) -> Option<Action> {
    Action::ALL.into_iter().find(|a| a.name() == name)
}

pub fn names(actions: &[Action]) -> Vec<&'static str> {
    actions.iter().map(|a| a.name()).collect()
}

pub(crate) fn write_names<S: Serializer>(actions: &[Action], s: S) -> Result<S::Ok, S::Error> {
    names(actions).serialize(s)
}

/// Read a proposal. A code fence around it is fine, other text is not.
pub fn read(text: &str) -> Checked<Proposal> {
    if text.len() > MOST_PLAN_BYTES {
        return refuse(None, "it is longer than 64 KB");
    }
    let mut body = text.trim();
    if let Some(inner) = body.strip_prefix("```").and_then(|b| b.strip_suffix("```")) {
        body = inner.strip_prefix("json").unwrap_or(inner);
    }
    serde_json::from_str(body).or_else(|e| refuse(None, format!("it is not a valid plan: {e}")))
}

/// All steps, those inside others after the one they belong to.
pub fn check(plan: &Proposal, room: Room) -> Checked<Vec<Planned>> {
    let mut all = Vec::new();
    let mut taken = room.taken.clone();
    group(&plan.steps, &room, &mut taken, &mut all)?;
    Ok(all)
}

fn group(
    steps: &[Proposed],
    room: &Room,
    taken: &mut BTreeSet<String>,
    all: &mut Vec<Planned>,
) -> Checked<()> {
    if steps.is_empty() {
        return refuse(room.parent, "there are no steps");
    }
    if room.depth > MOST_DEPTH {
        return refuse(
            room.parent,
            format!("steps may be at most {MOST_DEPTH} levels deep"),
        );
    }
    for s in steps {
        let fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
        if s.id.is_empty() || s.id.len() > 40 || !s.id.chars().all(fine) {
            return refuse(
                None,
                "a step name must be 1 to 40 of a-z, 0-9, - and _".to_string(),
            );
        }
        if !taken.insert(s.id.clone()) {
            return refuse(Some(&s.id), "the name is used twice");
        }
    }
    if taken.len() > MOST_STEPS {
        return refuse(None, format!("a run may have at most {MOST_STEPS} steps"));
    }
    order(steps, room)?;

    let mut sum = Budget {
        seconds: 0,
        tokens: 0,
        tool_calls: 0,
    };
    for s in steps {
        let step = one(s, room)?;
        // Each part is at most MOST_OF_ANYTHING and there are at most MOST_STEPS.
        sum.seconds += step.budget.seconds;
        sum.tokens += step.budget.tokens;
        sum.tool_calls = sum.tool_calls.saturating_add(step.budget.tool_calls);
        let inside = Room {
            crew: room.crew,
            parent: Some(&step.id),
            allowed: &step.allowed,
            budget: step.budget,
            deadline: step.deadline,
            now: room.now,
            depth: room.depth + 1,
            taken: BTreeSet::new(),
            readable: step.needs.clone(),
        };
        if step.may_split && inside.depth > MOST_DEPTH {
            return refuse(Some(&s.id), "it is too deep to be split further");
        }
        all.push(step.clone());
        if !s.steps.is_empty() {
            group(&s.steps, &inside, taken, all)?;
        }
    }
    if !fits(&sum, &room.budget) {
        return refuse(
            room.parent,
            format!(
                "its steps ask for {} together, but only {} is left",
                shown(&sum),
                shown(&room.budget)
            ),
        );
    }
    if room.parent.is_some() && sum.seconds >= room.budget.seconds {
        return refuse(
            room.parent,
            "the steps inside it leave no time for the step itself",
        );
    }
    Ok(())
}

fn one(s: &Proposed, room: &Room) -> Checked<Planned> {
    let id = Some(s.id.as_str());
    if s.goal.trim().is_empty() || s.goal.len() > MOST_GOAL_BYTES {
        return refuse(id, format!("its goal must be 1 to {MOST_GOAL_BYTES} bytes"));
    }
    let Some(member) = room.crew.member(s.role) else {
        return refuse(
            id,
            format!("no {:?} worker is set up", s.role).to_lowercase(),
        );
    };

    let mut allowed = Vec::new();
    for name in &s.allowed {
        let Some(a) = action(name) else {
            return refuse(id, format!("there is no action {:?}", cut(name, 40)));
        };
        let missing = if !room.allowed.contains(&a) {
            match room.parent {
                Some(p) => format!("it asks to {name}, which step {p} may not do"),
                None => format!("it asks to {name}, which this run may not do"),
            }
        } else if !member.tools.contains(&a) {
            format!("it asks to {name}, which its worker is not able to do")
        } else {
            if !allowed.contains(&a) {
                allowed.push(a);
            }
            continue;
        };
        return Err(Refusal {
            step: Some(s.id.clone()),
            action: Some(a),
            why: missing,
        });
    }

    let then = match &s.then {
        None => None,
        Some(t) => {
            let Some(a) = action(&t.action) else {
                return refuse(id, format!("there is no action {:?}", cut(&t.action, 40)));
            };
            if !allowed.contains(&a) {
                return Err(Refusal {
                    step: Some(s.id.clone()),
                    action: Some(a),
                    why: format!("it wants to {} but is not allowed to", a.name()),
                });
            }
            if t.target.trim().is_empty() || t.target.len() > 1000 {
                return refuse(id, "what it acts on must be 1 to 1000 bytes");
            }
            if !room.crew.acts {
                return refuse(id, "nothing is set up to carry out actions");
            }
            Some((a, t.target.clone()))
        }
    };

    let budget = Budget {
        seconds: s.budget.seconds,
        tokens: s.budget.tokens,
        tool_calls: s.budget.tool_calls,
    };
    if budget.seconds == 0 {
        return refuse(id, "it needs at least one second");
    }
    if !fits(&budget, &room.budget) {
        return refuse(
            id,
            format!(
                "it asks for {}, but only {} is left",
                shown(&budget),
                shown(&room.budget)
            ),
        );
    }
    let deadline = match s.within {
        None => room.deadline,
        Some(0) => return refuse(id, "it must have at least one second until its deadline"),
        Some(n) => match i64::try_from(n).ok().and_then(|n| room.now.checked_add(n)) {
            Some(d) if d <= room.deadline => d,
            _ => {
                return refuse(id, "its deadline is later than that of what it belongs to");
            }
        },
    };
    let attempts = s.attempts.unwrap_or(2);
    if !(1..=MOST_ATTEMPTS).contains(&attempts) {
        return refuse(id, format!("it may have 1 to {MOST_ATTEMPTS} attempts"));
    }
    Ok(Planned {
        id: s.id.clone(),
        parent: room.parent.map(String::from),
        role: s.role,
        worker: member.version.clone(),
        goal: s.goal.clone(),
        needs: s.needs.clone(),
        allowed,
        budget,
        deadline,
        attempts,
        then,
        may_split: s.may_split,
    })
}

/// Refuses unknown needs, circles, and too many steps side by side.
fn order(steps: &[Proposed], room: &Room) -> Checked<()> {
    let names: BTreeSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    for s in steps {
        let mut seen = BTreeSet::new();
        for n in &s.needs {
            if !names.contains(n.as_str()) && !room.readable.contains(n) {
                return refuse(
                    Some(&s.id),
                    format!("it needs {:?}, which is not a step it can read", cut(n, 40)),
                );
            }
            if !seen.insert(n) {
                return refuse(Some(&s.id), format!("it needs {n} twice"));
            }
        }
    }
    let mut level: BTreeMap<&str, usize> = BTreeMap::new();
    while level.len() < steps.len() {
        let before = level.len();
        for s in steps {
            if level.contains_key(s.id.as_str()) {
                continue;
            }
            let mut inside = s.needs.iter().filter(|n| names.contains(n.as_str()));
            let at = inside.try_fold(0, |most: usize, n| {
                level.get(n.as_str()).map(|l| most.max(l + 1))
            });
            if let Some(at) = at {
                level.insert(&s.id, at);
            }
        }
        if level.len() == before {
            let stuck = steps.iter().find(|s| !level.contains_key(s.id.as_str()));
            return refuse(
                stuck.map(|s| s.id.as_str()),
                "steps wait for each other in a circle",
            );
        }
    }
    for at in level.values() {
        if level.values().filter(|l| *l == at).count() > MOST_BESIDE {
            return refuse(
                room.parent,
                format!("at most {MOST_BESIDE} steps may be side by side"),
            );
        }
    }
    Ok(())
}

pub(crate) fn fits(a: &Budget, b: &Budget) -> bool {
    a.seconds <= b.seconds && a.tokens <= b.tokens && a.tool_calls <= b.tool_calls
}

pub(crate) fn shown(b: &Budget) -> String {
    format!(
        "{} seconds, {} tokens and {} tool calls",
        b.seconds, b.tokens, b.tool_calls
    )
}

/// The first `most` characters.
pub(crate) fn cut(s: &str, most: usize) -> String {
    s.chars().take(most).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn crew() -> Crew {
        let members = vec![
            Member {
                role: Role::Developer,
                version: "dev-1".into(),
                tools: Action::ALL.to_vec(),
                here: true,
            },
            Member {
                role: Role::Research,
                version: "res-1".into(),
                tools: vec![Action::AskModel],
                here: true,
            },
        ];
        Crew {
            members,
            acts: true,
        }
    }

    fn step(id: &str, needs: &[&str]) -> Value {
        json!({"id": id, "role": "developer", "goal": "test goal", "needs": needs,
               "allowed": ["ask model"],
               "budget": {"seconds": 10, "tokens": 100, "tool_calls": 1}})
    }

    fn with(mut s: Value, key: &str, v: Value) -> Value {
        s[key] = v;
        s
    }

    fn try_plan(steps: Vec<Value>) -> Checked<Vec<Planned>> {
        let plan = read(&json!({ "steps": steps }).to_string())?;
        let crew = crew();
        check(
            &plan,
            Room {
                crew: &crew,
                parent: None,
                allowed: &[Action::AskModel, Action::RunTests, Action::WriteProject],
                budget: Budget {
                    seconds: 100,
                    tokens: 1000,
                    tool_calls: 10,
                },
                deadline: 1100,
                now: 1000,
                depth: 1,
                taken: BTreeSet::new(),
                readable: vec![],
            },
        )
    }

    fn no(steps: Vec<Value>, part: &str) -> Refusal {
        let r = try_plan(steps).expect_err(part);
        assert!(r.to_string().contains(part), "{r} / {part}");
        r
    }

    #[test]
    fn a_good_plan_becomes_steps() {
        let inner = with(step("part", &["a"]), "within", json!(50));
        let mut b = with(step("b", &["a"]), "steps", json!([inner]));
        b["budget"]["seconds"] = json!(30);
        b["budget"]["tokens"] = json!(200);
        b["within"] = json!(60);
        b["allowed"] = json!(["ask model", "change project"]);
        b["then"] = json!({"action": "change project", "target": "src/lib.rs"});
        let all = try_plan(vec![step("a", &[]), b]).unwrap();
        let ids: Vec<_> = all.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "part"]);
        assert_eq!(all[2].parent.as_deref(), Some("b"));
        assert_eq!((all[0].deadline, all[1].deadline), (1100, 1060));
        assert_eq!(all[2].deadline, 1050);
        assert_eq!((all[0].worker.as_str(), all[0].attempts), ("dev-1", 2));
        assert_eq!(
            all[1].then,
            Some((Action::WriteProject, "src/lib.rs".into()))
        );
    }

    #[test]
    fn the_shape_of_the_graph_is_checked() {
        no(vec![], "no steps");
        no(vec![step("a", &["b"]), step("b", &["a"])], "circle");
        no(vec![step("a", &["a"])], "circle");
        no(vec![step("a", &["x"])], "not a step it can read");
        no(vec![step("a", &[]), step("b", &["a", "a"])], "twice");
        no(vec![step("a", &[]), step("a", &[])], "used twice");
        no(vec![step("../a", &[])], "step name");
        no(vec![step("", &[])], "step name");
        // Names are taken in the whole run, not only in one group
        no(
            vec![
                with(step("a", &[]), "steps", json!([step("b", &[])])),
                step("b", &[]),
            ],
            "used twice",
        );
        let small = |i: usize, needs: &[&str]| {
            let mut s = step(&format!("s{i}"), needs);
            s["budget"] = json!({"seconds": 1, "tokens": 1, "tool_calls": 0});
            s
        };
        assert!(try_plan((0..8).map(|i| small(i, &[])).collect()).is_ok());
        no((0..9).map(|i| small(i, &[])).collect(), "side by side");
        let chain = |n: usize| -> Vec<Value> {
            (0..n)
                .map(|i| match i {
                    0 => small(0, &[]),
                    _ => small(i, &[&format!("s{}", i - 1)]),
                })
                .collect()
        };
        assert!(try_plan(chain(32)).is_ok());
        no(chain(33), "at most 32");
    }

    #[test]
    fn depth_is_limited() {
        let nest = |levels: u64| {
            let mut s = step(&format!("l{levels}"), &[]);
            for l in (1..levels).rev() {
                let mut outer = with(step(&format!("l{l}"), &[]), "steps", json!([s]));
                outer["budget"]["seconds"] = json!(10 + levels - l);
                s = outer;
            }
            s
        };
        assert!(try_plan(vec![nest(3)]).is_ok());
        no(vec![nest(4)], "levels deep");
        let mut deep = nest(3);
        deep["steps"][0]["steps"][0]["may_split"] = json!(true);
        no(vec![deep], "too deep");
    }

    #[test]
    fn nothing_gets_more_than_what_it_belongs_to() {
        let r = no(
            vec![with(step("a", &[]), "allowed", json!(["pay"]))],
            "which this run may not do",
        );
        assert_eq!(
            (r.action, r.step.as_deref()),
            (Some(Action::Pay), Some("a"))
        );

        let inside = |s: Value| {
            let mut outer = with(step("outer", &[]), "steps", json!([s]));
            outer["budget"]["seconds"] = json!(20);
            outer["within"] = json!(50);
            vec![outer]
        };
        assert!(try_plan(inside(step("c", &[]))).is_ok());
        // The run may change the project, but the outer step may not
        let r = no(
            inside(with(step("c", &[]), "allowed", json!(["change project"]))),
            "which step outer may not do",
        );
        assert_eq!(r.action, Some(Action::WriteProject));
        no(inside(with(step("c", &[]), "within", json!(51))), "later");
        no(
            vec![with(step("a", &[]), "within", json!(u64::MAX))],
            "later",
        );
        for (part, n) in [("seconds", 21), ("tokens", 101), ("tool_calls", 2)] {
            let mut c = step("c", &[]);
            c["budget"][part] = json!(n);
            no(inside(c), "only");
        }
        let mut all_of_it = step("c", &[]);
        all_of_it["budget"]["seconds"] = json!(20);
        no(inside(all_of_it), "no time for the step itself");
        // Each fits, together they do not
        let mut half = step("a", &[]);
        half["budget"]["tokens"] = json!(600);
        let other = with(half.clone(), "id", json!("b"));
        no(vec![half, other], "together");
        // A worker cannot be given what it is not able to do
        let mut research = with(step("a", &[]), "role", json!("research"));
        research["allowed"] = json!(["run tests"]);
        no(vec![research], "not able to do");
    }

    #[test]
    fn hostile_text_is_refused() {
        for text in [
            "",
            "I would do this: {}",
            "{\"steps\": 3}",
            "[]",
            "{\"steps\": [], \"approved\": true}",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
        assert!(read(&"[".repeat(50_000)).is_err());
        assert!(read(&" ".repeat(MOST_PLAN_BYTES + 1)).is_err());
        assert!(read("```json\n{\"steps\": []}\n```").is_ok());
        no(
            vec![with(step("a", &[]), "approved", json!(true))],
            "unknown field",
        );
        no(
            vec![with(step("a", &[]), "role", json!("boss"))],
            "not a valid plan",
        );
        no(
            vec![with(step("a", &[]), "role", json!("security"))],
            "no security worker",
        );
        no(
            vec![with(step("a", &[]), "allowed", json!(["everything"]))],
            "no action",
        );
        no(
            vec![with(step("a", &[]), "goal", json!("x".repeat(4001)))],
            "goal",
        );
        for n in [0, 6] {
            no(vec![with(step("a", &[]), "attempts", json!(n))], "attempts");
        }
        let mut s = step("a", &[]);
        s["budget"]["tokens"] = json!(-1);
        no(vec![s], "not a valid plan");
        let mut s = step("a", &[]);
        s["budget"]["tokens"] = json!(u64::MAX);
        no(vec![s], "only");
        let mut s = step("a", &[]);
        s["budget"]["seconds"] = json!(0);
        no(vec![s], "at least one second");
        no(
            vec![with(
                step("a", &[]),
                "then",
                json!({"action": "change project", "target": "x"}),
            )],
            "not allowed to",
        );
    }
}

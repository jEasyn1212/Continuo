//! G18: whoever was away for a week, or gets more than thirty changes at once, is told what
//! changed before any of it arrives. Nothing goes around that.
use crate::{
    lab::{now, Machine, Pair, SHARED, TWO},
    record::Case,
};
use continuo_core::v2::{
    contract::{Caller, Policy},
    effective::status::Status,
};
use serde_json::{json, Value};
use std::fs;

const WEEK: u64 = 7 * 24 * 3600;

/// The last time this machine saw the repository was this long ago.
fn away(m: &Machine, seconds: u64) {
    let env = m.env();
    let mut status = Status::load(env.paths()).unwrap();
    status.last_remote_check = Some(now() - seconds);
    status.save(&env.lock().unwrap()).unwrap();
}

fn waits(round: &Value) -> Value {
    json!(round["apply"]["summary"]["entries"])
}

#[test]
fn after_a_week_away_the_changes_are_shown_first() {
    let mut case = Case::new("G18-week");
    let pair = Pair::sharing(&SHARED, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    let edit = |text: &str| {
        a.write("note", "rules", None, text);
        a.ok("sync.run", json!({}));
    };
    edit("Label every folder twice.\n");
    // Some minutes for the round itself.
    away(b, WEEK - 600);
    case.fact("almost a week", json!(null), waits(&b.alone()));
    case.tree("almost a week: it arrives", &a.agents(), &b.agents());

    edit("Label every folder in blue.\n");
    let before = b.agents();
    away(b, WEEK);
    let entry = json!(["notes/rules"]);
    case.fact("a week", entry.clone(), waits(&b.alone()));
    case.tree("a week: nothing arrives", &before, &b.agents());

    // The next rounds are not a week away any more, and it still waits.
    case.fact("the next round", entry.clone(), waits(&b.alone()));
    let local = ".config/continuo/local.toml";
    let was = fs::read_to_string(b.home.join(local)).unwrap();
    b.put(local, &format!("auto_apply = \"off\"\n{was}"));
    b.alone();
    b.put(local, &was);
    case.fact("automatic off and on again", entry, waits(&b.alone()));
    for (who, caller) in [
        ("web", Caller::web(Policy::FULL)),
        ("mcp", Caller::mcp(Policy::FULL)),
        ("background", Caller::background(Policy::FULL)),
    ] {
        case.refused(
            &format!("{who} cannot say it was seen"),
            "needs_local_confirmation",
            b.by(caller, "sync.acknowledge", json!({"kind": "summary"})),
        );
    }
    case.tree("still nothing arrived", &before, &b.agents());
    b.ok("sync.acknowledge", json!({"kind": "summary"}));
    b.alone();
    case.tree("seen: it arrives", &a.agents(), &b.agents());
}

#[test]
fn more_than_thirty_changes_are_shown_first() {
    let mut case = Case::new("G18-many");
    let ids: Vec<String> = (0..31).map(|n| format!("rule-{n:02}")).collect();
    let set =
        format!("title = \"Common\"\nalways = {ids:?}\nskills = [\"fold\"]\nmcp = [\"press\"]\n");
    let notes = |count: usize, color: &str| -> Vec<(String, String)> {
        let some = ids.iter().take(count);
        some.map(|id| {
            (
                format!("notes/{id}.md"),
                format!("Fold {id} from {color} paper.\n"),
            )
        })
        .collect()
    };
    let mut files = notes(31, "white");
    files.extend(
        SHARED[1..]
            .iter()
            .map(|(p, t)| (p.to_string(), t.to_string())),
    );
    let common = files.iter_mut().find(|(p, _)| p == "sets/common.toml");
    common.unwrap().1 = set;
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let pair = Pair::sharing(&files, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    let arrive = |count: usize, color: &str| {
        let files = notes(count, color);
        let files: Vec<_> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        pair.by_hand(&files);
        b.alone()
    };

    case.fact("thirty", json!(null), waits(&arrive(30, "blue")));
    a.ok("sync.run", json!({}));
    case.tree("thirty: they arrive", &a.agents(), &b.agents());

    let before = b.agents();
    let entries: Vec<_> = ids.iter().map(|id| format!("notes/{id}")).collect();
    case.fact("thirty-one", json!(entries), waits(&arrive(31, "red")));
    case.tree("thirty-one: nothing arrives", &before, &b.agents());
    b.ok("sync.acknowledge", json!({"kind": "summary"}));
    b.alone();
    a.ok("sync.run", json!({}));
    a.ok("sync.acknowledge", json!({"kind": "summary"}));
    a.ok("sync.run", json!({}));
    case.tree("seen: they arrive", &a.agents(), &b.agents());
}

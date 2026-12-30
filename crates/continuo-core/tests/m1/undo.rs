//! G16: what arrived on Monday is taken back on Wednesday, and what arrived on Tuesday stays.
//! Fifty arrivals, and all of the last thirty days, can still be taken back.
use crate::{
    lab::{now, Machine, Pair, SHARED, TWO},
    record::Case,
};
use continuo_core::v2::{
    contract::Changeset,
    effective::{Ledger, RecordIndex as Record},
    writer::Writer,
};
use serde_json::{json, Value};
use std::fs;

const DAY: u64 = 24 * 3600;
const BOTH: &str = "title = \"Common\"\nalways = [\"rules\", \"persona\"]\nskills = [\"fold\"]\nmcp = [\"press\"]\n";
const PERSONA: (&str, &str) = ("notes/persona.md", "Speak softly.\n");

/// What both agents are told, without marks.
fn texts(m: &Machine) -> [String; 2] {
    [".claude/CLAUDE.md", ".hermes/SOUL.md"].map(|path| {
        let text = fs::read_to_string(m.home.join(path)).unwrap();
        let own = text.lines();
        let own = own.filter(|l| !l.is_empty() && !l.starts_with("<!--"));
        own.collect::<Vec<_>>().join("\n")
    })
}

fn arrives(a: &Machine, b: &Machine, note: &str, text: &str) -> Value {
    a.write("note", note, None, text);
    a.ok("sync.run", json!({}));
    let record = b.alone()["apply"]["record"].clone();
    assert!(record.is_string(), "{note} did not arrive");
    record
}

#[test]
fn only_the_arrival_of_monday_is_taken_back() {
    let mut case = Case::new("G16");
    let mut files = SHARED.to_vec();
    files.push(PERSONA);
    files[4].1 = BOTH;
    let pair = Pair::sharing(&files, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    let monday = arrives(a, b, "rules", "Label every folder twice.\n");
    arrives(a, b, "persona", "Speak up.\n");
    let head = |m: &Machine| m.ok("sync.status", json!({}))["head"].clone();
    let tip = head(b);

    b.ok("sync.undo_apply", json!({ "record": monday }));
    let undone = json!(vec!["Label every folder.\nSpeak up."; 2]);
    case.fact("Tuesday stays", undone.clone(), json!(texts(b)));
    case.fact("only on this machine", tip.clone(), head(b));
    b.alone();
    case.fact("a round later", undone, json!(texts(b)));
    case.fact(
        "the other machine has both",
        json!(vec!["Label every folder twice.\nSpeak up."; 2]),
        json!(texts(a)),
    );
    case.fact("and so does the repository", tip, json!(pair.published()));
}

/// The clock cannot be turned, so what this machine remembers is made older, and longer.
fn remember(m: &Machine, change: impl FnOnce(&mut Vec<Record>)) {
    let env = m.env();
    let (lock, writer) = (env.lock().unwrap(), Writer::new(env.paths()));
    let mut loaded = Ledger::load(env.paths(), &writer).unwrap();
    change(&mut loaded.ledger.records);
    let ledger = loaded.ledger.change(&lock, &loaded.node).unwrap();
    let changes = Changeset {
        changes: vec![ledger],
        ..Default::default()
    };
    writer.apply(&lock, &changes).unwrap();
}

#[test]
fn fifty_arrivals_and_thirty_days_can_be_taken_back() {
    let mut case = Case::new("G16-kept");
    let mut files = SHARED.to_vec();
    files.push(PERSONA);
    files[4].1 = BOTH;
    let pair = Pair::sharing(&files, &TWO);
    let (a, b) = (&pair.a, &pair.b);
    let first = arrives(a, b, "rules", "Label every folder twice.\n");
    let second = arrives(a, b, "persona", "Speak up.\n");
    let old = [first.as_str().unwrap(), second.as_str().unwrap()];
    let kept = || -> Vec<bool> {
        let held = b.ok("sync.held", json!({}));
        let records = held["records"].as_array().unwrap();
        old.map(|id| records.iter().any(|r| r["id"] == id)).to_vec()
    };
    let aged = |records: &mut Vec<Record>, days: u64| {
        for r in records.iter_mut().filter(|r| old.contains(&r.id.as_str())) {
            r.at = now() - days * DAY;
        }
    };

    // 50 and more are newer than the first, which is 29 days old.
    remember(b, |records| {
        aged(records, 29);
        let last = records.last().unwrap().clone();
        records.extend((0..48).map(|n| {
            continuo_core::v2::effective::Record {
                id: format!("between-{n}"),
                kind: last.kind,
                at: last.at,
                commit: last.commit.clone(),
                changes: vec![],
                files: vec![],
                undo: None,
                left: vec![],
                order: Default::default(),
                replaced: vec![],
            }
            .into()
        }));
    });
    arrives(a, b, "rules", "Label every folder in blue.\n");
    case.fact("younger than 30 days", json!([true, true]), json!(kept()));

    // Both are 31 days old; 50 are newer than the first and 49 newer than the second.
    remember(b, |records| {
        aged(records, 31);
        records.retain(|r| r.id != "between-0");
    });
    arrives(a, b, "rules", "Label every folder in red.\n");
    case.fact("among the last 50", json!([false, true]), json!(kept()));

    let gone = b.call("sync.undo_apply", json!({ "record": first }));
    case.refused("the first cannot be taken back", "not_found", gone);
    b.ok("sync.undo_apply", json!({ "record": second }));
    case.fact(
        "the second can",
        json!(vec!["Label every folder in red.\nSpeak softly."; 2]),
        json!(texts(b)),
    );
}

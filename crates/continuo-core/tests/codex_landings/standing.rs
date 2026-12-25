//! Notes of one file are read as one text (§12.9.1): a line nobody touched that starts to act
//! because of what stands before it is asked about, on every way there.
use super::{
    decide::{decide, round, waiting},
    *,
};
use continuo_core::v2::contract::Effect;
use std::collections::BTreeSet;

const DESK: &str = "claude-desk";
const FILE: &str = ".claude-desk/CLAUDE.md";
/// Ends in the middle of its code: what follows is code as well, so nothing reads the plans.
const OPEN: &str = "Fold like this:\n\n```\npaper fold\n";
const PLANS: &str = "See\n@~/plans/secret.md\n";
const LINE: &str = "@~/plans/secret.md";

fn library(lab: &Lab, notes: &[(&str, &str)], always: &str) {
    let texts = notes.iter().map(|(id, body)| {
        let text = note(id, body).into_bytes();
        (format!("notes/{id}.md"), text)
    });
    let set = format!("title = \"Shared\"\nalways = {always}\n").into_bytes();
    let files: Vec<_> = texts
        .chain([("sets/common.toml".to_owned(), set)])
        .collect();
    let files: Vec<_> = files.iter().map(|(p, b)| (&p[..], &b[..], false)).collect();
    lab.reviewed(&files);
}

/// Every landing has the shared notes `house` (which leaves its code open) and `plans`.
fn covered() -> Lab {
    let lab = house();
    library(
        &lab,
        &[("house", OPEN), ("plans", PLANS)],
        r#"["house", "plans"]"#,
    );
    for target in LANDINGS {
        apply(&lab, target);
    }
    round(&lab);
    assert_eq!(waiting(&lab).len(), 0);
    lab
}

fn items(target: impl IntoIterator<Item = &'static str>, id: &str) -> BTreeSet<String> {
    let items = target.into_iter().map(|t| format!("{t}:always:{id}"));
    items.collect()
}

fn all(lab: &Lab) -> Vec<String> {
    SHARED.map(|file| text(lab, file)).to_vec()
}

fn mcp(lab: &Lab, method: &str, params: Value) -> Result<Value, Error> {
    let caller = Caller::mcp(Policy::FULL);
    lab.service.call(&caller, method, params)
}

fn says(shown: &[ConfirmationRequest]) -> bool {
    let effects = shown.iter().flat_map(|s| &s.effects.0);
    let mut about = effects.filter(|e| e.entry.as_deref() == Some("plans"));
    about.any(|e| e.detail.contains(LINE))
}

#[test]
fn a_note_that_ends_its_code_waits_when_the_next_one_would_act() {
    let lab = covered();
    let before = all(&lab);
    let closed = format!("{OPEN}```\n");
    // The preview says what the round does, in every landing: a line of the other note.
    let (preview, written) = edit(&lab, "note", "house", &note("house", &closed));
    for target in LANDINGS {
        let row = row(&preview, target);
        assert_eq!(row["class"], "confirm", "{row:#}");
        assert!(row["effects"].to_string().contains(LINE), "{row:#}");
    }
    assert_eq!(written["apply"]["applied"], json!([]));
    assert_eq!(all(&lab), before);
    let held: BTreeSet<String> = waiting(&lab).into_keys().collect();
    assert_eq!(held, items(LANDINGS, "house"));

    let (accepted, shown) = decide(&lab, "claude-desk:always:house", "accept");
    let accepted = accepted.unwrap();
    assert!(says(&shown), "{shown:?}");
    assert!(text(&lab, FILE).contains(&closed));
    // Taking that back hides the line again; bringing it in once more is asked about.
    done(lab.confirmed("sync.undo_apply", json!({"record": accepted["record"]})));
    assert_eq!(text(&lab, FILE), before[0]);

    // Without a round in between. Nothing in the note itself is of interest.
    let lab = covered();
    library(&lab, &[("house", &closed)], r#"["house", "plans"]"#);
    let plan = lab.ok("local.plan", json!({"target": DESK}));
    assert!(plan["effects"].to_string().contains(LINE), "{plan:#}");
    let refused = mcp(&lab, "local.apply", json!({"target": DESK})).unwrap_err();
    assert_eq!(refused.code, "needs_local_confirmation");
    let applied = apply(&lab, DESK);
    done(lab.confirmed("local.rollback", json!({"receipt": applied["receipt"]})));
    assert_eq!(text(&lab, FILE), before[0]);
}

/// What is before the block of Continuo, or after it, is the person's own; it counts as well.
#[test]
fn the_text_around_the_block_is_part_of_the_file() {
    let lab = house();
    let edge = "<!-- continuo:end -->\n";
    library(
        &lab,
        &[("house", "Fold.\n"), ("desk", OPEN)],
        r#"["house"]"#,
    );
    apply(&lab, DESK);
    let file = text(&lab, FILE).replace(edge, &format!("{edge}\n@~/own/list.md\n"));
    assert!(file.ends_with("@~/own/list.md\n"), "{file}");
    fs::write(lab.home.join(FILE), &file).unwrap();
    library(&lab, &[("desk", &format!("{OPEN}```\n"))], r#"["house"]"#);
    round(&lab);
    assert_eq!(text(&lab, FILE), file);
    let (_, shown) = decide(&lab, "claude-desk:always:desk", "accept");
    let detail = |e: &Effect| e.detail.contains("@~/own/list.md");
    assert!(shown[0].effects.0.iter().any(detail), "{shown:?}");
}

#[test]
fn another_order_waits_when_something_would_act_in_it() {
    let lab = covered();
    let before = all(&lab);
    // Another note of the same files changes along with it, and does not have to wait.
    let trip = "Sort by country.\n";
    library(&lab, &[("trip", trip)], r#"["plans", "house"]"#);
    let plan = lab.ok("local.plan", json!({"target": DESK}));
    assert!(plan["effects"].to_string().contains(LINE), "{plan:#}");
    let refused = mcp(&lab, "local.apply", json!({"target": DESK})).unwrap_err();
    assert_eq!(refused.code, "needs_local_confirmation");

    for _ in 0..2 {
        round(&lab);
        let held: BTreeSet<String> = waiting(&lab).into_keys().collect();
        assert_eq!(held, items(LANDINGS, "plans"));
        assert_eq!(text(&lab, FILE), before[0]);
        assert_eq!(text(&lab, ".codex/AGENTS.md"), before[2]);
        assert_eq!(
            text(&lab, ".claude-trip/CLAUDE.md"),
            before[1].replace(TRIP, trip)
        );
    }
    let rows = lab.ok("sync.held", json!({}))["held"].clone();
    for held in rows.as_array().unwrap() {
        let reasons = json!([
            {"reason": "effect", "kind": "external_reference"},
            {"reason": "order"},
        ]);
        assert_eq!(held["reasons"], reasons, "{held:#}");
        // The text is the same: what differs is the line of the set that has the order.
        let changes = held["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1, "{held:#}");
        assert_eq!(changes[0]["path"], "sets/common.toml", "{held:#}");
        assert!(held["effects"].to_string().contains(LINE), "{held:#}");
    }

    // The three of Codex read one file: it has one order.
    let item = "codex/work:always:plans";
    let (accepted, shown) = decide(&lab, item, "accept");
    let accepted = accepted.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(says(&shown), "{shown:?}");
    let summary = shown[0].summary.join("\n");
    for id in ["codex", "codex/personal", "codex/work"] {
        let line = format!("落点 {id} 里文字的先后改成：plans、house");
        assert!(summary.contains(&line), "{summary}");
    }
    let agents = text(&lab, ".codex/AGENTS.md");
    assert!(agents.find(LINE) < agents.find("```"), "{agents}");
    assert_eq!(text(&lab, FILE), before[0]);
    let rest = ["claude-desk", "claude-trip", "hermes-desk", "hermes-trip"];
    round(&lab);
    let held: BTreeSet<String> = waiting(&lab).into_keys().collect();
    assert_eq!(held, items(rest, "plans"));

    // Back to the order it had, which is not brought up again by itself.
    done(lab.confirmed("sync.undo_apply", json!({"record": accepted["record"]})));
    assert_eq!(text(&lab, ".codex/AGENTS.md"), before[2]);
    // Not wanted here either.
    decide(&lab, "claude-desk:always:plans", "revoke")
        .0
        .unwrap();
    let left: Vec<&str> = rest.into_iter().filter(|t| *t != DESK).collect();
    for _ in 0..2 {
        round(&lab);
        let held: BTreeSet<String> = waiting(&lab).into_keys().collect();
        assert_eq!(held, items(left.clone(), "plans"));
        assert_eq!(text(&lab, ".codex/AGENTS.md"), before[2]);
        assert_eq!(text(&lab, FILE), before[0]);
    }
    // The library goes back: nothing to decide.
    library(&lab, &[], r#"["house", "plans"]"#);
    round(&lab);
    assert_eq!(waiting(&lab).len(), 0);
}

/// A new note goes where the layout has it, also when it was accepted by itself.
#[test]
fn an_accepted_note_is_put_where_it_belongs() {
    let lab = covered();
    let new = [("list", "@~/plans/list.md\n")];
    library(&lab, &new, r#"["house", "list", "plans"]"#);
    round(&lab);
    let held: BTreeSet<String> = waiting(&lab).into_keys().collect();
    assert_eq!(held, items(LANDINGS, "list"));
    decide(&lab, "claude-desk:always:list", "accept").0.unwrap();
    let file = text(&lab, FILE);
    let at = |id: &str| file.find(&format!("continuo:note {id} ")).unwrap();
    assert!(
        at("house") < at("list") && at("list") < at("plans"),
        "{file}"
    );
    round(&lab);
    assert_eq!(text(&lab, FILE), file);
    assert!(waiting(&lab).keys().all(|k| !k.starts_with(DESK)));
}

/// Notes that everybody reads the same wherever they stand change places without a question.
#[test]
fn another_order_of_ordinary_notes_is_just_written() {
    let lab = house();
    let notes = [("house", "Fold.\n"), ("plans", PLANS)];
    library(&lab, &notes, r#"["house", "plans"]"#);
    for target in LANDINGS {
        apply(&lab, target);
    }
    library(&lab, &[], r#"["plans", "house"]"#);
    round(&lab);
    assert_eq!(waiting(&lab).len(), 0);
    for file in SHARED {
        let text = text(&lab, file);
        assert!(text.find(LINE) < text.find("Fold."), "{file}: {text}");
    }
}

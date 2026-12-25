//! What cannot be taken back because of later writes says which ones go first, and taking those
//! back in that order is enough (§12.16).
use super::{
    decide::{decide, fold, round, waiting},
    install::{folded, install},
    *,
};

const AGENTS: &str = ".codex/AGENTS.md";

/// The refusal of `method`, which is the same for its preview when there is one.
fn refused(lab: &Lab, method: &str, params: Value, code: &str) -> Value {
    let (e, shown) = lab.confirmed(method, params.clone());
    let e = e.unwrap_err();
    assert!(shown.is_empty());
    assert_eq!(e.code, code, "{e}");
    let details = e.details.unwrap_or_default();
    if method == "local.rollback" {
        let preview = lab.fail("local.rollback_preview", params, code);
        assert_eq!(preview.details.unwrap_or_default(), details);
    }
    details
}

fn rollback(lab: &Lab, applied: &Value, code: &str) -> Value {
    let params = json!({ "receipt": applied["receipt"] });
    refused(lab, "local.rollback", params, code)
}

/// Takes back what `details` names, each the way it says.
fn follow(lab: &Lab, details: &Value) {
    for row in details["first"].as_array().unwrap() {
        let (method, params) = match row["kind"].as_str().unwrap() {
            "apply" => ("local.rollback", json!({ "receipt": row["receipt"] })),
            "round" => ("sync.undo_apply", json!({ "record": row["record"] })),
            other => panic!("{other}"),
        };
        done(lab.confirmed(method, params));
    }
}

/// `first` without the times, which are of just now.
fn named(details: &Value) -> Value {
    let mut rows = details["first"].clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for row in rows.as_array_mut().into_iter().flatten() {
        let at = row.as_object_mut().unwrap().remove("at").unwrap();
        assert!((now - 300..=now).contains(&at.as_u64().unwrap()), "{at}");
    }
    rows
}

fn applied(of: &Value, items: &[&str]) -> Value {
    json!({ "kind": "apply", "receipt": of["receipt"], "items": items })
}

fn rules(lab: &Lab, text: &str) {
    let text = note("House rules", text);
    lab.reviewed(&[("notes/house.md", text.as_bytes(), false)]);
}

/// Other landings came to read the newer text, or approved it: those applies go first.
#[test]
fn applies_of_other_landings_are_named_newest_first() {
    let lab = house();
    for target in ["codex", "codex/work"] {
        apply(&lab, target);
    }
    let old = text(&lab, AGENTS);
    rules(&lab, "Sweep first.\n");
    let newer = apply(&lab, "codex");
    let work = apply(&lab, "codex/work");
    let personal = apply(&lab, "codex/personal");
    // Nothing of these is in the way.
    apply(&lab, "claude-desk");

    let details = rollback(&lab, &newer, "blocked");
    let first = json!([
        applied(&personal, &["codex/personal:always:house"]),
        applied(&work, &["codex/work:always:house"]),
    ]);
    assert_eq!(named(&details), first, "{details:#}");
    assert!(details["next"].as_str().unwrap().contains("local.rollback"));

    follow(&lab, &details);
    done(lab.confirmed("local.rollback", json!({"receipt": newer["receipt"]})));
    assert_eq!(text(&lab, AGENTS), old);
}

/// Where one of the later writes cannot be taken back any more, taking the others back would not
/// help: the refusal says only what it said before.
#[test]
fn nothing_is_named_when_one_of_them_cannot_go_back() {
    let lab = house();
    for target in ["codex", "codex/work"] {
        apply(&lab, target);
    }
    rules(&lab, "Sweep first.\n");
    let newer = apply(&lab, "codex");
    apply(&lab, "codex/work");
    let personal = apply(&lab, "codex/personal");
    // The copies of its files are cleared, the record of what was approved is there.
    let dir = lab.home.join(".config/continuo/state/writer");
    let end = format!("-{}.json", personal["receipt"].as_str().unwrap());
    let mut files = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path());
    let file = files.find(|f| f.to_str().unwrap().ends_with(&end)).unwrap();
    let receipt: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let entries = receipt["data"]["entries"].as_array().unwrap().iter();
    let native = entries.filter(|e| !e["path"].as_str().unwrap().contains(".config/continuo"));
    let backups: Vec<&str> = native.filter_map(|e| e["backup"].as_str()).collect();
    assert!(!backups.is_empty());
    for name in backups {
        fs::remove_file(dir.join(name)).unwrap();
    }
    let details = rollback(&lab, &newer, "blocked");
    assert_eq!(details["first"], Value::Null, "{details:#}");
    assert_eq!(details["targets"], json!(["codex/personal", "codex/work"]));
    let next = details["next"].as_str().unwrap();
    assert!(next.contains("or change the library"), "{next}");
}

/// The same landing was written again. Somebody else's edit is no write of Continuo, and then
/// taking the later one back would not help.
#[test]
fn a_later_write_of_the_same_file_is_named_unless_somebody_edited_it() {
    let lab = house();
    let first = apply(&lab, "codex");
    let old = text(&lab, AGENTS);
    rules(&lab, "Sweep first.\n");
    let second = apply(&lab, "codex");
    rules(&lab, "Sweep last.\n");
    let third = apply(&lab, "codex");

    let details = rollback(&lab, &first, "external_change");
    let house = ["codex:always:house"];
    assert_eq!(
        named(&details),
        json!([applied(&third, &house), applied(&second, &house)]),
        "{details:#}"
    );

    let now = text(&lab, AGENTS);
    fs::write(lab.home.join(AGENTS), format!("{now}\nMine.\n")).unwrap();
    let details = rollback(&lab, &first, "external_change");
    assert_eq!(details["first"], Value::Null, "{details:#}");
    fs::write(lab.home.join(AGENTS), &now).unwrap();

    // One of them is taken back already.
    done(lab.confirmed("local.rollback", json!({"receipt": third["receipt"]})));
    let details = rollback(&lab, &first, "external_change");
    assert_eq!(named(&details), json!([applied(&second, &house)]));
    follow(&lab, &details);
    assert_eq!(text(&lab, AGENTS), old);
    done(lab.confirmed("local.rollback", json!({"receipt": first["receipt"]})));
    assert!(!lab.home.join(AGENTS).exists());
}

/// Two rounds changed the same line. The older one can go back once the newer has.
#[test]
fn a_later_round_is_named_by_its_record() {
    let lab = house();
    for target in ["claude-desk", "codex"] {
        apply(&lab, target);
    }
    let old = text(&lab, AGENTS);
    let landed = |line: &str| {
        let text = note("House rules", line);
        lab.landed(&[("notes/house.md", text.as_bytes(), false)]);
        let round = lab.ok("sync.run", json!({}));
        assert!(round["apply"]["record"].is_string(), "{round:#}");
        round["apply"]["record"].clone()
    };
    let (older, newer) = (landed("Sweep first.\n"), landed("Sweep last.\n"));

    let undo = json!({ "record": older });
    let details = refused(&lab, "sync.undo_apply", undo.clone(), "blocked");
    // The first entry that cannot go back is reason enough.
    let items = ["claude-desk:always:house"];
    let first = json!([{ "kind": "round", "record": newer, "items": items }]);
    assert_eq!(named(&details), first, "{details:#}");
    assert!(details["next"]
        .as_str()
        .unwrap()
        .contains("sync.undo_apply"));

    follow(&lab, &details);
    assert!(text(&lab, AGENTS).contains("Sweep first."));
    done(lab.confirmed("sync.undo_apply", undo));
    assert_eq!(text(&lab, AGENTS), old);
}

/// Two landings accepted a copy instead of a link in one round, and a third was applied to it
/// since. The round goes back once that apply has.
#[test]
fn an_apply_after_a_decision_is_named_too() {
    let (lab, edge) = folded();
    for target in ["codex", "codex/work"] {
        apply(&lab, target);
    }
    install(
        &lab,
        &["codex", "codex/personal", "codex/work"].map(|t| (t, "copy")),
    );
    round(&lab);
    assert!(waiting(&lab).contains_key(&fold("codex")));
    let decided = done(decide(&lab, &fold("codex"), "accept"));
    assert!(edge.symlink_metadata().unwrap().is_dir());
    let personal = apply(&lab, "codex/personal");

    let undo = json!({ "record": decided["record"] });
    let details = refused(&lab, "sync.undo_apply", undo.clone(), "blocked");
    let first = json!([applied(&personal, &[&fold("codex/personal")])]);
    assert_eq!(named(&details), first, "{details:#}");

    follow(&lab, &details);
    done(lab.confirmed("sync.undo_apply", undo));
    assert!(edge.symlink_metadata().unwrap().is_symlink());
}

/// A skill became a copy and then a link again, so its place looks as the first apply left it and
/// that one can go back at once. The two in between cannot any more, and neither of them is named
/// for the other then.
#[test]
fn a_round_that_cannot_go_back_itself_is_not_named() {
    let (lab, edge) = folded();
    let first = apply(&lab, "codex");
    let turned = ["copy", "symlink"].map(|way| {
        install(
            &lab,
            &["codex", "codex/personal", "codex/work"].map(|t| (t, way)),
        );
        round(&lab);
        done(decide(&lab, &fold("codex"), "accept"))["record"].clone()
    });
    let undo = json!({ "record": turned[0] });
    let details = refused(&lab, "sync.undo_apply", undo.clone(), "blocked");
    let items = [fold("codex")];
    let last = json!([{ "kind": "round", "record": turned[1], "items": items }]);
    assert_eq!(named(&details), last, "{details:#}");

    done(lab.confirmed("local.rollback", json!({"receipt": first["receipt"]})));
    assert!(edge.symlink_metadata().is_err());
    for record in &turned {
        let undo = json!({ "record": record });
        let details = refused(&lab, "sync.undo_apply", undo, "blocked");
        assert_eq!(details["first"], Value::Null, "{details:#}");
    }
}

/// The same with a text that was changed and changed back.
#[test]
fn an_apply_that_cannot_go_back_itself_is_not_named() {
    let lab = house();
    let first = apply(&lab, "codex");
    let original = fs::read(lab.library().join("notes/house.md")).unwrap();
    rules(&lab, "Sweep first.\n");
    let second = apply(&lab, "codex");
    lab.reviewed(&[("notes/house.md", &original, false)]);
    let third = apply(&lab, "codex");
    let details = rollback(&lab, &second, "external_change");
    let house = ["codex:always:house"];
    assert_eq!(named(&details), json!([applied(&third, &house)]));

    done(lab.confirmed("local.rollback", json!({"receipt": first["receipt"]})));
    assert!(!lab.home.join(AGENTS).exists());
    let details = rollback(&lab, &second, "external_change");
    assert_eq!(details["first"], Value::Null, "{details:#}");
}

/// One of the later writes took the text away: it is named like the one that brought another.
#[test]
fn a_later_removal_is_named_too() {
    let lab = house();
    let first = apply(&lab, "codex");
    let set = fs::read(lab.library().join("sets/common.toml")).unwrap();
    lab.reviewed(&[("sets/common.toml", b"title = \"Shared\"\n", false)]);
    let second = apply(&lab, "codex");
    assert!(!text(&lab, AGENTS).contains("Label every folder."));
    lab.reviewed(&[("sets/common.toml", &set, false)]);
    rules(&lab, "Sweep first.\n");
    let third = apply(&lab, "codex");

    let details = rollback(&lab, &first, "external_change");
    let house = ["codex:always:house"];
    assert_eq!(
        named(&details),
        json!([applied(&third, &house), applied(&second, &house)]),
        "{details:#}"
    );
    follow(&lab, &details);
    done(lab.confirmed("local.rollback", json!({"receipt": first["receipt"]})));
    assert!(!lab.home.join(AGENTS).exists());
}

//! A connection that runs code straight out of the library (§12.16). That code is part of what
//! this machine approved: nothing moves the approved commit over a change of it unless the
//! person was told which connection loads it and which files changed.
use super::{
    decide::{round, waiting, LEDGER},
    *,
};

const TARGET: &str = "claude-desk";
const CRANE: &str = "claude-desk:mcp:crane";
/// In a skill no landing installs: only the connection has to do with it.
const SERVER: &str = "skills/tool/server.py";

fn code(lab: &Lab, text: &str) -> String {
    lab.reviewed(&[(SERVER, text.as_bytes(), false)])
}

/// Two landings are applied with a connection that runs [`SERVER`].
fn loading() -> (Lab, String) {
    let lab = house();
    let skill = b"---\nname: tool\ndescription: Folds.\n---\n\nFold.\n";
    let crane = format!("transport = \"stdio\"\ncommand = \"python3\"\nargs = [\"{SERVER}\"]\n");
    let common = b"title = \"Shared\"\nalways = [\"house\"]\nmcp = [\"crane\"]\n";
    lab.reviewed(&[
        ("skills/tool/SKILL.md", skill, false),
        ("mcp/crane.toml", crane.as_bytes(), false),
        ("sets/common.toml", common, false),
    ]);
    let head = code(&lab, "one = 1\n");
    apply(&lab, TARGET);
    apply(&lab, "claude-trip");
    assert_eq!(approved(&lab, TARGET), head);
    (lab, head)
}

/// The commit this machine approved the connection of `target` at.
fn approved(lab: &Lab, target: &str) -> String {
    let ledger: Value = serde_json::from_str(&text(lab, LEDGER)).unwrap();
    let commit = &ledger["landings"][target]["commits"]["mcp:crane"];
    commit
        .as_str()
        .unwrap_or_else(|| panic!("{ledger:#}"))
        .to_owned()
}

/// The only effect names the connection and the file that changed.
fn named(effects: &Value) {
    let all = effects.as_array().unwrap();
    assert_eq!(all.len(), 1, "{effects:#}");
    assert_eq!(all[0]["kind"], "executable_content", "{effects:#}");
    assert_eq!(all[0]["entry"], "crane", "{effects:#}");
    let detail = all[0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("「crane」") && detail.contains(SERVER),
        "{detail}"
    );
    assert!(!detail.contains("SKILL.md"), "{detail}");
}

#[test]
fn applying_says_that_the_code_changed() {
    let (lab, old) = loading();
    let skill = b"---\nname: tool\ndescription: Folds.\n---\n\nFold twice.\n";
    lab.reviewed(&[("skills/tool/SKILL.md", skill, false)]);
    let head = code(&lab, "two = 2\n");

    let params = json!({ "target": TARGET });
    let plan = lab.ok("local.plan", params.clone());
    for file in plan["files"].as_array().unwrap() {
        assert_eq!(file["change"], "unchanged", "{plan:#}");
    }
    named(&plan["effects"]);
    for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
        let refused = lab.service.call(&caller, "local.apply", params.clone());
        assert_eq!(refused.unwrap_err().code, "needs_local_confirmation");
    }
    assert_eq!(approved(&lab, TARGET), old);

    let (result, shown) = grades::check("local.apply mcp and script", || {
        lab.confirmed("local.apply", params.clone())
    });
    done((result, shown.clone()));
    named(&serde_json::to_value(&shown[0].effects).unwrap());
    assert_eq!(approved(&lab, TARGET), head);
    assert_eq!(lab.ok("local.plan", params)["effects"], json!([]));

    // That was one landing. The other one still has to be asked.
    assert_eq!(approved(&lab, "claude-trip"), old);
    round(&lab);
    assert_eq!(approved(&lab, "claude-trip"), old);
    let held = waiting(&lab);
    assert!(held.contains_key("claude-trip:mcp:crane") && !held.contains_key(CRANE));
}

/// Taking an apply back and forth moves the approved commit along, and says so both times.
#[test]
fn rolling_back_says_it_too() {
    let (lab, old) = loading();
    // Only an apply that wrote an agent's file can be taken back.
    let desk = note("Desk", "Use the green swatches.\n");
    lab.reviewed(&[("notes/desk.md", desk.as_bytes(), false)]);
    let head = code(&lab, "two = 2\n");
    let mut last = apply(&lab, TARGET)["receipt"].clone();
    assert_eq!(approved(&lab, TARGET), head);
    for commit in [&old, &head] {
        let params = json!({ "receipt": last });
        let preview = lab.ok("local.rollback_preview", params.clone());
        named(&preview["effects"]);
        let (result, shown) = grades::check("local.rollback script", || {
            lab.confirmed("local.rollback", params)
        });
        last = done((result, shown))["receipt"].clone();
        assert_eq!(approved(&lab, TARGET), *commit);
    }
}

/// Rounds, decisions about something else and another layout leave it where it is.
#[test]
fn nothing_else_moves_it() {
    let (lab, old) = loading();
    let house = note("House rules", "Run !`paper-date`.\n");
    let layout = LAYOUT.replace("Paper house", "Other house");
    lab.reviewed(&[
        ("notes/house.md", house.as_bytes(), false),
        ("layouts/other.toml", layout.as_bytes(), false),
    ]);
    let head = code(&lab, "two = 2\n");
    let stays = |what: &str| {
        assert_eq!(approved(&lab, TARGET), old, "{what}");
        assert!(waiting(&lab).contains_key(CRANE), "{what}");
    };
    round(&lab);
    stays("a round");
    let item = json!({"item": "claude-desk:always:house", "decision": "accept"});
    done(lab.confirmed("sync.decide", item));
    assert!(text(&lab, ".claude-desk/CLAUDE.md").contains("paper-date"));
    stays("another decision");
    let refused = lab.fail("local.plan", json!({ "target": TARGET }), "blocked");
    assert_eq!(refused.details.unwrap()["items"], json!([CRANE]));
    let preview = lab.ok("layout.preview_switch", json!({"layout": "other"}));
    let select = json!({"layout": "other", "plan": preview["digest"]});
    done(lab.confirmed("layout.select", select));
    stays("another layout");

    let accept = json!({"item": CRANE, "decision": "accept"});
    let (result, shown) = lab.confirmed("sync.decide", accept);
    let record = done((result, shown.clone()))["record"].clone();
    named(&serde_json::to_value(&shown[0].effects).unwrap());
    assert_eq!(approved(&lab, TARGET), head);
    let undo = json!({ "record": record });
    let (result, shown) = grades::check("sync.undo_apply script", || {
        lab.confirmed("sync.undo_apply", undo)
    });
    done((result, shown.clone()));
    named(&serde_json::to_value(&shown[0].effects).unwrap());
    assert_eq!(approved(&lab, TARGET), old);
}

#[test]
fn a_takeover_says_it_too() {
    let (lab, old) = loading();
    code(&lab, "two = 2\n");
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{:#}", preview["blockers"]);
    let effects = preview["effects"].as_array().unwrap().iter();
    let code: Vec<&Value> = effects
        .filter(|e| e["kind"] == "executable_content")
        .collect();
    named(&json!(code));
    assert_eq!(approved(&lab, TARGET), old);
}

/// Words that change next to it are no code, and the commit goes along without a question.
#[test]
fn words_do_not_count() {
    let (lab, old) = loading();
    let text = note("House rules", "Label every folder.\n");
    let head = lab.reviewed(&[("notes/house.md", text.as_bytes(), false)]);
    assert_ne!(old, head);
    let params = json!({ "target": TARGET });
    assert_eq!(lab.ok("local.plan", params.clone())["effects"], json!([]));
    let mcp = Caller::mcp(Policy::FULL);
    lab.service.call(&mcp, "local.apply", params).unwrap();
    assert_eq!(approved(&lab, TARGET), head);
}

//! What was taken away and comes back with a rollback is new to the agent (§12.16): commands,
//! imports, permission fields and scripts are graded as `sync.undo_apply` grades them, whichever
//! write is taken back.
use super::{
    install::{folded, install},
    *,
};
use continuo_core::v2::contract::Assurance;
use std::collections::BTreeSet;

const DESK_MD: &str = ".claude-desk/CLAUDE.md";
const TARGET: &str = "claude-desk";
const RUNS: &str = "Write the test first.\n!`paper-date`\n";
const LOADS: &str = "Write the test first.\n@~/paper-extra.md\n";
const PLAIN: &str = "Write the test first.\n";

fn house_says(lab: &Lab, body: &str) {
    let text = note("House rules", body);
    lab.reviewed(&[("notes/house.md", text.as_bytes(), false)]);
}

fn kinds(effects: &Value) -> BTreeSet<String> {
    let effects = effects.as_array().unwrap();
    let kind = |e: &Value| e["kind"].as_str().unwrap().to_owned();
    effects.iter().map(kind).collect()
}

/// Taking `receipt` back brings `expected` with it: it is previewed, callers that cannot confirm
/// get nowhere, and macOS verifies the device owner. Returns the previewed effects.
fn asks(lab: &Lab, receipt: &Value, expected: &[&str], there: impl Fn() -> bool) -> Value {
    let preview = lab.ok("local.rollback_preview", json!({ "receipt": receipt }));
    let found = kinds(&preview["effects"]);
    for kind in expected {
        assert!(found.contains(*kind), "{kind} not in {preview:#}");
    }
    let params = json!({"receipt": receipt, "plan": preview["binding"]});
    for caller in [Caller::mcp(Policy::FULL), Caller::cli_batch(Policy::FULL)] {
        let refused = lab.service.call(&caller, "local.rollback", params.clone());
        assert_eq!(refused.unwrap_err().code, "needs_local_confirmation");
        assert!(!there(), "{expected:?} came back unasked");
    }
    let (result, shown) = lab.confirmed("local.rollback", params);
    done((result, shown.clone()));
    assert_eq!(shown[0].effects.assurance(), Assurance::Owner);
    assert!(there());
    preview["effects"].clone()
}

#[test]
fn an_entry_that_was_taken_away_comes_back_like_a_new_one() {
    for (body, kind) in [(RUNS, "dynamic_command"), (LOADS, "external_reference")] {
        let lab = house();
        house_says(&lab, body);
        apply(&lab, TARGET);
        let with = text(&lab, DESK_MD);
        lab.reviewed(&[("sets/common.toml", b"title = \"Shared\"\n", false)]);
        let gone = apply(&lab, TARGET);
        assert!(!text(&lab, DESK_MD).contains("Write the test"));
        let effects = asks(&lab, &gone["receipt"], &[kind], || {
            text(&lab, DESK_MD) == with
        });
        // Once, by the entry's name and with the line itself.
        let named: Vec<&Value> = effects.as_array().unwrap().iter().collect();
        assert_eq!(named.len(), 1, "{effects}");
        assert_eq!(named[0]["entry"], "house");
        assert!(effects.to_string().contains("paper-"), "{effects}");
    }
}

#[test]
fn a_line_that_was_taken_out_comes_back_like_a_new_one() {
    let lab = house();
    house_says(&lab, RUNS);
    apply(&lab, TARGET);
    let with = text(&lab, DESK_MD);
    house_says(&lab, PLAIN);
    let gone = apply(&lab, TARGET);
    assert!(text(&lab, DESK_MD).contains("Write the test"));
    let there = || text(&lab, DESK_MD) == with;
    asks(&lab, &gone["receipt"], &["dynamic_command"], there);
}

/// Plain text still goes back without a question, also in a note next to one that runs a
/// command and does not change.
#[test]
fn plain_text_goes_back_without_a_question() {
    let lab = house();
    house_says(&lab, RUNS);
    apply(&lab, TARGET);
    let before = text(&lab, DESK_MD);
    let desk = note("Desk", "Use the green swatches.\n");
    lab.reviewed(&[("notes/desk.md", desk.as_bytes(), false)]);
    let green = apply(&lab, TARGET);
    let params = json!({ "receipt": green["receipt"] });
    let preview = lab.ok("local.rollback_preview", params.clone());
    assert_eq!(preview["effects"], json!([]));
    let caller = Caller::mcp(Policy::FULL);
    lab.service.call(&caller, "local.rollback", params).unwrap();
    assert_eq!(text(&lab, DESK_MD), before);
}

#[test]
fn a_skill_comes_back_with_its_permissions_and_scripts() {
    let skill =
        "---\nname: fold\ndescription: Folds.\nallowed-tools: Bash(*)\n---\n\n!`paper-date`\n";
    for way in ["copy", "symlink"] {
        let (lab, _) = folded();
        lab.reviewed(&[
            ("skills/fold/SKILL.md", skill.as_bytes(), false),
            // Neither has the executable bit nor a name that says it is a program.
            ("skills/fold/lib/steps.txt", b"fold\n", false),
        ]);
        install(&lab, &[(TARGET, way)]);
        apply(&lab, TARGET);
        let at = lab.home.join(".claude-desk/skills/fold/SKILL.md");
        assert!(at.is_file());
        let none = b"title = \"Shared\"\nalways = [\"house\"]\n";
        lab.reviewed(&[("sets/common.toml", none, false)]);
        let gone = apply(&lab, TARGET);
        assert!(!at.exists());
        let expected = ["tool_permission", "dynamic_command", "executable_content"];
        let effects = asks(&lab, &gone["receipt"], &expected, || at.is_file());
        for kind in expected {
            let said = |e: &&Value| e["kind"] == kind;
            let times = effects.as_array().unwrap().iter().filter(said).count();
            assert_eq!(times, 1, "{way} {kind}: {effects}");
        }
    }
}

/// The bytes decide, not what the library or the receipts say was written: this command was
/// typed into the file by hand, and putting the library's text back took it out.
#[test]
fn a_command_only_the_file_ever_had_asks_too() {
    let lab = house();
    house_says(&lab, PLAIN);
    apply(&lab, TARGET);
    let mine = text(&lab, DESK_MD).replace(PLAIN, RUNS);
    fs::write(lab.home.join(DESK_MD), &mine).unwrap();
    let status = lab.ok("local.status", json!({}));
    let targets = status["targets"].as_array().unwrap();
    let rows = targets.iter().find(|t| t["target"] == TARGET).unwrap();
    let rows = rows["regions"].as_array().unwrap();
    let region = &rows.iter().find(|r| r["status"] == "edited").unwrap()["region"];
    let restored = done(lab.confirmed(
        "local.reclaim",
        json!({
            "target": TARGET, "action": "restore",
            "path": region["path"], "locator": region["locator"],
        }),
    ));
    assert!(!text(&lab, DESK_MD).contains("paper-date"));
    let there = || text(&lab, DESK_MD) == mine;
    asks(&lab, &restored["receipt"], &["dynamic_command"], there);
}

/// Text an agent loads on demand is not in its own files, only a line that leads to it.
#[test]
fn text_behind_an_index_line_is_judged_as_well() {
    let lab = house();
    lab.reviewed(&[(
        "notes/steps.md",
        note("Steps", "First !`paper-date`.\n").as_bytes(),
        false,
    )]);
    let more = "title = \"Shared\"\nalways = [\"house\"]\n\n[[on_demand]]\nnote = \"steps\"\nwhen = \"folding\"\n";
    for target in ["codex", "hermes-desk"] {
        lab.reviewed(&[("sets/common.toml", more.as_bytes(), false)]);
        apply(&lab, target);
        let less = b"title = \"Shared\"\nalways = [\"house\"]\n";
        lab.reviewed(&[("sets/common.toml", less, false)]);
        let gone = apply(&lab, target);
        let preview = lab.ok(
            "local.rollback_preview",
            json!({ "receipt": gone["receipt"] }),
        );
        let found = kinds(&preview["effects"]);
        assert!(found.contains("dynamic_command"), "{target}: {preview:#}");
    }
}

/// The same change taken back through both doors: whatever an undo asks about, so does the
/// rollback of an ordinary write.
#[test]
fn a_rollback_asks_about_everything_an_undo_asks_about() {
    let head = |more: &str| format!("---\nname: fold\ndescription: Folds.\n{more}---\n\nFold.\n");
    // It loads no code of the library, which a rollback could not bring back.
    let crane = |cmd: &str| format!("transport = \"stdio\"\ncommand = \"/opt/paper/{cmd}\"\n");
    let old = [
        (
            "notes/house.md",
            note("House rules", &format!("{RUNS}@~/paper-extra.md\n")),
            false,
        ),
        (
            "skills/fold/SKILL.md",
            head("allowed-tools: Bash(*)\n"),
            false,
        ),
        (
            "skills/fold/scripts/run.sh",
            "#!/bin/sh\necho one\n".into(),
            true,
        ),
        ("skills/fold/data.txt", "one\n".into(), false),
        ("mcp/crane.toml", crane("paper-crane"), false),
    ];
    let new = [
        ("notes/house.md", note("House rules", PLAIN), false),
        ("skills/fold/SKILL.md", head(""), false),
        (
            "skills/fold/scripts/run.sh",
            "#!/bin/sh\necho two\n".into(),
            false,
        ),
        ("skills/fold/data.txt", "two\n".into(), false),
        ("mcp/crane.toml", crane("other-crane"), false),
    ];
    let set = b"title = \"Shared\"\nalways = [\"house\"]\nskills = [\"fold\"]\nmcp = [\"crane\"]\n";
    let start = || {
        let lab = house();
        let mut files: Vec<_> = old.iter().map(|(p, t, x)| (*p, t.as_bytes(), *x)).collect();
        files.push(("sets/common.toml", set, false));
        lab.reviewed(&files);
        install(&lab, &[(TARGET, "copy")]);
        apply(&lab, TARGET);
        let files: Vec<_> = new.iter().map(|(p, t, x)| (*p, t.as_bytes(), *x)).collect();
        lab.reviewed(&files);
        lab
    };
    let asked = |effects: &Value| -> BTreeSet<(String, String)> {
        let part = |e: &Value, name: &str| e[name].as_str().map(str::to_owned);
        let effects = effects.as_array().unwrap().iter();
        effects
            .filter_map(|e| Some((part(e, "kind")?, part(e, "entry")?)))
            .collect()
    };

    let lab = start();
    // The note only lost its command and its import, so the round applied it by itself.
    let mut records = vec![lab.ok("sync.run", json!({}))["apply"]["record"].clone()];
    assert!(records[0].is_string(), "{records:?}");
    loop {
        // The other landings of the layout were never applied here.
        let held = lab.ok("sync.held", json!({}));
        let mut held = held["held"].as_array().unwrap().iter();
        let ours = |row: &&Value| row["item"].as_str().unwrap().starts_with(TARGET);
        let Some(row) = held.find(ours) else {
            break;
        };
        let accept = json!({"item": row["item"], "decision": "accept"});
        records.push(done(lab.confirmed("sync.decide", accept))["record"].clone());
    }
    let mut undone = BTreeSet::new();
    for record in records.iter().rev() {
        let (result, shown) = grades::check("sync.undo_apply script", || {
            lab.confirmed("sync.undo_apply", json!({ "record": record }))
        });
        done((result, shown.clone()));
        undone.extend(asked(&serde_json::to_value(&shown[0].effects).unwrap()));
    }
    assert!(undone.len() > 5, "{undone:?}");

    let lab = start();
    let newer = apply(&lab, TARGET);
    let params = json!({ "receipt": newer["receipt"] });
    let preview = lab.ok("local.rollback_preview", params);
    let missing: Vec<_> = undone
        .difference(&asked(&preview["effects"]))
        .cloned()
        .collect();
    assert_eq!(missing, [], "{preview:#}");
}

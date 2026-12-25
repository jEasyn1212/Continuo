//! Between an import and the first apply or takeover the agents' files are the person's: sync
//! fetches, merges, pushes and moves the checkout on, and no round writes such a landing or
//! freezes anything for it.
use super::{
    given_back::{furnished, DESK, FOLD},
    *,
};
use continuo_core::v2::{
    contract::{Changeset, NodeState},
    effective::{ledger_path, Ledger},
    writer::Writer,
};
use std::os::unix::fs::symlink;

impl House {
    /// The landings `local.status` says nobody applied here yet; the round agrees.
    fn untouched(&self) -> Vec<String> {
        let id = |v: &Value| v.as_str().unwrap().to_owned();
        let status = self.ok("local.status", json!({}));
        let rows = status["targets"].as_array().unwrap().iter();
        let mut marked: Vec<String> = rows
            .filter(|row| row["not_started"] == true)
            .map(|row| id(&row["target"]))
            .collect();
        marked.sort();
        let round = self.ok("sync.run", json!({}));
        let passed = round["apply"]["not_started"].as_array();
        let passed: Vec<String> = passed.into_iter().flatten().map(id).collect();
        assert_eq!(marked, passed, "{round:#}");
        marked
    }

    /// Rounds run, nothing fails, waits or is left behind.
    fn rounds(&self) {
        for _ in 0..3 {
            self.follows();
            assert_eq!(self.ok("sync.held", json!({}))["held"], json!([]));
        }
        let status = self.ok("sync.status", json!({}));
        assert_eq!(
            (&status["failure"], &status["unpushed"]),
            (&Value::Null, &json!(0)),
            "{status:#}"
        );
    }

    /// The ledger as a version that did not keep this record wrote it.
    fn forget_starts(&self) {
        let env = ServiceEnv::new(self.home.clone(), LegacyDirs::new(&self.home, None)).unwrap();
        let writer = Writer::new(env.paths());
        let path = ledger_path(env.paths());
        let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(old.as_object_mut().unwrap().remove("started").is_some());
        let node = NodeState::file_mode(serde_json::to_vec(&old).unwrap(), 0o600);
        let lock = env.lock().unwrap();
        let loaded = Ledger::load(env.paths(), &writer).unwrap();
        let mut change = loaded.ledger.change(&lock, &loaded.node).unwrap();
        change.after = Some(node);
        let changes = vec![change];
        let set = Changeset {
            changes,
            links: Vec::new(),
            reverts: None,
        };
        writer.apply(&lock, &set).unwrap();
    }
}

const ALL: [&str; 3] = ["claude-code", "codex", "hermes"];

/// As long as [`DESK`].
const CODEX: &str = "Codex rules.\nFold along the line before you cut it.\n";

/// Only texts, no skill in the way: this is where a round used to write next to the original.
#[test]
fn rounds_after_an_import_write_no_text() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", DESK);
    house.put("paper/cx/AGENTS.md", CODEX);
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    let original = everything(&house);
    house.rounds();
    assert_eq!(house.untouched(), ALL);

    let id = "codex-instructions";
    let entry = house.ok("library.read", json!({"kind": "note", "id": id}));
    let edit = json!({
        "kind": "note", "id": id, "content": "New codex rules.\n", "expected": entry["version"],
    });
    let mut look = edit.clone();
    look["action"] = json!("write");
    let impact = house.ok("library.preview", look);
    for row in impact["targets"].as_array().unwrap() {
        assert_eq!(
            row["reasons"],
            json!([{"reason": "not_started"}]),
            "{row:#}"
        );
        assert_eq!(row["files"], json!([]));
    }
    assert_eq!(house.ok("library.write", edit)["apply"]["held"], json!([]));
    house.pushed_by_another("notes/claude-code-instructions.md", "New desk rules.\n");
    house.rounds();
    assert_eq!(everything(&house), original);

    house.take_over();
    assert_eq!(house.untouched(), Vec::<String>::new());
    for (path, old, new) in [
        ("paper/cc/CLAUDE.md", "Desk rules.", "New desk rules."),
        ("paper/cx/AGENTS.md", "Codex rules.", "New codex rules."),
    ] {
        assert_eq!((house.times(path, old), house.times(path, new)), (0, 1));
    }
    house.write_note(id, "Newest codex rules.\n");
    assert_eq!(house.times("paper/cx/AGENTS.md", "Newest codex rules."), 1);
}

/// The agent has the skill already, as on a computer an earlier tool looks after: rounds used
/// to fail there, and after one more edit nothing got out of it any more.
#[test]
fn a_skill_of_the_same_name_stops_neither_sync_nor_the_takeover() {
    let house = furnished();
    // A second one is a link an earlier tool made, and stays what it is.
    house.put(
        "tools/crane/SKILL.md",
        "---\nname: crane\ndescription: C\n---\n\nTwice.\n",
    );
    let crane = house.home.join("paper/cc/skills/crane");
    symlink(house.home.join("tools/crane"), &crane).unwrap();
    let original = everything(&house);
    let link = fs::read_link(&crane).unwrap();
    house.rounds();
    house.write_note("claude-code-instructions", "New desk rules.\n");
    house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", "Thrice."));
    house.pushed_by_another("notes/hermes-soul.md", "A calmer soul.\n");
    house.rounds();
    assert_eq!(house.untouched(), ALL);
    assert_eq!(everything(&house), original);
    assert_eq!(fs::read_link(&crane).unwrap(), link);

    house.take_over();
    assert_eq!(house.untouched(), Vec::<String>::new());
    let text = "paper/cc/CLAUDE.md";
    assert_eq!(
        (
            house.times(text, "Desk rules."),
            house.times(text, "New desk rules.")
        ),
        (0, 1)
    );
    assert_eq!(house.times("paper/hm/SOUL.md", "A calmer soul."), 1);
    assert!(house
        .read("paper/cc/skills/fold/SKILL.md")
        .contains("Thrice."));
    assert_eq!(
        house.read("paper/cc/skills/crane/SKILL.md").lines().count(),
        6
    );
    house.rounds();
}

/// Applying is what starts a landing, for that landing only, and asks a person first. It counts
/// also when there is nothing to write, and it is undone together with the apply.
#[test]
fn a_landing_starts_with_its_own_apply() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", DESK);
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    let desk = json!({"target": "claude-code"});
    let mcp = Caller::mcp(Policy::FULL);
    let e = house.service.call(&mcp, "local.apply", desk.clone());
    assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
    assert_eq!(house.untouched(), ["claude-code", "hermes"]);

    house.ok("local.apply", desk.clone());
    assert_eq!(house.untouched(), ["hermes"]);
    assert_eq!(house.ok("local.apply", desk)["receipt"], Value::Null);
    house.write_note("claude-code-instructions", "New desk rules.\n");
    house.write_note("hermes-soul", "A calmer soul.\n");
    assert_eq!(house.times("paper/cc/CLAUDE.md", "New desk rules."), 1);
    assert_eq!(house.read("paper/hm/SOUL.md"), "Soul.\n");

    // Nothing of the library is for Hermes any more.
    let set = house.at_main("sets/common.toml").unwrap();
    let without = set.replace("hermes-soul = [\"hermes\"]", "hermes-soul = [\"codex\"]");
    assert_ne!(without, set);
    house.pushed_by_another("sets/common.toml", &without);
    house.rounds();
    assert_eq!(house.untouched(), ["hermes"]);
    let done = house.ok("local.apply", json!({"target": "hermes"}));
    assert_eq!(done["writes"], 0, "{done:#}");
    assert_eq!(house.untouched(), Vec::<String>::new());
    house.pushed_by_another("sets/common.toml", &set);
    house.rounds();
    assert_eq!(house.times("paper/hm/SOUL.md", "A calmer soul."), 1);
}

/// A computer that was in use before this record existed goes on as it did; one that only
/// imported does not start by itself.
#[test]
fn what_was_applied_before_the_record_existed_goes_on() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", DESK);
    house.put("paper/hm/SOUL.md", "Soul.\n");
    house.import_all();
    house.ok("local.apply", json!({"target": "claude-code"}));
    house.forget_starts();
    assert_eq!(house.untouched(), ["hermes"]);
    house.write_note("claude-code-instructions", "New desk rules.\n");
    house.write_note("hermes-soul", "A calmer soul.\n");
    assert_eq!(house.times("paper/cc/CLAUDE.md", "New desk rules."), 1);
    assert_eq!(house.read("paper/hm/SOUL.md"), "Soul.\n");
}

/// Codex and one of its profiles read the same `AGENTS.md`. The one that is applied keeps the
/// file up to date; the profile's own file, and its place among the readers, wait for the person.
#[test]
fn a_shared_file_follows_the_landing_that_started() {
    let house = House::new();
    house.put("paper/cx/AGENTS.md", LABELS);
    house.put("paper/cx/work.config.toml", "model = \"paper-1\"\n");
    let one = json!([{"agent": "codex", "root": "~/paper/cx"}]);
    let found = house.ok("import.batch_preview", json!({"sources": one}));
    house.import(one, house.suggested(&found));
    house.ok("local.apply", json!({"target": "codex"}));

    let two = json!([
        {"agent": "codex", "root": "~/paper/cx"},
        {"agent": "codex", "root": "~/paper/cx", "native_profile": "work"},
    ]);
    let ask = json!({"sources": two, "choices": {}, "connect": true});
    let preview = house.ok("import.batch_preview", ask.clone());
    let mut commit = ask;
    commit["preview"] = preview["digest"].clone();
    house.ok("import.batch_commit", commit);
    house.rounds();
    let new = house.untouched();
    assert_eq!(new.len(), 1, "{new:?}");

    let own = house.read("paper/cx/work.config.toml");
    let id = house.ok("library.list", json!({"kind": "note"}))["entries"][0]["id"].clone();
    house.write_note(id.as_str().unwrap(), "Write labels on one side.\n");
    house.rounds();
    assert_eq!(
        house.times("paper/cx/AGENTS.md", "Write labels on one side."),
        1
    );
    assert_eq!(house.read("paper/cx/work.config.toml"), own);
    let readers = || -> Vec<String> {
        let env = ServiceEnv::new(house.home.clone(), LegacyDirs::new(&house.home, None)).unwrap();
        let owned = Writer::new(env.paths()).ownership().unwrap();
        owned[&house.home.join("paper/cx/AGENTS.md")][0]
            .readers
            .clone()
    };
    assert_eq!(readers(), ["codex"]);
    house.ok("local.apply", json!({"target": new[0]}));
    assert_eq!(readers(), ["codex", "codex/work"]);
    assert_eq!(house.untouched(), Vec::<String>::new());
}

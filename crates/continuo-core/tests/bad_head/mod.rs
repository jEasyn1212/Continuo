//! A skill whose `SKILL.md` has a head that cannot be read, most often a description with a
//! colon and no quotes. It waits by itself, with the reason: at the import, and in the library.
use super::{
    given_back::{desk, furnished, FOLD},
    *,
};
use continuo_core::format_v1::Set;

const ORIGINAL: &str = "---\nname: fold\ndescription: Use when: folding\n---\n\nOnce.\n";
const QUOTED: &str = "---\nname: fold\ndescription: \"Use when: folding\"\n---\n\nOnce.\n";
const AT: &str = "paper/cc/skills/fold/SKILL.md";

impl House {
    /// The three agents with a text each, and `fold` as Claude Code puts up with it.
    fn tolerant() -> Self {
        let house = Self::new();
        house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
        house.put("paper/cx/AGENTS.md", "Codex rules.\n");
        house.put("paper/hm/SOUL.md", "Soul.\n");
        house.put(AT, ORIGINAL);
        house
    }

    fn waiting_rows(&self) -> Vec<Value> {
        let held = self.ok("sync.held", json!({}));
        held["held"].as_array().unwrap().clone()
    }

    /// `fold` waits at Claude Code, and nothing else does. It is not a removal.
    fn only_fold_waits(&self) -> Value {
        let held = self.waiting_rows();
        assert_eq!(held.len(), 1, "{held:#?}");
        let row = held.into_iter().next().unwrap();
        assert_eq!(row["item"], "claude-code:skill:fold");
        assert_eq!(row["class"], "pause");
        assert_eq!(row["reasons"], json!([{"reason": "unreadable"}]));
        assert_ne!(row["candidate"], Value::Null);
        let why = row["effects"][0]["detail"].as_str().unwrap();
        assert!(why.contains("「fold」") && why.contains("第 3 行"), "{why}");
        row
    }
}

/// The preview names the skill and the line. The rest comes in without it, and it comes in
/// with quotes when the person says so; the agent's own file is not touched.
#[test]
fn an_import_leaves_out_one_skill_or_quotes_its_description() {
    let house = House::tolerant();
    let crane = "---\nname: crane\ndescription: Crane\n---\n\nTwice.\n";
    house.put("paper/cc/skills/crane/SKILL.md", crane);
    let kite = "---\nname: kite\n---\n\nFly.\n";
    house.put("paper/cc/skills/kite/SKILL.md", kite);
    let look = json!({"sources": desk()});
    let found = house.ok("import.batch_preview", look.clone());
    let fold = row(&found, "fold");
    assert_eq!(fold["selectable"], true);
    assert!(fold["unreadable"].as_str().unwrap().contains("第 3 行"));
    assert_eq!(
        fold["quote"],
        json!({
            "line": 3,
            "before": "description: Use when: folding",
            "after": "description: \"Use when: folding\"",
        })
    );
    let kite = row(&found, "kite");
    assert_eq!(
        (&kite["selectable"], &kite["quote"]),
        (&json!(false), &Value::Null)
    );
    assert!(kite["unreadable"].as_str().unwrap().contains("description"));
    assert_eq!(row(&found, "crane")["unreadable"], Value::Null);
    // The two lines are the person's text.
    let mcp = Caller::mcp(Policy::FULL);
    let asked = house
        .service
        .call(&mcp, "import.batch_preview", look.clone());
    let asked = asked.unwrap();
    assert_eq!(row(&asked, "fold")["quote"], json!({"line": 3}));

    let mut choices = house.suggested(&found);
    let key = fold["key"].as_str().unwrap();
    let e = house
        .call(
            "import.batch_preview",
            json!({"sources": desk(), "choices": choices}),
        )
        .unwrap_err();
    assert!(e.message.contains("「fold」"), "{e}");
    let mut chosen = choices.as_object_mut().unwrap().remove(key).unwrap();
    let quoting = |asked: &[ConfirmationRequest]| {
        let line = "「fold」的说明会加上引号，只改知识库那份";
        asked[0].summary.iter().any(|said| said == line)
    };
    let (_, asked) = house.import(desk(), choices);
    assert!(!quoting(&asked), "{:#?}", asked[0].summary);
    assert!(house.at_main("skills/crane/SKILL.md").is_some());
    assert_eq!(house.at_main("skills/fold/SKILL.md"), None);

    chosen["quote_description"] = json!(true);
    let (_, asked) = house.import(desk(), json!({key: chosen}));
    assert!(quoting(&asked), "{:#?}", asked[0].summary);
    assert_eq!(house.at_main("skills/fold/SKILL.md").unwrap(), QUOTED);
    assert_eq!(house.read(AT), ORIGINAL);

    // Both the next import and the takeover know the original for what it is.
    let again = house.ok("import.batch_preview", look);
    let existing = again["existing"].as_array().unwrap();
    assert!(existing.iter().any(|e| e["id"] == "fold"), "{again:#}");
    house.take_over();
    assert_eq!(house.read(AT), QUOTED);
    house.follows();
    assert_eq!(house.waiting_rows(), Vec::<Value>::new());
}

/// The library got such a version after this machine installed a good one: that one stays, and
/// sync, apply and takeover go on with everything else.
#[test]
fn the_installed_version_of_an_unreadable_skill_stays() {
    let house = furnished();
    house.take_over();
    the_installed_version_stays(&house);
}

/// The same where the takeover was given back and the landing applied again since.
#[test]
fn also_that_of_a_landing_applied_again_after_a_revert() {
    let house = furnished();
    let batch = house.take_over();
    house.give_back(&batch);
    fs::remove_dir_all(house.home.join("paper/cc/skills/fold")).unwrap();
    house.ok("local.apply", json!({"target": "claude-code"}));
    the_installed_version_stays(&house);
}

fn the_installed_version_stays(house: &House) {
    house.pushed_by_another("skills/fold/SKILL.md", &ORIGINAL.replace("Once.", "Twice."));
    house.pushed_by_another("notes/claude-code-instructions.md", "New desk rules.\n");
    for _ in 0..2 {
        house.follows();
        house.only_fold_waits();
        assert_eq!(house.read(AT), FOLD);
        assert_eq!(house.times("paper/cc/CLAUDE.md", "New desk rules."), 1);
    }
    let status = house.ok("local.status", json!({}));
    let skills = &status["targets"][0]["unreadable"];
    assert_eq!(skills[0]["id"], "fold", "{status:#}");
    for region in status["targets"][0]["regions"].as_array().unwrap() {
        assert_eq!(region["status"], "clean", "{region:#}");
    }
    let entries = house.ok("library.list", json!({"kind": "skill"}));
    let entries = entries["entries"].as_array().unwrap();
    let fold = entries.iter().find(|e| e["id"] == "fold").unwrap();
    assert!(fold["unreadable"].as_str().unwrap().contains("第 3 行"));
    let accept = json!({"item": "claude-code:skill:fold", "decision": "accept"});
    let e = house.call("sync.decide", accept).unwrap_err();
    assert!(e.message.contains("第 3 行"), "{e}");

    let desk = json!({"target": "claude-code"});
    let plan = house.ok("local.plan", desk.clone());
    let steps = plan["manual_steps"].to_string();
    assert!(steps.contains("「fold」"), "{steps}");
    let files = plan["files"].as_array().unwrap();
    assert!(
        files.iter().all(|f| f["change"] == "unchanged"),
        "{files:#?}"
    );
    assert_eq!(house.ok("local.apply", desk)["writes"], 0);
    assert_eq!(house.read(AT), FOLD);
    house.only_fold_waits();

    let plan = house.ok("local.takeover_preview", json!({}));
    let links = plan["links"].to_string();
    assert!(links.contains("paper/cc/skills/fold"), "{links}");
    house.take_over();
    assert_eq!(house.read(AT), FOLD);
    house.follows();
    house.only_fold_waits();
    assert_eq!(house.read(AT), FOLD);

    house.pushed_by_another("skills/fold/SKILL.md", &QUOTED.replace("Once.", "Twice."));
    house.follows();
    assert_eq!(house.waiting_rows(), Vec::<Value>::new());
    assert!(house.read(AT).contains("Twice."));
}

/// Nobody installed one from here yet: whatever the agent has under that name is its own.
#[test]
fn an_unreadable_skill_leaves_the_agents_own_alone() {
    let house = House::tolerant();
    let found = house.ok("import.batch_preview", json!({"sources": desk()}));
    let mut choices = house.suggested(&found);
    let key = row(&found, "fold")["key"].as_str().unwrap();
    choices.as_object_mut().unwrap().remove(key);
    house.import(desk(), choices);
    house.pushed_by_another("skills/fold/SKILL.md", ORIGINAL);
    let set = house.at_main("sets/common.toml").unwrap();
    let mut set: Set = toml::from_str(&set).unwrap();
    set.skills.push("fold".into());
    let only = vec!["claude-code".to_owned()];
    set.only.skills.insert("fold".into(), only);
    let with = set.canonical_toml().unwrap();
    house.pushed_by_another("sets/common.toml", &with);
    house.follows();

    let plan = house.ok("local.takeover_preview", json!({}));
    assert!(plan["manual_steps"].to_string().contains("「fold」"));
    house.take_over();
    assert_eq!(house.read(AT), ORIGINAL);
    assert!(!house.home.join("paper/cc/skills/fold").is_symlink());
    house.follows();
    house.only_fold_waits();
    let plan = house.ok("local.plan", json!({"target": "claude-code"}));
    assert_eq!(plan["effects"], json!([]), "{plan:#}");
    assert_eq!(house.read(AT), ORIGINAL);
}

/// Written here, such a head is refused at once.
#[test]
fn a_write_that_breaks_the_head_names_the_line() {
    let house = furnished();
    let entry = house.ok("library.read", json!({"kind": "skill", "id": "fold"}));
    let edit = json!({
        "kind": "skill", "id": "fold", "content": ORIGINAL, "expected": entry["version"],
    });
    let e = house.call("library.write", edit).unwrap_err();
    let targets = &e.details.unwrap()["targets"];
    assert_eq!(
        (&targets[0]["skill"], &targets[0]["line"]),
        (&json!("fold"), &json!(3))
    );
    assert_eq!(house.at_main("skills/fold/SKILL.md").unwrap(), FOLD);
}

/// The same slip in a note: each agent goes on with the text it has, and with everything else.
#[test]
fn a_note_nobody_can_read_waits_at_every_agent_that_uses_it() {
    let house = furnished();
    house.take_over();
    let set = house.at_main("sets/common.toml").unwrap();
    let mut set: Set = toml::from_str(&set).unwrap();
    set.always.insert(0, "habits".into());
    house.pushed_by_another("notes/habits.md", "Fold twice.\n");
    house.pushed_by_another("sets/common.toml", &set.canonical_toml().unwrap());
    house.follows();
    let texts = [
        "paper/cc/CLAUDE.md",
        "paper/cx/AGENTS.md",
        "paper/hm/SOUL.md",
    ];
    let old = texts.map(|path| house.read(path));
    house.pushed_by_another("notes/habits.md", "---\ntitle: Habits\nFold thrice.\n");
    house.pushed_by_another("notes/codex-instructions.md", "New codex rules.\n");
    house.follows();
    let items = house
        .waiting_rows()
        .iter()
        .map(|h| h["item"].clone())
        .collect::<Vec<_>>();
    let all = ["claude-code", "codex", "hermes"].map(|t| format!("{t}:always:habits"));
    assert_eq!(json!(items), json!(all));
    let now = texts.map(|path| house.read(path));
    assert!(now.iter().all(|text| text.contains("Fold twice.")));
    assert_eq!((&now[0], &now[2]), (&old[0], &old[2]));
    assert_eq!(now[1], old[1].replace("Codex rules.", "New codex rules."));
    house.take_over();
    house.follows();
    assert_eq!(texts.map(|path| house.read(path)), now);
}

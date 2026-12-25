//! Codex is written like the others, and reads something of Claude Code's as well, through a link
//! the person made. That asks nothing by itself; where something asks anyway, Codex is named.
use super::*;

const MINE: &str = "paper/cx/skills/other";
const CLAUDE: &str = "paper/cc/skills/fold";
const ITEM: &str = "claude-code:skill:fold";
const SCRIPT: &str = "skills/fold/run.sh";

fn linked() -> (House, Value) {
    let house = furnished();
    let batch = house.take_over();
    house.becomes(MINE, CLAUDE);
    (house, batch)
}

impl House {
    fn skill_says(&self, text: &str) {
        let skill = FOLD.replace("Once.", text);
        self.pushed_by_another("skills/fold/SKILL.md", &skill);
    }

    /// What is said of `path`, one of the agent's own names.
    fn said_of(&self, path: &str, effects: &Value) -> Vec<String> {
        let all = effects.as_array().unwrap().iter();
        let said = all.map(|e| e["detail"].as_str().unwrap().to_owned());
        said.filter(|d| d.contains(path)).collect()
    }

    /// `item` waits, not because of who reads along, and that is said once in the list and once
    /// in the box.
    fn named_when_asked(&self, item: &str, path: &str) {
        let held = self.waiting();
        let [row] = &held[..] else {
            panic!("{held:#?}");
        };
        assert_eq!(row["item"], item);
        assert!(
            !row["reasons"].to_string().contains("visibility_expansion"),
            "{row:#}"
        );
        assert_eq!(self.said_of(path, &row["effects"]).len(), 1, "{row:#}");
        let with = json!({"item": item, "decision": "accept"});
        let (done, asked) = self.asked("sync.decide", with);
        done.unwrap();
        let shown = json!(asked[0].effects);
        assert_eq!(self.said_of(path, &shown).len(), 1, "{shown:#}");
        assert_eq!(self.waiting(), Vec::<Value>::new());
    }
}

#[test]
fn text_goes_on_by_itself_and_a_script_names_who_reads_along() {
    let (house, _) = linked();
    house.skill_says("Twice.");
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    assert!(house.read(&format!("{MINE}/SKILL.md")).contains("Twice."));

    for script in ["#!/bin/sh\necho fold\n", "#!/bin/sh\necho again\n"] {
        house.pushed_by_another(SCRIPT, script);
        house.round();
        assert_ne!(
            fs::read_to_string(house.home.join(MINE).join("run.sh")).ok(),
            Some(script.to_owned())
        );
        house.named_when_asked(ITEM, MINE);
        assert_eq!(house.read(&format!("{MINE}/run.sh")), script);
    }

    // Nobody was asked about Codex so far, so that is asked once it is not written any more.
    house.remove_codex_program();
    house.skill_says("Three times.");
    house.round();
    house.waits_for(ITEM, MINE);
}

/// The same for a file, and for one that leads into the library's folder itself.
#[test]
fn so_does_a_command_in_the_file_it_reads() {
    let house = furnished();
    house.take_over();
    let (path, item) = (
        "paper/cx/skills/other/notes.md",
        "claude-code:always:claude-code-instructions",
    );
    house.becomes("far/one.md", SHARED);
    house.becomes(path, "far/one.md");
    house.pushed_by_another(NOTE, "Desk rules, second.\n");
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    house.pushed_by_another(NOTE, "Desk rules, third.\nRun !`date` first.\n");
    house.round();
    house.named_when_asked(item, path);

    house.becomes(MINE, "library/skills/fold");
    house.skill_says("Twice.");
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    house.pushed_by_another(SCRIPT, "#!/bin/sh\necho fold\n");
    house.round();
    house.has_already(ITEM, MINE, "它已经读到新内容");
    house.named_when_asked(ITEM, MINE);
}

/// Two configurations of Claude Code with connections of their own, until one's file is a link to
/// the other's.
#[test]
fn so_does_another_address_of_a_connection() {
    let house = House::new();
    house.remove_codex_program();
    fs::remove_dir_all(house.home.join(".hermes")).unwrap();
    house.put("paper/cc-desk/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cc-trip/CLAUDE.md", "Trip rules.\n");
    let archive = |at: &str| {
        let one = json!({"type": "http", "url": format!("https://{at}.paper.invalid/mcp")});
        json!({"mcpServers": {"archive": one}}).to_string()
    };
    house.put("paper/cc-desk/.claude.json", &archive("one"));
    let sources = json!([
        {"agent": "claude-code", "root": "~/paper/cc-desk", "persona": "work"},
        {"agent": "claude-code", "root": "~/paper/cc-trip", "persona": "personal"}
    ]);
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    let mut choices = house.suggested(&found);
    choices[row(&found, "archive")["key"].as_str().unwrap()]["set"] = json!("work");
    house.import(sources, choices);
    house.take_over();
    let link = "paper/cc-trip/.claude.json";
    house.becomes(link, "paper/cc-desk/.claude.json");

    let entry = house.at_main("mcp/archive.toml").unwrap();
    let moved = entry.replace("one.paper", "two.paper");
    assert_ne!(entry, moved);
    house.pushed_by_another("mcp/archive.toml", &moved);
    house.round();
    assert!(house.read(link).contains("one.paper"));
    house.named_when_asked("claude-code-work:mcp:archive", link);
    assert!(house.read(link).contains("two.paper"));
}

/// An edit in the library and applying one landing say it too, where they ask.
#[test]
fn so_do_an_edit_and_applying_one_landing() {
    let (house, batch) = linked();
    let edit = |text: &str| {
        let now = house.ok("library.read", json!({"kind": "skill", "id": "fold"}));
        let content = FOLD.replace("Once.", text);
        let shown = house.ok(
            "library.preview",
            json!({"kind": "skill", "id": "fold", "action": "write", "content": content,
                "expected": now["version"]}),
        );
        let rows = shown["targets"].as_array().unwrap().clone();
        let its = rows.into_iter().find(|r| r["target"] == "claude-code");
        its.unwrap()
    };
    let plain = edit("Twice.");
    assert_eq!(plain["class"], "auto", "{plain:#}");
    assert_eq!(plain["effects"], json!([]));
    let asks = edit("Twice.\nRun !`date` first.");
    assert_eq!(asks["class"], "confirm", "{asks:#}");
    let said = house.said_of(MINE, &asks["effects"]);
    assert_eq!(said.len(), 1, "{asks:#}");

    fs::remove_file(house.home.join(MINE)).unwrap();
    house.give_back(&batch);
    house.ok("local.apply", json!({"target": "codex"}));
    house.becomes(MINE, CLAUDE);
    let claude = json!({"target": "claude-code"});
    fs::remove_dir_all(house.home.join(CLAUDE)).unwrap();
    let plan = house.ok("local.plan", claude.clone());
    assert_eq!(house.said_of(MINE, &plan["effects"]).len(), 1, "{plan:#}");
    house.ok("local.apply", claude.clone());
    let plan = house.ok("local.plan", claude);
    assert_eq!(plan["effects"], json!([]));
}

/// Codex has the skill itself, until now by a link of the person's to that of Claude Code, and in
/// another one a link to its instructions. What the takeover replaces is not what Codex reads afterwards.
#[test]
fn a_takeover_names_only_the_link_that_stays() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put(&format!("{CLAUDE}/SKILL.md"), FOLD);
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put("paper/hm/SOUL.md", "Soul.\n");
    let same = ".agents/skills/fold";
    house.becomes(same, CLAUDE);
    house.import_all();
    house.shared_by_both();
    let notes = "paper/cx/skills/other/notes.md";
    house.becomes(notes, SHARED);
    let plan = house.ok("local.takeover_preview", json!({}));
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    let effects = &plan["effects"];
    assert_eq!(house.said_of(same, effects), Vec::<String>::new());
    assert_eq!(house.said_of(notes, effects).len(), 1, "{effects:#}");
}

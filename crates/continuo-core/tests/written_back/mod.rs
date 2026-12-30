//! A tool the agents were taken over from writes there again. What it reached waits until that is
//! gone, everything else goes on, and only the person has it written meanwhile.
use super::*;

const SOUL: &str = "paper/hm/SOUL.md";
const BLOCK: &str = "\n<!-- my-hub:identity:start -->\nBe brief.\n<!-- my-hub:identity:end -->\n";

impl House {
    fn an_earlier_tool_writes(&self, path: &str) {
        self.put(path, &(self.read(path) + BLOCK));
    }

    fn somebody_takes_it_out(&self, path: &str) {
        let text = self.read(path);
        assert!(text.contains(BLOCK), "{text}");
        self.put(path, &text.replace(BLOCK, ""));
    }

    /// The landings that wait, as `local.status` says it.
    pub(super) fn paused(&self) -> Value {
        self.ok("local.status", json!({}))["takeover"]["paused_targets"].clone()
    }
}

fn folding(text: &str) -> String {
    format!("---\nname: fold\ndescription: Fold\n---\n\n{text}\n")
}

/// Three agents, each with a text of its own and Hermes with a skill, all taken over.
fn taken_over() -> House {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put(SOUL, "Soul.\n");
    house.put("paper/hm/skills/fold/SKILL.md", &folding("Once."));
    house.import_all();
    house.take_over();
    house.ok("sync.run", json!({}));
    assert_eq!(house.paused(), json!([]));
    house
}

#[test]
fn it_goes_on_by_itself_once_that_is_gone_and_still_asks_what_it_has_to() {
    let house = taken_over();
    house.an_earlier_tool_writes(SOUL);
    let before = house.read(SOUL);
    house.pushed_by_another("notes/hermes-soul.md", "Pushed soul.\n");
    house.pushed_by_another("notes/codex-instructions.md", "Pushed codex rules.\n");
    house.pushed_by_another("skills/fold/run.sh", "#!/bin/sh\necho fold\n");
    let round = house.ok("sync.run", json!({}));
    assert_eq!(round["apply"]["written_back"], json!(["hermes"]));
    let alert = &round["takeover"]["alerts"][0];
    assert_eq!(alert["tool"], "me sync", "{alert:#}");
    assert!(alert["stop"].as_str().unwrap().contains("me sync"));
    let status = house.ok("sync.status", json!({}));
    let words = status["paused"].as_str().unwrap();
    assert!(
        words.contains("hermes") && words.contains("me sync"),
        "{words}"
    );
    // The library is up to date, the others are written, and nothing waits for the person.
    assert_eq!(round["head"], round["apply"]["checkout"]);
    assert_eq!(house.times("paper/cx/AGENTS.md", "Pushed codex rules."), 1);
    assert_eq!(house.held(), Vec::<String>::new());
    let skill = house.home.join("paper/hm/skills/fold");
    for _ in 0..2 {
        assert_eq!(house.read(SOUL), before);
        assert!(!skill.join("run.sh").exists());
        assert!(skill.join("SKILL.md").exists());
        house.follows();
    }

    house.somebody_takes_it_out(SOUL);
    assert_eq!(house.paused(), json!([]));
    let round = house.ok("sync.run", json!({}));
    assert_eq!(round["apply"]["written_back"], Value::Null);
    assert_eq!(house.times(SOUL, "Pushed soul."), 1);
    assert_eq!(house.held(), ["hermes:skill:fold"]);
    assert!(!skill.join("run.sh").exists());
    assert_eq!(house.ok("sync.status", json!({}))["paused"], Value::Null);
    let accept = json!({"item": "hermes:skill:fold", "decision": "accept"});
    house.ok("sync.decide", accept);
    assert!(skill.join("run.sh").exists());
}

/// The person is told which tool and how to stop it; nobody else gets past that.
#[test]
fn the_person_can_have_it_written_meanwhile() {
    let house = taken_over();
    house.an_earlier_tool_writes(SOUL);
    house.pushed_by_another("notes/hermes-soul.md", "Pushed soul.\n");
    house.ok("sync.run", json!({}));
    let before = house.read(SOUL);
    let apply = json!({"target": "hermes"});
    let shown = house.ok("local.plan", apply.clone());
    assert_eq!(shown["tier"], "confirm", "{shown:#}");
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        let e = house.service.call(&caller, "local.apply", apply.clone());
        assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
    }
    assert_eq!(house.read(SOUL), before);

    let (done, asked) = house.asked("local.apply", apply.clone());
    done.unwrap();
    let said = format!("{:?}", asked[0]);
    assert!(said.contains("旧工具（me sync）又写了这里"), "{said}");
    assert!(said.contains("不要再运行 me sync"), "{said}");
    assert_eq!(house.times(SOUL, "Pushed soul."), 1);
    // What the tool wrote is not Continuo's to take out, so the landing still waits.
    assert_eq!(house.times(SOUL, "Be brief."), 1);
    assert_eq!(house.paused(), json!(["hermes"]));
    house.pushed_by_another("notes/hermes-soul.md", "Later soul.\n");
    house.follows();
    assert_eq!(house.times(SOUL, "Later soul."), 0);
    house.somebody_takes_it_out(SOUL);
    house.follows();
    assert_eq!(house.times(SOUL, "Later soul."), 1);
}

/// An edit of the tool inside what Continuo manages is put right like any other hand edit.
#[test]
fn what_the_tool_did_to_a_managed_place_can_be_put_right() {
    let house = taken_over();
    let link = house.home.join("paper/hm/skills/fold");
    let was = fs::read_to_string(link.join("SKILL.md")).unwrap();
    let before = house.read(SOUL);
    house.put(
        SOUL,
        &house.read(SOUL).replace("Soul.", &format!("Ours.{BLOCK}")),
    );
    assert_eq!(house.paused(), json!(["hermes"]));
    let restore = json!({"target": "hermes", "path": house.home.join(SOUL), "action": "restore"});
    let e = (house.service).call(&Caller::mcp(Policy::FULL), "local.reclaim", restore.clone());
    assert_eq!(e.unwrap_err().code, "needs_local_confirmation");
    house.ok("local.reclaim", restore);
    assert_eq!(house.read(SOUL), before);
    assert_eq!(house.paused(), json!([]));
    house.follows();
    assert_eq!(fs::read_to_string(link.join("SKILL.md")).unwrap(), was);
}

/// Three landings read one file: all of them wait with it, also one that came to it later.
#[test]
fn whoever_shares_the_place_waits_with_it() {
    let house = House::new();
    house.furnish(true);
    let sources = house.sources();
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    house.import(sources, house.suggested(&found));
    house.take_over();
    house.ok("sync.run", json!({}));
    house.an_earlier_tool_writes("paper/cx/AGENTS.md");
    let files = |of: &str| {
        let mut files = everything(&house);
        files.retain(|path, _| path.starts_with(house.home.join(of)));
        files
    };
    let before = files("paper/cx");
    house.write_note("rules", "Write labels on one side.\n");
    assert_eq!(files("paper/cx"), before);
    let all = json!(["codex", "codex/personal", "codex/work"]);
    assert_eq!(house.paused(), all);
    for (target, path) in INSTRUCTIONS.iter().filter(|(t, _)| !t.starts_with("codex")) {
        assert_eq!(
            house.times(path, "Write labels on one side."),
            1,
            "{target}"
        );
    }
    house.somebody_takes_it_out("paper/cx/AGENTS.md");
    house.follows();
    assert_eq!(
        house.times("paper/cx/AGENTS.md", "Write labels on one side."),
        1
    );
}

/// A text that shows the marks of an earlier tool, each on a line of its own.
fn shown(words: &str) -> String {
    format!("{words}\n\nThe old tool wrote:\n\n```{BLOCK}```\n")
}

/// Each agent with its file and the note there.
const THREE: [(&str, &str, &str); 3] = [
    (
        "claude-code",
        "paper/cc/CLAUDE.md",
        "notes/claude-code-instructions.md",
    ),
    ("codex", "paper/cx/AGENTS.md", "notes/codex-instructions.md"),
    ("hermes", SOUL, "notes/hermes-soul.md"),
];

/// Nobody wrote there but Continuo. A tool that writes around it, over it or into it is still
/// noticed.
#[test]
fn a_note_that_shows_the_marks_stops_nobody() {
    let house = taken_over();
    for (_, path, note) in THREE {
        house.pushed_by_another(note, &shown("Second."));
        house.follows();
        assert_eq!(house.paused(), json!([]), "{path}");
        assert_eq!(house.times(path, "Second."), 1);
    }
    for (target, path, note) in THREE {
        let was = house.read(path);
        let inside = was.replace("Second.", &format!("Second.{BLOCK}"));
        for written in [was.clone() + BLOCK, BLOCK.to_owned(), inside] {
            house.put(path, &written);
            assert_eq!(house.paused(), json!([target]), "{written}");
        }
        house.put(path, &was);
        assert_eq!(house.paused(), json!([]), "{path}");
        house.pushed_by_another(note, &shown("Third."));
        house.follows();
        assert_eq!(house.times(path, "Third."), 1);
    }
}

/// The same for a skill that is a copy.
#[test]
fn a_skill_that_shows_the_marks_stops_nobody() {
    let house = House::new();
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put(SOUL, "Soul.\n");
    let files = [
        "paper/hm/skills/fold/SKILL.md",
        "paper/hm/skills/fold/old.md",
    ];
    house.put(files[0], &folding(&shown("Once.")));
    house.put(files[1], &shown("Before."));
    house.import_all();
    house.take_over();
    house.follows();
    assert_eq!(house.paused(), json!([]));
    for at in files {
        assert!(!house.home.join(at).is_symlink());
        let was = house.read(at);
        house.put(at, BLOCK);
        assert_eq!(house.paused(), json!(["hermes"]), "{at}");
        house.put(at, &was);
        assert_eq!(house.paused(), json!([]), "{at}");
    }
    house.pushed_by_another("notes/hermes-soul.md", "Pushed soul.\n");
    house.follows();
    assert_eq!(house.times(SOUL, "Pushed soul."), 1);
}

/// And for a connection, in settings where a text keeps its lines.
#[test]
fn a_connection_that_shows_the_marks_stops_nobody() {
    let house = House::new();
    let toml = "paper/cx/config.toml";
    let yaml = "paper/hm/config.yaml";
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.put(SOUL, "Soul.\n");
    house.put(
        toml,
        &format!("model = \"paper\"\n\n[mcp_servers.crane]\ncommand = \"npx\"\nargs = [\"paper-clip\", \"\"\"{BLOCK}\"\"\"]\n"),
    );
    let lines = BLOCK.trim().replace('\n', "\n        ");
    house.put(
        yaml,
        &format!(
            "mcp_servers:\n  kite:\n    command: npx\n    args:\n      - |\n        {lines}\n"
        ),
    );
    // Positional arguments now require a decision. These are literal examples of
    // takeover markers inside arguments, so explicitly keep their text.
    let sources = given_back::desk();
    let found = house.ok("import.batch_preview", json!({"sources": sources}));
    let mut choices = house.suggested(&found);
    for (id, count) in [("crane", 2), ("kite", 1)] {
        let row = found["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        let args = row["secrets"].as_array().unwrap();
        assert_eq!(args.len(), count);
        for arg in args {
            assert_eq!(arg["uncertain"], true);
            choices[row["key"].as_str().unwrap()]["secrets"][arg["key"].as_str().unwrap()] =
                json!("plain");
        }
    }
    house.import(sources, choices);
    house.take_over();
    house.follows();
    assert_eq!(house.paused(), json!([]));
    let tool = [
        (toml, "codex", format!("note = \"\"\"{BLOCK}\"\"\"\n")),
        (
            yaml,
            "hermes",
            format!("note: |\n  {}\n", lines.replace("        ", "  ")),
        ),
    ];
    for (path, target, more) in tool {
        let was = house.read(path);
        assert!(was.contains("my-hub:identity"), "{was}");
        house.put(path, &(more + &was));
        assert_eq!(house.paused(), json!([target]), "{path}");
        house.put(
            path,
            &was.replace("paper-clip", "paper-cut")
                .replace("npx", "bunx"),
        );
        assert_eq!(house.paused(), json!([target]), "{path}");
        house.put(path, &was);
        assert_eq!(house.paused(), json!([]), "{path}");
    }
}

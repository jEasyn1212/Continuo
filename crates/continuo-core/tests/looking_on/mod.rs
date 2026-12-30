//! An agent nothing is written for may still read what is written: its own file is a link to
//! that of another agent, or its whole skill folder is. Passing it over is then no way out of
//! writing for it, and a later round asks before it writes there.
use super::{
    given_back::{furnished, FOLD},
    *,
};
use std::os::unix::fs::symlink;

mod moved;
mod open;
mod straight;

const SHARED: &str = "paper/cc/CLAUDE.md";
const SOUL: &str = "paper/hm/SOUL.md";
const NOTE: &str = "notes/claude-code-instructions.md";

impl House {
    /// `path` is a link to `to` from now on, whatever it was.
    fn becomes(&self, path: &str, to: &str) {
        let at = self.home.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        if at.is_dir() && !at.is_symlink() {
            fs::remove_dir_all(&at).unwrap();
        } else {
            let _ = fs::remove_file(&at);
        }
        symlink(self.home.join(to), at).unwrap();
    }

    /// Passing Codex over does not go: which file, and with whom it is shared.
    fn shared_with(&self, through: &str) -> String {
        let plan = self.without("codex");
        assert_eq!((&plan["ready"], &plan["plan"]), (&json!(false), &json!("")));
        let blockers = plan["blockers"].as_array().unwrap();
        let named = |b: &&Value| {
            let detail = b["detail"].as_str().unwrap();
            let file = self.home.join(through);
            detail.contains(file.to_str().unwrap())
                && detail.contains("Codex")
                && detail.contains("Claude Code")
        };
        let found = blockers.iter().find(named);
        let found = found.unwrap_or_else(|| panic!("{through}: {blockers:#?}"));
        assert!(found["path"].as_str().is_some(), "{found}");
        found["detail"].as_str().unwrap().to_owned()
    }

    fn waiting(&self) -> Vec<Value> {
        let held = self.ok("sync.held", json!({}));
        held["held"].as_array().unwrap().clone()
    }

    /// One change waits because `through` of Codex leads there.
    fn waits_for(&self, item: &str, through: &str) {
        let held = self.waiting();
        let [row] = &held[..] else {
            panic!("{held:#?}");
        };
        assert_eq!(row["item"], item);
        let reason = json!({"reason": "effect", "kind": "visibility_expansion"});
        assert!(
            row["reasons"].as_array().unwrap().contains(&reason),
            "{row:#}"
        );
        let file = self.home.join(through);
        let mut effects = row["effects"].as_array().unwrap().iter();
        let told = effects.any(|e| {
            let detail = e["detail"].as_str().unwrap();
            detail.contains("Codex") && detail.contains(file.to_str().unwrap())
        });
        assert!(told, "{row:#}");
    }

    /// `item` waits, and says that Codex has it already through `through`.
    fn has_already(&self, item: &str, through: &str, words: &str) {
        let held = self.waiting();
        let row = held.iter().find(|row| row["item"] == item);
        let row = row.unwrap_or_else(|| panic!("{held:#?}"));
        let file = self.home.join(through);
        let said: Vec<&str> = (row["effects"].as_array().unwrap().iter())
            .map(|e| e["detail"].as_str().unwrap())
            .filter(|detail| detail.contains("Codex"))
            .collect();
        let [only] = &said[..] else {
            panic!("{row:#}");
        };
        for word in ["直接读着知识库文件夹", file.to_str().unwrap(), words] {
            assert!(only.contains(word), "{word}: {only}");
        }
    }

    fn round(&self) {
        let round = self.ok("sync.run", json!({}));
        assert_eq!(round["apply"]["error"], Value::Null, "{round:#}");
    }

    fn accept(&self, item: &str) -> Vec<ConfirmationRequest> {
        let params = json!({"item": item, "decision": "accept"});
        let (done, asked) = self.asked("sync.decide", params);
        done.unwrap();
        asked
    }
}

#[test]
fn an_agent_that_reads_the_same_file_is_not_passed_over() {
    let house = furnished();
    house.remove_codex_program();
    assert_eq!(house.without("codex")["ready"], true);
    let before = house.read(SHARED);

    let rules = "paper/cx/AGENTS.md";
    house.becomes(rules, SHARED);
    let detail = house.shared_with(rules);
    assert!(detail.contains("链接"), "{detail}");
    // By way of others, and by the file Codex reads instead.
    house.becomes("far/two.md", SHARED);
    house.becomes("far/one.md", "far/two.md");
    house.becomes(rules, "far/one.md");
    house.shared_with(rules);
    fs::remove_file(house.home.join(rules)).unwrap();
    house.put(rules, "Codex rules.\n");
    let instead = "paper/cx/AGENTS.override.md";
    house.becomes(instead, "far/one.md");
    house.shared_with(instead);
    fs::remove_file(house.home.join(instead)).unwrap();
    assert_eq!(house.without("codex")["ready"], true);

    // Two names of one file: said before anything is confirmed.
    fs::remove_file(house.home.join(rules)).unwrap();
    fs::hard_link(house.home.join(SHARED), house.home.join(rules)).unwrap();
    let detail = house.shared_with(rules);
    assert!(detail.contains("硬链接"), "{detail}");
    // Also when the other name is nobody's.
    fs::remove_file(house.home.join(rules)).unwrap();
    house.put(rules, "Codex rules.\n");
    fs::hard_link(house.home.join(SHARED), house.home.join("copy.md")).unwrap();
    let plan = house.without("codex");
    let [only] = &plan["blockers"].as_array().unwrap()[..] else {
        panic!("{:#}", plan["blockers"]);
    };
    assert!(only["detail"].as_str().unwrap().contains("硬链接"));
    fs::remove_file(house.home.join("copy.md")).unwrap();

    let with = json!({"skip": ["codex"], "plan": "0".repeat(64)});
    house.becomes(rules, SHARED);
    let e = house.call("local.takeover", with).unwrap_err();
    assert_eq!(e.code, "blocked");
    assert_eq!(house.read(SHARED), before);
}

#[test]
fn nor_one_that_reads_the_same_skills() {
    let house = furnished();
    house.remove_codex_program();
    for (path, to) in [
        ("paper/cx/skills", "paper/cc/skills"),
        (".agents/skills", "paper/cc/skills"),
        ("paper/cx/skills/fold", "paper/cc/skills/fold"),
        ("paper/cx/skills/mine/fold", "paper/cc/skills/fold"),
        (
            "paper/cx/skills/fold/SKILL.md",
            "paper/cc/skills/fold/SKILL.md",
        ),
    ] {
        house.becomes(path, to);
        house.shared_with(path);
        let plan = house.without("codex");
        let blockers = plan["blockers"].as_array().unwrap().iter();
        let said: Vec<&Value> = blockers.map(|b| &b["detail"]).collect();
        let once: std::collections::BTreeSet<_> = said.iter().map(|d| d.as_str()).collect();
        assert_eq!(once.len(), said.len(), "{said:#?}");
        fs::remove_file(house.home.join(path)).unwrap();
        assert_eq!(house.without("codex")["ready"], true, "{path}");
    }
    assert_eq!(house.read("paper/cc/skills/fold/SKILL.md"), FOLD);
}

/// Its program is gone and the layout's folder with it: what is left at its usual place counts.
#[test]
fn what_an_agent_left_behind_is_looked_at_as_well() {
    let house = furnished();
    house.remove_codex_program();
    fs::remove_dir_all(house.home.join("paper/cx")).unwrap();
    house.put(".codex/config.toml", "model = \"paper-1\"\n");
    assert_eq!(house.blocked().0["kind"], "missing_required_resource");
    assert_eq!(house.without("codex")["ready"], true);
    house.becomes(".codex/AGENTS.md", SHARED);
    house.shared_with(".codex/AGENTS.md");
    fs::remove_file(house.home.join(".codex/AGENTS.md")).unwrap();
    house.becomes(".codex/skills", "paper/cc/skills");
    house.shared_with(".codex/skills");
    // The whole folder is a link.
    fs::remove_dir_all(house.home.join(".codex")).unwrap();
    house.put("dot/codex/config.toml", "model = \"paper-1\"\n");
    house.becomes("dot/codex/AGENTS.md", SHARED);
    house.becomes(".codex", "dot/codex");
    house.shared_with(".codex/AGENTS.md");
}

/// Codex was passed over with files of its own, and turns one into a link later: the round
/// asks before it writes there, once.
#[test]
fn a_round_asks_when_a_link_came_later() {
    let house = furnished();
    house.remove_codex_program();
    let plan = house.without("codex");
    let with = json!({"plan": plan["plan"], "skip": ["codex"]});
    house.ok("local.takeover", with);
    house.pushed_by_another(NOTE, "Desk rules, second.\n");
    house.follows();
    assert_eq!(house.times(SHARED, "Desk rules, second."), 1);

    let (rules, item) = (
        "paper/cx/AGENTS.md",
        "claude-code:always:claude-code-instructions",
    );
    house.becomes("far/one.md", SHARED);
    house.becomes(rules, "far/one.md");
    let before = house.read(SHARED);
    // Nothing changed for the library: nothing to ask.
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    house.pushed_by_another(NOTE, "Desk rules, third.\n");
    for _ in 0..2 {
        house.round();
        house.waits_for(item, rules);
        assert_eq!(house.read(SHARED), before);
    }
    house.accept(item);
    assert_eq!(house.times(rules, "Desk rules, third."), 1);
    house.follows();

    // Told once: the same link does not ask again, another one does.
    house.pushed_by_another(NOTE, "Desk rules, fourth.\n");
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    assert_eq!(house.times(rules, "Desk rules, fourth."), 1);
    house.becomes(rules, "far/three.md");
    house.pushed_by_another(NOTE, "Desk rules, fifth.\n");
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    house.becomes(rules, SHARED);
    house.pushed_by_another(NOTE, "Desk rules, sixth.\n");
    house.round();
    house.waits_for(item, rules);
    assert_eq!(house.times(SHARED, "Desk rules, sixth."), 0);
}

/// Skills reach it the same way, whatever way they are installed: the folder of Claude Code is
/// one it reads, or one skill in it, whose link stays as it is while its content moves on.
#[test]
fn a_skill_asks_the_same() {
    let house = furnished();
    house.remove_codex_program();
    let plan = house.without("codex");
    let with = json!({"plan": plan["plan"], "skip": ["codex"]});
    house.ok("local.takeover", with);
    let (at, item) = ("paper/cc/skills/fold/SKILL.md", "claude-code:skill:fold");
    house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", "Twice."));
    house.follows();
    assert!(house.read(at).contains("Twice."));

    for (link, to, text) in [
        (
            "paper/cx/skills/fold",
            "paper/cc/skills/fold",
            "Three times.",
        ),
        (".agents/skills", "paper/cc/skills", "Four times."),
    ] {
        house.becomes(link, to);
        let before = house.read(at);
        house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", text));
        house.round();
        house.waits_for(item, link);
        assert_eq!(house.read(at), before);
        house.accept(item);
        assert!(house.read(at).contains(text));
        let more = format!("{text} Or more.");
        house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", &more));
        house.follows();
        assert_eq!(house.waiting(), Vec::<Value>::new());
        assert!(house.read(at).contains(&more));
        // Told of the text. Code that comes later is asked about, with who has it as well.
        let run = format!("#!/bin/sh\n# {text}\n");
        house.pushed_by_another("skills/fold/run.sh", &run);
        house.round();
        let asked = house.accept(item);
        assert!(names_codex(&asked[0], link), "{:#?}", asked[0].effects);
    }
}

/// Giving the takeover back changes what is read through the link as well.
#[test]
fn giving_back_says_who_reads_along() {
    let house = furnished();
    // Codex is here twice, and reads the same file for both: that is said once.
    house.put("paper/cx/work.config.toml", "model = \"paper-1\"\n");
    let layout = house.at_main("layouts/default.toml").unwrap();
    let more = layout.replacen(
        "id = \"codex\"\n",
        "id = \"codex\"\nnative_profiles = { work = \"work\" }\n",
        1,
    );
    assert_ne!(more, layout);
    house.pushed_by_another("sets/work.toml", "always = []\n");
    house.pushed_by_another("layouts/default.toml", &more);
    house.round();
    house.remove_codex_program();
    let plan = house.without("codex");
    let with = json!({"plan": plan["plan"], "skip": ["codex"]});
    let batch = json!({"batch": house.ok("local.takeover", with)["batch_id"]});
    let landings = house.ok("local.status", json!({}))["targets"].clone();
    assert_eq!(landings.as_array().unwrap().len(), 4, "{landings:#}");
    let along = |preview: &Value| -> Vec<String> {
        let lines = preview["summary"].as_array().unwrap().iter();
        let lines = lines.map(|l| l.as_str().unwrap().to_owned());
        lines.filter(|l| l.contains("读到的也跟着变")).collect()
    };
    let preview = house.ok("local.takeover_revert_preview", batch.clone());
    assert_eq!(along(&preview), Vec::<String>::new());
    assert!(preview.get("read_along").is_none(), "{preview:#}");

    let rules = "paper/cx/AGENTS.md";
    house.becomes(rules, SHARED);
    // It came after the preview: what was confirmed is not what happens now.
    let old = json!({"batch": batch["batch"], "plan": preview["plan"]});
    let e = house.call("local.takeover_revert", old).unwrap_err();
    assert_eq!(e.code, "plan_changed", "{e}");
    let preview = house.ok("local.takeover_revert_preview", batch.clone());
    let lines = along(&preview);
    let [line] = &lines[..] else {
        panic!("{preview:#}");
    };
    assert_eq!(preview["read_along"], json!(lines));
    for word in [SHARED, "Codex", rules, "经链接"] {
        assert!(line.contains(word), "{word}: {line}");
    }
    let (done, asked) = house.asked("local.takeover_revert", batch);
    done.unwrap();
    let shown = asked[0].summary.join("\n");
    assert!(shown.contains("Codex 读到的也跟着变"), "{shown}");
}

fn names_codex(asked: &ConfirmationRequest, through: &str) -> bool {
    let mut all = asked.effects.0.iter();
    all.any(|e| e.detail.contains("Codex") && e.detail.contains(through))
}

/// A link that leads into the library's folder itself, like a copy of the one Continuo made for
/// Claude Code: what waits here is what Codex reads already, and that is what is said.
#[test]
fn who_reads_the_library_itself_has_its_text_before_anybody_confirms() {
    let house = furnished();
    house.remove_codex_program();
    let plan = house.without("codex");
    let with = json!({"plan": plan["plan"], "skip": ["codex"]});
    house.ok("local.takeover", with);
    let (skill, rules) = ("paper/cx/skills/fold", "paper/cx/AGENTS.md");
    let (fold, note) = (
        "claude-code:skill:fold",
        "claude-code:always:claude-code-instructions",
    );
    let new = "它已经读到新内容";
    house.becomes(skill, "library/skills/fold");
    let ours = "paper/cc/skills/fold/SKILL.md";
    let before = house.read(ours);
    house.pushed_by_another("skills/fold/SKILL.md", &FOLD.replace("Once.", "Twice."));
    for _ in 0..2 {
        house.round();
        house.has_already(fold, skill, new);
        assert_eq!(house.read(ours), before);
        assert!(house.read(&format!("{skill}/SKILL.md")).contains("Twice."));
    }
    house.accept(fold);
    assert_eq!(house.waiting(), Vec::<Value>::new());

    // Told of the text. Code that comes later is there for nobody before that is confirmed.
    let then = "确认以后";
    house.pushed_by_another("skills/fold/run.sh", "#!/bin/sh\necho fold\n");
    house.round();
    house.has_already(fold, skill, then);
    assert!(!house.home.join(skill).join("run.sh").exists());
    assert!(!house.home.join("paper/cc/skills/fold/run.sh").exists());
    house.accept(fold);
    assert!(house.home.join(skill).join("run.sh").exists());

    house.becomes(rules, &format!("library/{NOTE}"));
    house.pushed_by_another(NOTE, "Desk rules, second.\nRun !`date` first.\n");
    house.round();
    house.has_already(note, rules, then);
    assert_eq!(house.times(rules, "Desk rules, second."), 0);
    assert_eq!(house.times(SHARED, "Desk rules, second."), 0);
    house.accept(note);
    assert_eq!(house.times(rules, "Desk rules, second."), 1);
    assert_eq!(house.times(SHARED, "Desk rules, second."), 1);
}

/// Applying one landing says it too, once.
#[test]
fn applying_one_landing_says_who_reads_along() {
    let house = furnished();
    house.becomes("paper/cx/AGENTS.md", SOUL);
    let hermes = json!({"target": "hermes"});
    let told = |effects: &Value| {
        let mut all = effects.as_array().unwrap().iter();
        all.any(|e| {
            let detail = e["detail"].as_str().unwrap();
            e["kind"] == "visibility_expansion" && detail.contains("Codex")
        })
    };
    // A second name of the file, somewhere: said before anything is confirmed.
    fs::hard_link(house.home.join(SOUL), house.home.join("copy.md")).unwrap();
    let e = house.call("local.plan", hermes.clone()).unwrap_err();
    assert_eq!(e.code, "blocked");
    assert!(e.message.contains(SOUL), "{e}");
    let details = e.details.unwrap();
    assert!(
        details["reason"].as_str().unwrap().contains("硬链接"),
        "{details}"
    );
    fs::remove_file(house.home.join("copy.md")).unwrap();

    let plan = house.ok("local.plan", hermes.clone());
    assert!(told(&plan["effects"]), "{plan:#}");
    house.ok("local.apply", hermes.clone());
    let plan = house.ok("local.plan", hermes.clone());
    assert!(!told(&plan["effects"]), "{plan:#}");
    assert_eq!(house.ok("local.apply", hermes.clone())["writes"], 0);
    // Told with the first one, so the next change goes on by itself.
    house.pushed_by_another("notes/hermes-soul.md", "Second soul.\n");
    house.follows();
    assert_eq!(house.waiting(), Vec::<Value>::new());
    assert_eq!(house.times(SOUL, "Second soul."), 1);
}

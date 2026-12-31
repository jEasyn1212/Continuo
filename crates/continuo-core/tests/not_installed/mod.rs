//! Taking over a computer that has only some of the agents (core model 8.2): what is certainly
//! not installed is passed over and said so; what is there but not reachable stops everything.
use super::{given_back::furnished, *};
use std::{
    collections::BTreeMap,
    os::unix::fs::{symlink, PermissionsExt},
};

const SOUL: &str = "Soul.\n";

impl House {
    /// Nothing of `agent` is on this computer: not the program, not a configuration.
    pub(super) fn uninstall(&self, agent: &str) {
        let paths: &[&str] = match agent {
            "claude-code" => &["paper/cc", ".local/lib/node_modules/@anthropic-ai"],
            "codex" => &["paper/cx", ".codex", ".local/lib/node_modules/@openai"],
            _ => &["paper/hm", ".hermes"],
        };
        for path in paths {
            let _ = fs::remove_dir_all(self.home.join(path));
        }
    }

    fn preview(&self) -> Value {
        self.ok("local.takeover_preview", json!({}))
    }

    /// Why nothing can be taken over; a blocked plan is never confirmable.
    pub(super) fn blocked(&self) -> (Value, String) {
        let plan = self.preview();
        assert_eq!(
            (&plan["ready"], &plan["plan"]),
            (&json!(false), &json!("")),
            "{plan:#}"
        );
        let [only] = &plan["blockers"].as_array().unwrap()[..] else {
            panic!("{:#}", plan["blockers"]);
        };
        let detail = only["detail"].as_str().unwrap().to_owned();
        assert_eq!(plan["skipped"], json!([]), "{detail}");
        (only.clone(), detail)
    }

    /// A program at `path`, doing `script`.
    fn program(&self, path: &str, script: &str) {
        self.put(path, &format!("#!/bin/sh\n{script}\n"));
        self.mode(path, 0o755);
    }

    fn mode(&self, path: &str, mode: u32) {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(self.home.join(path), mode).unwrap();
    }
}

fn targets(plan: &Value) -> Vec<&str> {
    let rows = plan["targets"].as_array().unwrap().iter();
    rows.map(|t| t["id"].as_str().unwrap()).collect()
}

/// Only Claude Code and Codex: both are taken over at once, Hermes is named as passed over, and
/// once it is installed and in the layout another takeover includes it.
#[test]
fn an_agent_that_is_not_installed_is_passed_over_until_it_is() {
    let house = House::new();
    house.uninstall("hermes");
    house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    house.import_all();

    let plan = house.preview();
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    assert_eq!(targets(&plan), ["claude-code", "codex"]);
    let [skipped] = &plan["skipped"].as_array().unwrap()[..] else {
        panic!("{:#}", plan["skipped"]);
    };
    assert_eq!(skipped["agent"], "hermes");
    assert_eq!(skipped["targets"], json!([]), "not in the layout either");
    let detail = skipped["detail"].as_str().unwrap();
    assert!(
        detail.contains("没找到 Hermes，这次跳过") && detail.contains("接上新装的 agent"),
        "{detail}"
    );
    let (done, asked) = house.asked("local.takeover", json!({"plan": plan["plan"]}));
    done.unwrap();
    // The person confirmed that Hermes is left out.
    let shown = asked[0].summary.join("\n");
    assert!(shown.contains(detail), "{shown}");
    assert!(house.read("paper/cc/CLAUDE.md").contains("continuo:start"));
    assert!(house.read("paper/cx/AGENTS.md").contains("continuo:start"));
    house.follows();
    assert!(!house.home.join(".hermes").exists() && !house.home.join("paper/hm").exists());

    // Installed later: it is no longer passed over, and the way to bring it in is said.
    house.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
    let (blocker, detail) = house.blocked();
    assert_eq!(blocker["kind"], "missing_required_resource");
    assert!(
        detail.contains("还没接进这套配置") && detail.contains("接上新装的 agent"),
        "{detail}"
    );
    house.put("paper/hm/SOUL.md", SOUL);
    house.import_all();
    house.take_over();
    let soul = house.read("paper/hm/SOUL.md");
    assert!(soul.contains("continuo:start"), "{soul}");
    assert_eq!(soul.matches(SOUL.trim()).count(), 1, "{soul}");
    house.follows();
}

/// It ran here, and its program is somewhere Continuo does not look: what it left of itself is
/// enough to stop, though none of it is ever read.
#[test]
fn an_agent_that_has_run_here_is_not_passed_over() {
    let house = furnished();
    for (agent, root, traces) in [
        (
            "codex",
            ".codex",
            &["auth.json", "sessions/one.jsonl", "history.jsonl"][..],
        ),
        (
            "claude-code",
            ".claude",
            &["settings.json", "projects/one/two.jsonl", "local/claude"],
        ),
        ("hermes", ".hermes", &[".env", "state.db"]),
    ] {
        house.uninstall(agent);
        assert_eq!(house.preview()["skipped"][0]["agent"], agent);
        for trace in traces {
            house.put(&format!("{root}/{trace}"), "nobody reads this");
            // Not readable, and still there.
            house.mode(&format!("{root}/{trace}"), 0);
            let (_, detail) = house.blocked();
            assert!(
                detail.contains(root) || detail.contains("现在不在"),
                "{detail}"
            );
            fs::remove_dir_all(house.home.join(root)).unwrap();
        }
        match agent {
            "codex" => {
                house.put(
                    ".local/lib/node_modules/@openai/codex/package.json",
                    r#"{"name":"@openai/codex","version":"0.177.4"}"#,
                );
                house.put("paper/cx/AGENTS.md", "Codex rules.\n");
            }
            _ => {
                house.put(
                    ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
                    r#"{"name":"@anthropic-ai/claude-code","version":"2.1.0"}"#,
                );
                house.put("paper/cc/CLAUDE.md", "Desk rules.\n");
            }
        }
        if agent != "hermes" {
            assert_eq!(house.preview()["ready"], true);
        }
    }
}

/// The other way round: the library's layout has all three, this computer does not (yet).
#[test]
fn the_layout_may_have_landings_for_an_agent_that_is_not_here() {
    let house = furnished();
    house.uninstall("hermes");
    let plan = house.preview();
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    assert_eq!(targets(&plan), ["claude-code", "codex"]);
    assert_eq!(plan["skipped"][0]["targets"], json!(["hermes"]));
    let detail = plan["skipped"][0]["detail"].as_str().unwrap();
    assert!(!detail.contains("接上新装的 agent"), "{detail}");
    // Its directory is not there: that is said, not that there is no configuration in it.
    let away = "paper/hm 现在不在，这次不交接它";
    assert!(detail.contains(away), "{detail}");
    // An empty one is there, without a configuration.
    fs::create_dir_all(house.home.join("paper/hm")).unwrap();
    let plan = house.preview();
    let detail = plan["skipped"][0]["detail"].as_str().unwrap();
    assert!(detail.contains("没找到 Hermes，这次跳过"), "{detail}");
    house.uninstall("hermes");
    let plan = house.preview();

    // What was confirmed left Hermes out: once it is there, that is another plan.
    let old = json!({"plan": plan["plan"]});
    house.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
    house.put("paper/hm/SOUL.md", SOUL);
    let (result, asked) = house.asked("local.takeover", old.clone());
    assert_eq!(result.unwrap_err().code, "plan_changed");
    assert!(asked.is_empty());
    house.uninstall("hermes");
    house.ok("local.takeover", old);
    house.follows();
    assert_eq!(house.ok("sync.held", json!({}))["held"], json!([]));
    let status = house.ok("local.status", json!({}));
    let [row] = &status["unavailable"].as_array().unwrap()[..] else {
        panic!("{status:#}");
    };
    assert_eq!(row["target"], "hermes");
    assert_eq!(row["error"]["code"], "not_found");
    // Nobody takes anything over here: nothing asks for that.
    let says = |words: &str| {
        let waits = "paper/hm 现在不在，这份配置先不写入";
        assert!(words.contains(waits) && words.contains("放回来"), "{words}");
        assert!(!words.contains("交接"), "{words}");
    };
    says(row["error"]["message"].as_str().unwrap());
    let details = &row["error"]["details"];
    assert_eq!(details["missing_directory"], "~/paper/hm");
    let (applied, _) = house.asked("local.apply", json!({"target": "hermes"}));
    says(&applied.unwrap_err().message);

    house.put(".hermes/hermes-agent/VERSION", "0.22.5\n");
    house.put("paper/hm/SOUL.md", SOUL);
    let plan = house.preview();
    assert_eq!(plan["skipped"], json!([]));
    assert_eq!(targets(&plan), ["claude-code", "codex", "hermes"]);
    house.take_over();
    assert_eq!(
        house.read("paper/hm/SOUL.md").matches(SOUL.trim()).count(),
        1
    );
}

/// Everything short of "not installed" stops the takeover and says what to do.
#[test]
fn an_agent_that_is_there_but_cannot_be_taken_over_is_not_passed_over() {
    let house = furnished();
    let package = ".local/lib/node_modules/@openai/codex/package.json";
    let installed = |version: &str| {
        house.put(
            package,
            &format!(r#"{{"name":"@openai/codex","version":"{version}"}}"#),
        );
    };

    // The program is there, its configuration is not.
    house.uninstall("codex");
    installed("0.177.4");
    let (blocker, detail) = house.blocked();
    assert_eq!(blocker["kind"], "missing_required_resource");
    assert_eq!(blocker["target"], "codex");
    let says = ["先运行一次 Codex", "paper/cx 现在不在"];
    assert!(says.iter().all(|w| detail.contains(w)), "{detail}");

    // Not a program anybody would run, but something is there.
    house.uninstall("codex");
    fs::create_dir_all(house.home.join(".local/bin")).unwrap();
    symlink("nowhere", house.home.join(".local/bin/codex")).unwrap();
    assert_eq!(house.blocked().0["target"], "codex");
    fs::remove_file(house.home.join(".local/bin/codex")).unwrap();

    // Folders without a file of Codex itself are not Codex: other tools make them.
    fs::create_dir_all(house.home.join("paper/cx")).unwrap();
    house.put(".codex/skills/fold/SKILL.md", "Fold.\n");
    let plan = house.preview();
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    assert_eq!(plan["skipped"][0]["targets"], json!(["codex"]));
    assert_eq!(targets(&plan), ["claude-code", "hermes"]);

    // No program, but a configuration: at its usual place, or where the layout has it.
    house.put(".codex/config.toml", "model = \"paper-1\"\n");
    let unknown = |why: &str| {
        let (blocker, detail) = house.blocked();
        assert_eq!(blocker["kind"], "adapter_read_only");
        let says = detail.contains("认不出 Codex 的版本") && detail.contains(why);
        assert!(says, "{why}: {detail}");
    };
    unknown("找不到它的程序");
    house.uninstall("codex");
    assert_eq!(house.preview()["skipped"][0]["agent"], "codex");
    house.put("paper/cx/AGENTS.md", "Codex rules.\n");
    unknown("找不到它的程序");

    // Where Homebrew puts it, asked and trusted the same way.
    let keg = "brew/Cellar/codex/bin/codex";
    house.program(keg, "echo 'codex-cli 0.177.4'");
    fs::create_dir_all(house.home.join("brew/bin")).unwrap();
    let link = house.home.join("brew/bin/codex");
    symlink("../Cellar/codex/bin/codex", &link).unwrap();
    assert_eq!(house.preview()["ready"], true);
    house.mode(keg, 0o777);
    unknown("别人也能改它");
    house.program(keg, "echo 'one day'");
    unknown("答的不是版本号");
    fs::remove_file(&link).unwrap();

    // A version Continuo does not write for.
    installed("9.9.9");
    let (blocker, detail) = house.blocked();
    assert_eq!(blocker["kind"], "adapter_read_only");
    assert!(
        detail.contains("9.9.9") && detail.contains("支持的是"),
        "{detail}"
    );

    // Asked, and it did not answer.
    fs::remove_file(house.home.join(package)).unwrap();
    house.program(".local/bin/codex", "exit 3");
    let (blocker, _) = house.blocked();
    assert_eq!(blocker["kind"], "agent_silent");
    let e = house
        .call("local.takeover", json!({"plan": "0".repeat(64)}))
        .unwrap_err();
    assert_eq!(e.code, "probe_failed");

    // A package beside it does not answer for it. Once it answers, its version counts, also
    // when the package names one that is not supported.
    installed("0.177.4");
    assert_eq!(house.blocked().0["kind"], "agent_silent");
    installed("9.9.9");
    house.program(".local/bin/codex", "echo 'codex-cli 0.177.4'");
    assert_eq!(house.preview()["ready"], true);

    // It reads another file than the one Continuo writes.
    house.put("paper/cx/AGENTS.override.md", "Mine.\n");
    let (_, detail) = house.blocked();
    assert!(detail.contains("AGENTS.override.md"), "{detail}");
    fs::remove_file(house.home.join("paper/cx/AGENTS.override.md")).unwrap();
    assert_eq!(house.preview()["ready"], true);

    // Paused on this machine.
    let local = ".config/continuo/local.toml";
    let text = house.read(local);
    house.put(local, &format!("disabled = [\"codex\"]\n{text}"));
    let (_, detail) = house.blocked();
    assert!(detail.contains("这台电脑已停用它"), "{detail}");
    house.put(local, &text);

    // None of the three: they are named, and there is nothing to take over.
    for agent in ["claude-code", "codex", "hermes"] {
        house.uninstall(agent);
    }
    fs::remove_file(house.home.join(".local/bin/codex")).unwrap();
    let plan = house.preview();
    assert_eq!(plan["ready"], false);
    assert_eq!(plan["skipped"].as_array().unwrap().len(), 3);
    let blockers = plan["blockers"].as_array().unwrap();
    assert_eq!(blockers.len(), 1, "{blockers:#?}");
}

impl House {
    pub(super) fn without(&self, agent: &str) -> Value {
        self.ok("local.takeover_preview", json!({"skip": [agent]}))
    }

    /// Everything below the folder of Codex, links as they are written.
    fn codex_files(&self) -> BTreeMap<PathBuf, String> {
        fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_symlink() {
                    let to = fs::read_link(&path).unwrap();
                    out.insert(path, to.to_str().unwrap().to_owned());
                } else if path.is_dir() {
                    walk(&path, out);
                } else {
                    let text = fs::read_to_string(&path).unwrap();
                    out.insert(path, text);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.home.join("paper/cx"), &mut out);
        out
    }

    /// Codex itself is off this computer, its configuration is not.
    pub(super) fn remove_codex_program(&self) {
        fs::remove_dir_all(self.home.join(".local/lib/node_modules/@openai")).unwrap();
    }

    fn install_codex(&self, version: &str) {
        self.put(
            ".local/lib/node_modules/@openai/codex/package.json",
            &format!(r#"{{"name":"@openai/codex","version":"{version}"}}"#),
        );
    }
}

/// What the program of an agent keeps from being taken over stops everything, until the person
/// goes on without that agent. Nothing of it is written, then or by a later round.
#[test]
fn the_person_may_go_on_without_an_agent_that_does_not_work() {
    let house = furnished();
    let before = house.codex_files();
    house.remove_codex_program();
    let (blocker, _) = house.blocked();
    assert_eq!(blocker["may_skip"], "codex");

    // Nobody but the person at this machine.
    let mcp = Caller::mcp(Policy::FULL);
    for (method, params) in [
        ("local.takeover_preview", json!({"skip": ["codex"]})),
        (
            "local.takeover",
            json!({"skip": ["codex"], "plan": "0".repeat(64)}),
        ),
    ] {
        let e = house.service.call(&mcp, method, params).unwrap_err();
        assert_eq!(e.code, "needs_local_confirmation", "{method}");
    }

    let plan = house.without("codex");
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    assert_eq!(targets(&plan), ["claude-code", "hermes"]);
    let skipped = &plan["skipped"][0];
    assert_eq!(
        (&skipped["agent"], &skipped["targets"], &skipped["chosen"]),
        (&json!("codex"), &json!(["codex"]), &json!(true))
    );
    // The choice is part of what is confirmed: neither half goes without the other.
    let digest = &plan["plan"];
    let e = house.call("local.takeover", json!({ "plan": digest }));
    assert_eq!(e.unwrap_err().code, "blocked");
    let with = json!({"plan": digest, "skip": ["codex"]});
    house.install_codex("9.9.9");
    let e = house.call("local.takeover", with.clone()).unwrap_err();
    assert_eq!(e.code, "plan_changed", "another reason");
    house.remove_codex_program();
    let (done, asked) = house.asked("local.takeover", with);
    done.unwrap();
    let detail = skipped["detail"].as_str().unwrap();
    let shown = asked[0].summary.join("\n");
    assert!(
        shown.contains(detail) && detail.contains("跳过 Codex"),
        "{shown}"
    );
    assert!(house.read("paper/cc/CLAUDE.md").contains("continuo:start"));
    assert_eq!(house.codex_files(), before);

    // Its landing is one nobody applied: rounds pass it over.
    house.pushed_by_another("notes/codex-instructions.md", "New codex rules.\n");
    house.follows();
    assert_eq!(house.codex_files(), before);
    let status = house.ok("local.status", json!({}));
    let rows = status["targets"].as_array().unwrap().iter();
    let left: Vec<_> = rows.filter(|r| r["not_started"] == true).collect();
    assert_eq!(left.len(), 1, "{status:#}");
    assert_eq!(left[0]["target"], "codex");
    assert_eq!(house.ok("sync.held", json!({}))["held"], json!([]));

    // It works again: the choice counts for nothing, and it is taken over with the others.
    house.install_codex("0.177.4");
    let plan = house.without("codex");
    assert_eq!(plan["skipped"], json!([]));
    assert_eq!(targets(&plan), ["claude-code", "codex", "hermes"]);
    house.take_over();
    assert_eq!(house.times("paper/cx/AGENTS.md", "New codex rules."), 1);
    house.follows();
}

/// Every reason that is about the program can be passed over, and no other.
#[test]
fn which_blockers_may_be_passed_over() {
    let house = furnished();
    let skips = |kind: &str| {
        let (blocker, detail) = house.blocked();
        assert_eq!(
            (&blocker["kind"], &blocker["may_skip"]),
            (&json!(kind), &json!("codex")),
            "{detail}"
        );
        let plan = house.without("codex");
        assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
        assert_eq!(targets(&plan), ["claude-code", "hermes"]);
        plan["skipped"][0]["detail"].as_str().unwrap().to_owned()
    };
    house.install_codex("9.9.9");
    assert!(skips("adapter_read_only").contains("9.9.9"));
    house.remove_codex_program();
    house.program(".local/bin/codex", "exit 3");
    assert!(skips("agent_silent").contains("没有问到"));
    let plan = house.without("codex");
    let with = json!({"plan": plan["plan"], "skip": ["codex"]});
    house.ok("local.takeover", with);
    fs::remove_file(house.home.join(".local/bin/codex")).unwrap();

    // Taken off, with something of it left at its usual place only.
    fs::remove_dir_all(house.home.join("paper/cx")).unwrap();
    house.put(".codex/config.toml", "model = \"paper-1\"\n");
    assert!(skips("missing_required_resource").contains("找不到它的程序"));

    // It is there and works: that it was never run, or is paused here, is not about that.
    house.uninstall("codex");
    house.install_codex("0.177.4");
    let (blocker, _) = house.blocked();
    assert_eq!(blocker["may_skip"], Value::Null);
    assert_eq!(house.without("codex")["ready"], false);
    // And none of the three is no takeover.
    let all = json!({"skip": ["claude-code", "codex", "hermes"]});
    assert_eq!(house.ok("local.takeover_preview", all)["ready"], false);
}

/// Taken over once, then its program goes: another takeover without it leaves what it has.
#[test]
fn what_an_agent_got_earlier_stays_when_it_is_passed_over() {
    let house = furnished();
    house.take_over();
    let before = house.codex_files();
    assert!(before.values().any(|text| text.contains("continuo:start")));
    house.remove_codex_program();
    let crane = "---\nname: crane\ndescription: Crane\n---\n\nTwice.\n";
    house.put("paper/cc/skills/crane/SKILL.md", crane);
    let desk = json!([{"agent": "claude-code", "root": "~/paper/cc"}]);
    let found = house.ok("import.batch_preview", json!({"sources": desk}));
    house.import(desk, house.suggested(&found));
    assert_eq!(house.blocked().0["may_skip"], "codex");
    let plan = house.without("codex");
    assert_eq!(plan["ready"], true, "{:#}", plan["blockers"]);
    house.ok(
        "local.takeover",
        json!({"plan": plan["plan"], "skip": ["codex"]}),
    );
    assert_eq!(house.codex_files(), before);
    house.follows();
    assert_eq!(house.codex_files(), before);
}

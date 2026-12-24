//! Taking over a computer that has only some of the agents (core model 8.2): what is certainly
//! not installed is passed over and said so; what is there but not reachable stops everything.
use super::{given_back::furnished, *};
use std::os::unix::fs::{symlink, PermissionsExt};

const SOUL: &str = "Soul.\n";

impl House {
    /// Nothing of `agent` is on this computer: not the program, not a configuration.
    fn uninstall(&self, agent: &str) {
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
    fn blocked(&self) -> (Value, String) {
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
        detail.contains("没找到 Hermes，这次跳过") && detail.contains("再导入"),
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
        detail.contains("布局里还没有接它") && detail.contains("再导入"),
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
                detail.contains(root) || detail.contains("没有它的配置"),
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
    assert!(!detail.contains("再导入"), "{detail}");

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
    assert!(detail.contains("先运行一次 Codex"), "{detail}");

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
    assert!(detail.contains("已在本机停用"), "{detail}");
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

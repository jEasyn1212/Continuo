//! An agent whose version Continuo cannot tell, does not write for, or was not told: its
//! landings wait, every operation gives the same reason in the same words, and the next round
//! after that goes on.
use super::*;
use std::os::unix::fs::symlink;

pub(super) struct Installed {
    pub(super) agent: &'static str,
    pub(super) name: &'static str,
    program: &'static str,
    /// The file that says its version, and one Continuo does not write for.
    pub(super) says: &'static str,
    other: &'static str,
    pub(super) native: usize,
}

pub(super) const CLAUDE: Installed = Installed {
    agent: "claude-code",
    name: "Claude Code",
    program: "claude",
    says: ".local/lib/node_modules/@anthropic-ai/claude-code/package.json",
    other: r#"{"name":"@anthropic-ai/claude-code","version":"3.5.0"}"#,
    native: 0,
};
pub(super) const CODEX: Installed = Installed {
    agent: "codex",
    name: "Codex",
    program: "codex",
    says: ".local/lib/node_modules/@openai/codex/package.json",
    other: r#"{"name":"@openai/codex","version":"3.5.0"}"#,
    native: 1,
};
pub(super) const HERMES: Installed = Installed {
    agent: "hermes",
    name: "Hermes",
    program: "hermes",
    says: ".hermes/hermes-agent/VERSION",
    other: "3.5.0\n",
    native: 2,
};

pub(super) fn run(path: &Path, script: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("no text: {v}"))
}

/// The row of `target` in a list of landings.
pub(super) fn row(list: &Value, target: &str) -> Value {
    let mut all = list.as_array().unwrap().iter();
    let found = all.find(|r| r["target"] == target);
    found.unwrap_or_else(|| panic!("{target}: {list}")).clone()
}

/// What a round says about `target`, after checking that only this landing waits.
fn round(lab: &Lab, target: &str, reason: &str) -> Value {
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    let held = apply["held"].as_array().unwrap();
    assert_eq!(held.len(), 1, "{apply}");
    assert_eq!(held[0]["key"]["target"], target);
    assert_eq!(held[0]["class"], "pause");
    assert_eq!(held[0]["reasons"], json!([{ "reason": reason }]));
    assert_eq!(apply["stopped"].as_array().unwrap().len(), 1, "{apply}");
    let stopped = row(&apply["stopped"], target);
    assert_eq!(stopped["reason"], reason);
    stopped
}

fn says_the_same_everywhere(it: &Installed) {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    let says = lab.home.join(it.says);
    let good = fs::read(&says).unwrap();
    let program = lab.home.join(".local/bin").join(it.program);
    for (reason, code) in [
        ("version_unknown", "blocked"),
        ("version_unsupported", "blocked"),
        ("no_answer", "probe_failed"),
    ] {
        match reason {
            "version_unsupported" => fs::write(&says, it.other).unwrap(),
            _ => fs::remove_file(&says).unwrap(),
        }
        if reason == "no_answer" {
            run(&program, "exit 3");
        }
        let (before, on_record) = (native(&lab), recorded(&lab, it.agent));
        let words = format!("Words for {reason}.");
        lab.note(&format!("{words}\n"));
        let stopped = round(&lab, it.agent, reason);
        let after = native(&lab);
        for (n, text) in after.iter().enumerate() {
            assert_eq!(text.contains(&words), n != it.native, "{reason}: {n}");
        }
        assert_eq!(after[it.native], before[it.native]);
        assert_eq!(recorded(&lab, it.agent), on_record);

        // Which agent, and what to do.
        let what = text(&stopped["what"]).to_owned();
        assert_eq!(stopped["agent"], it.agent);
        assert!(what.contains(it.name), "{what}");
        assert!(!text(&stopped["next"]).is_empty());

        // A second round, and everything else, says the same.
        assert_eq!(round(&lab, it.agent, reason), stopped);
        let listed = lab.ok("sync.held", json!({}));
        assert_eq!(listed["stopped"], json!([stopped]));
        let status = lab.ok("local.status", json!({}));
        for target in ["claude-code", "codex", "hermes"] {
            let mut said = row(&status["targets"], target)["stopped"].clone();
            if target == it.agent {
                said["target"] = json!(target);
                assert_eq!(said, stopped);
            } else {
                assert_eq!(said, Value::Null);
            }
        }
        let refused = |e: Error| {
            assert_eq!(e.code, code, "{e}");
            assert!(e.message.starts_with(&what), "{e}");
            let details = details(&e);
            assert_eq!(details["reason"], reason);
            let next = text(&details["next"]);
            assert!(next.starts_with(text(&stopped["next"])), "{next}");
        };
        let target = json!({"target": it.agent});
        refused(lab.fail("local.plan", target.clone(), code));
        let (result, asked) = lab.confirmed("local.apply", target);
        refused(result.unwrap_err());
        assert!(asked.is_empty());
        let (result, asked) = accept(&lab, it.agent);
        refused(result.unwrap_err());
        assert_eq!(asked, 0);
        let preview = lab.ok("local.takeover_preview", json!({}));
        let blocker = row(&preview["blockers"], it.agent);
        assert!(text(&blocker["detail"]).starts_with(&what), "{blocker}");
        assert_eq!(native(&lab), after);

        // It says a version again: one round, and nobody has to decide anything.
        fs::write(&says, &good).unwrap();
        let _ = fs::remove_file(&program);
        let apply = lab.ok("sync.run", json!({}))["apply"].clone();
        assert_eq!(apply["held"], json!([]), "{reason}: {apply}");
        assert_eq!(apply.get("stopped"), None, "{apply}");
        assert!(native(&lab)[it.native].contains(&words), "{reason}");
    }
}

#[test]
fn claude_code_without_a_version_to_write_for_says_so_everywhere() {
    says_the_same_everywhere(&CLAUDE);
}

#[test]
fn codex_without_a_version_to_write_for_says_so_everywhere() {
    says_the_same_everywhere(&CODEX);
}

#[test]
fn hermes_without_a_version_to_write_for_says_so_everywhere() {
    says_the_same_everywhere(&HERMES);
}

/// Where a version manager puts it, Continuo does not look. The way it names works: a link to
/// the program itself, and never to what volta or asdf put in front of it.
#[test]
fn an_agent_in_another_place_is_found_through_the_link_the_words_ask_for() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    let npm = lab.home.join(".local/lib/node_modules/@anthropic-ai");
    let own = lab
        .home
        .join("tools/node/22/lib/node_modules/@anthropic-ai");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::rename(&npm, &own).unwrap();
    lab.note("Kept by a version manager.\n");
    let next = |stopped: Value| text(&stopped["next"]).to_owned();
    let missing = next(round(&lab, "claude-code", "version_unknown"));
    for part in [
        "~/.local/bin、/opt/homebrew/bin 和 /usr/local/bin",
        "volta which claude",
        "asdf which claude",
        "不要链到它们的转发程序",
    ] {
        assert!(missing.contains(part), "{part}: {missing}");
    }

    let link = lab.home.join(".local/bin/claude");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let volta = lab.home.join(".volta/bin");
    run(&volta.join("volta-shim"), "exit 126");
    symlink("volta-shim", volta.join("claude")).unwrap();
    let asdf = lab.home.join(".asdf/shims/claude");
    run(&asdf, "exit 126");
    for shim in [volta.join("claude"), asdf] {
        symlink(shim, &link).unwrap();
        let next = next(round(&lab, "claude-code", "no_answer"));
        assert!(
            next.contains("转发程序") && next.contains("which claude"),
            "{next}"
        );
        assert!(!next.contains("再试一次就好"), "trying again does not help");
        fs::remove_file(&link).unwrap();
    }

    let real = own.join("claude-code/cli.js");
    run(&real, "exit 1");
    symlink(&real, &link).unwrap();
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    assert_eq!(apply["held"], json!([]), "{apply}");
    assert!(lab.claude_md().contains("Kept by a version manager."));
}

/// An update of Continuo may write for other versions than the one before: what is on record is
/// then a version nobody writes for any more. The landing is judged with the one the agent says
/// now, so it does not wait one more round.
#[test]
fn a_landing_recorded_with_a_version_of_old_goes_on_in_one_round() {
    use continuo_core::v2::{contract::Changeset, effective::Ledger, writer::Writer};
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    {
        let env = lab.service.env();
        let lock = env.lock().unwrap();
        let writer = Writer::new(env.paths());
        let mut loaded = Ledger::load(env.paths(), &writer).unwrap();
        for (agent, version) in [("claude-code", None), ("codex", Some("0.100.0"))] {
            let landing = loaded.ledger.landings.get_mut(agent).unwrap();
            landing.instance.version = version.map(str::to_owned);
            landing.instance.read_only = true;
        }
        let change = loaded.ledger.change(env.paths(), &loaded.node).unwrap();
        let changes = Changeset {
            changes: vec![change],
            reverts: None,
            links: Vec::new(),
        };
        writer.apply(&lock, &changes).unwrap();
    }
    assert_eq!(recorded(&lab, "codex")["version"], "0.100.0");
    lab.note("After an update.\n");
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    assert_eq!(apply["held"], json!([]), "{apply}");
    for text in native(&lab) {
        assert!(text.contains("After an update."));
    }
    assert_eq!(recorded(&lab, "codex")["version"], "0.177.4");
}

/// What asks in any case is said beside the version, so nobody is promised that it is written by
/// itself later; and it is not.
#[test]
fn what_asks_anyway_says_so_while_the_version_is_missing() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    let says = lab.home.join(CLAUDE.says);
    let good = fs::read(&says).unwrap();
    fs::remove_file(&says).unwrap();
    let before = native(&lab);
    lab.note("Read @~/elsewhere.md first.\n");
    let mine = |report: &Value| {
        let held = report["held"].as_array().unwrap();
        let mut held = held.iter().filter(|h| h["key"]["target"] == CLAUDE.agent);
        held.next().unwrap()["reasons"].clone()
    };
    let version = json!({"reason": "version_unknown"});
    let reads = json!({"reason": "effect", "kind": "external_reference"});
    lab.ok("sync.run", json!({}));
    assert_eq!(
        mine(&lab.ok("sync.held", json!({}))),
        json!([reads, version])
    );

    fs::write(&says, &good).unwrap();
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    assert_eq!(mine(&apply), json!([reads]));
    assert_eq!(native(&lab)[CLAUDE.native], before[CLAUDE.native]);
}

/// A round and its undo, as `lab` has them now.
fn to_undo(lab: &Lab, text: &str) -> Value {
    lab.note(&format!("{text}\n"));
    let record = lab.ok("sync.run", json!({}))["apply"]["record"].clone();
    assert!(native(lab).iter().all(|t| t.contains(text)));
    json!({ "record": record })
}

/// Taking back is the person's way out: an undo writes what was there before, for the last
/// version on record, whichever way the version is missing. Its grade is the same, nothing
/// else is written, and what was taken back stays so when the version is there again.
#[test]
fn an_undo_does_not_wait_for_a_version() {
    for reason in ["version_unknown", "version_unsupported", "no_answer"] {
        let lab = Lab::new();
        three_agents(&lab);
        lab.take_over();
        let says = lab.home.join(CODEX.says);
        let program = lab.home.join(".local/bin").join(CODEX.program);
        let good = fs::read(&says).unwrap();
        let undo = to_undo(&lab, "To be undone.");
        fs::remove_file(&says).unwrap();
        match reason {
            "version_unsupported" => fs::write(&says, CODEX.other).unwrap(),
            "no_answer" => run(&program, "exit 1"),
            _ => {}
        }
        // Still nothing new is written.
        let e = lab.batch("local.plan", json!({"target": "codex"}));
        assert_eq!(details(&e.unwrap_err())["reason"], reason);
        lab.confirmed("sync.undo_apply", undo).0.unwrap();
        let undone = || !native(&lab).iter().any(|t| t.contains("To be undone."));
        assert!(undone(), "{reason}");
        assert_eq!(recorded(&lab, "codex")["version"], "0.177.4");
        fs::write(&says, &good).unwrap();
        let _ = fs::remove_file(&program);
        lab.ok("sync.run", json!({}));
        assert!(undone(), "{reason}");
    }
}

/// Restoring a hand edit puts the library's text into the file, so it waits like an apply.
#[test]
fn nothing_is_restored_for_an_agent_without_a_version() {
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    to_undo(&lab, "To be undone.");
    let says = lab.home.join(CODEX.says);
    let good = fs::read(&says).unwrap();
    let before = native(&lab);
    let file = lab.home.join(".codex/AGENTS.md");
    fs::write(&file, before[1].replace("To be undone.", "By hand.")).unwrap();
    let status = lab.ok("local.status", json!({}));
    let region = row(&status["targets"], "codex")["regions"][0]["region"].clone();
    let mut restore = json!({"action": "restore"});
    for key in ["target", "path", "locator"] {
        restore[key] = region[key].clone();
    }
    fs::write(&says, CODEX.other).unwrap();
    let (result, asked) = lab.confirmed("local.reclaim", restore.clone());
    let e = result.unwrap_err();
    assert_eq!(details(&e)["reason"], "version_unsupported", "{e}");
    assert!(asked.is_empty());
    assert!(agents_md(&lab).contains("By hand."));

    fs::write(&says, &good).unwrap();
    lab.confirmed("local.reclaim", restore).0.unwrap();
    assert!(!agents_md(&lab).contains("By hand."));
}

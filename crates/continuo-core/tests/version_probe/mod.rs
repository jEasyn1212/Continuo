//! What a version probe that does not answer, or answers something new, does to an operation.
//! The fake `codex` follows a script: its N-th start behaves as line N of `modes` says.
use super::*;
use std::os::unix::fs::PermissionsExt;

mod ahead;
mod newer;
mod stopped;

const FAKE: &str = r#"#!/bin/sh
d=${0%/*}/fake
n=$(($(cat "$d/count") + 1))
echo $n > "$d/count"
mode=$(sed -n "${n}p" "$d/modes")
case "${mode:-$(cat "$d/default")}" in
  slow) sleep 20 ;;
  fail) exit 3 ;;
  pipe) sleep 1 & ;;
  new) echo 'codex-cli 9.9.9'; exit ;;
  moved) cp "$0" "$0.new"; mv "$0.new" "$0" ;;
esac
echo 'codex-cli 0.177.4'
"#;

/// Reads the script back: how often it ran.
fn starts(lab: &Lab) -> usize {
    let count = fs::read_to_string(lab.home.join(".local/bin/fake/count")).unwrap();
    count.trim().parse().unwrap()
}

/// From now on, start `at` (1 is the next one) behaves as `mode`, every other one as `default`.
fn script(lab: &Lab, default: &str, at: usize, mode: &str) {
    let dir = lab.home.join(".local/bin/fake");
    fs::create_dir_all(&dir).unwrap();
    let lines: String = (1..at).map(|_| format!("{default}\n")).collect();
    fs::write(dir.join("count"), "0\n").unwrap();
    fs::write(dir.join("default"), default).unwrap();
    fs::write(dir.join("modes"), format!("{lines}{mode}\n")).unwrap();
}

fn faked(lab: &Lab) {
    three_agents(lab);
    // Without the installed package Codex is asked by running it.
    fs::remove_dir_all(lab.home.join(".local/lib/node_modules/@openai")).unwrap();
    let program = lab.home.join(".local/bin/codex");
    script(lab, "ok", 1, "ok");
    fs::write(&program, FAKE).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
}

fn agents_md(lab: &Lab) -> String {
    fs::read_to_string(lab.home.join(".codex/AGENTS.md")).unwrap()
}

/// What the effective ledger has on record about the landing of `agent`.
fn recorded(lab: &Lab, agent: &str) -> Value {
    let paths = lab.service.env().paths();
    let ledger = continuo_core::v2::effective::Ledger::load(
        paths,
        &continuo_core::v2::writer::Writer::new(paths),
    )
    .unwrap()
    .ledger;
    serde_json::to_value(&ledger.landings[agent].instance).unwrap()
}

fn accept(lab: &Lab, target: &str) -> (Result<Value, Error>, usize) {
    let item = format!("{target}:always:claude-code-instructions");
    let (result, asked) = lab.confirmed("sync.decide", json!({"item": item, "decision": "accept"}));
    (result, asked.len())
}

fn details(e: &Error) -> &Value {
    e.details.as_ref().unwrap()
}

/// Taken over, with a dynamic command that waits for a decision on every target.
fn waiting() -> Lab {
    let lab = Lab::new();
    faked(&lab);
    lab.take_over();
    lab.note("Run !`make check` first.\n");
    lab.ok("sync.run", json!({}));
    lab
}

/// The defect: accepting a change for Claude Code asked Codex for its version four times, and
/// one answer that did not come made the confirmed plan look like another one.
#[test]
fn an_accepted_change_rests_on_one_answer_and_a_check_before_writing() {
    let lab = waiting();
    let (claude, codex, on_record) = (lab.claude_md(), agents_md(&lab), recorded(&lab, "codex"));
    assert_eq!(on_record["version"], "0.177.4");
    let untouched = || {
        assert_eq!(lab.claude_md(), claude);
        assert_eq!(agents_md(&lab), codex);
        assert_eq!(recorded(&lab, "codex"), on_record);
    };

    // It stops answering after the person confirmed. Whether the plan still holds is not known,
    // so nothing is written, and it is not called a change.
    script(&lab, "ok", 2, "fail");
    let (result, asked) = accept(&lab, "claude-code");
    let e = result.unwrap_err();
    assert_eq!((e.code.as_str(), asked), ("probe_failed", 1), "{e}");
    assert_eq!(details(&e)["agents"], json!({"codex": "failed"}));
    untouched();

    script(&lab, "ok", 2, "slow");
    let e = accept(&lab, "claude-code").0.unwrap_err();
    assert_eq!(e.code, "probe_failed", "{e}");
    assert_eq!(details(&e)["agents"], json!({"codex": "timeout"}));
    untouched();

    // Really another version: the confirmation is void, also for a target that is not Codex.
    script(&lab, "ok", 2, "new");
    let (result, asked) = accept(&lab, "claude-code");
    let e = result.unwrap_err();
    assert_eq!((e.code.as_str(), asked), ("confirmation_stale", 1), "{e}");
    assert_eq!(
        details(&e)["versions"],
        json!([{"agent": "codex", "before": "0.177.4", "now": "9.9.9"}])
    );
    untouched();

    // It does not answer from the start: its own change cannot be accepted and nobody is asked.
    script(&lab, "fail", 1, "fail");
    let (result, asked) = accept(&lab, "codex");
    let e = result.unwrap_err();
    assert_eq!((e.code.as_str(), asked), ("probe_failed", 0), "{e}");
    untouched();

    // The other agent's change goes through, and what is known about Codex stays on record.
    let (result, asked) = accept(&lab, "claude-code");
    assert_eq!(result.unwrap()["applied"][0]["target"], "claude-code");
    assert_eq!(asked, 1);
    assert!(lab.claude_md().contains("make check"));
    assert_eq!(agents_md(&lab), codex);
    assert_eq!(recorded(&lab, "codex"), on_record);

    // A process that outlives the launcher holds its output open: the answer counts.
    script(&lab, "pipe", 1, "pipe");
    let (result, _) = accept(&lab, "codex");
    assert_eq!(result.unwrap()["applied"][0]["target"], "codex");
    assert!(agents_md(&lab).contains("make check"));
    assert_eq!(starts(&lab), 2, "asked once, and once more before writing");
}

/// A round while Codex does not answer: the others move, Codex waits with the reason, and the
/// next round that hears from it catches up by itself.
#[test]
fn a_round_without_an_answer_holds_that_agent_only_and_heals() {
    let lab = Lab::new();
    faked(&lab);
    lab.take_over();
    let (codex, on_record) = (agents_md(&lab), recorded(&lab, "codex"));
    lab.note("Plain words.\n");
    script(&lab, "fail", 1, "fail");
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    let held = apply["held"].as_array().unwrap();
    assert_eq!(held.len(), 1, "{apply}");
    assert_eq!(held[0]["key"]["target"], "codex");
    assert_eq!(held[0]["class"], "pause");
    assert_eq!(held[0]["reasons"], json!([{"reason": "no_answer"}]));
    assert!(lab.claude_md().contains("Plain words."));
    assert_eq!(agents_md(&lab), codex);
    assert_eq!(
        recorded(&lab, "codex"),
        on_record,
        "nothing is recorded as unknown"
    );

    // Accepting it now is not an answer to the question either.
    let e = accept(&lab, "codex").0.unwrap_err();
    assert_eq!(e.code, "probe_failed", "{e}");
    let list = lab.ok("adapter.list", json!({}));
    let of = |list: &Value| {
        let mut all = list["adapters"].as_array().unwrap().iter();
        all.find(|a| a["id"] == "codex").unwrap()["instances"][0].clone()
    };
    assert_eq!(of(&list)["support"], "no_answer");

    script(&lab, "ok", 1, "ok");
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    assert_eq!(apply["held"], json!([]), "{apply}");
    assert!(agents_md(&lab).contains("Plain words."));
    assert_eq!(
        of(&lab.ok("adapter.list", json!({})))["support"],
        "supported"
    );
}

/// Preview and execution are two calls. The second one does not hear from Codex: that is said,
/// instead of a plan that changed or an agent that cannot be written.
#[test]
fn a_takeover_says_when_an_agent_did_not_answer() {
    let lab = Lab::new();
    faked(&lab);
    let before = native(&lab);
    script(&lab, "fail", 1, "fail");
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], false);
    assert_eq!(preview["blockers"].as_array().unwrap().len(), 1);
    assert_eq!(preview["blockers"][0]["kind"], "agent_silent");
    script(&lab, "ok", 1, "ok");
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{}", preview["blockers"]);

    for (at, asked) in [(1, 0), (2, 1)] {
        script(&lab, "ok", at, "fail");
        let (result, shown) = lab.confirmed("local.takeover", json!({"plan": preview["plan"]}));
        assert_eq!(result.unwrap_err().code, "probe_failed");
        assert_eq!(shown.len(), asked);
        assert_eq!(native(&lab), before, "nothing was written");
    }
    script(&lab, "ok", 1, "ok");
    let (result, _) = lab.confirmed("local.takeover", json!({"plan": preview["plan"]}));
    result.unwrap();
    assert_ne!(native(&lab), before);
}

/// Claude Code is written in the versions its manifest names, 1.x and 2.x, and only when it
/// says which one it is.
#[test]
fn claude_code_is_written_in_the_versions_that_are_supported() {
    let lab = Lab::new();
    lab.imported();
    applied(&lab);
    let package = lab
        .home
        .join(".local/lib/node_modules/@anthropic-ai/claude-code/package.json");
    let instance = || {
        let list = lab.ok("adapter.list", json!({}));
        let mut all = list["adapters"].as_array().unwrap().iter();
        all.find(|a| a["id"] == "claude-code").unwrap()["instances"][0].clone()
    };
    let installed = |version: &str| {
        let about = json!({"name": "@anthropic-ai/claude-code", "version": version});
        fs::write(&package, about.to_string()).unwrap();
    };
    for version in ["1.0.0", "1.0.128", "2.0.14", "2.1.143"] {
        installed(version);
        let found = instance();
        assert_eq!(found["version"], version);
        assert_eq!(found["support"], "supported", "{found}");
        lab.ok("local.plan", json!({}));
    }

    // The program is asked when there is no package, and may not answer.
    fs::remove_file(&package).unwrap();
    let program = lab.home.join(".local/bin/claude");
    let says = |script: &str| {
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    };
    let before = lab.claude_md();
    lab.note("Said by the program.\n");
    says("exit 1");
    assert_eq!(instance()["support"], "no_answer");
    let e = lab.fail("local.plan", json!({}), "probe_failed");
    assert_eq!(details(&e)["agents"], json!({"claude-code": "failed"}));
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.claude_md(), before);
    says("echo '2.1.143 (Claude Code)'");
    lab.ok("sync.run", json!({}));
    assert!(lab.claude_md().contains("Said by the program."));

    fs::remove_file(&program).unwrap();
    let before = lab.claude_md();
    lab.note("Only for a version that is known.\n");
    for (version, support) in [
        ("0.2.126", "unsupported"),
        ("3.0.0", "unsupported"),
        ("latest", "unknown"),
    ] {
        installed(version);
        assert_eq!(instance()["support"], support, "{version}");
        lab.fail("local.plan", json!({}), "blocked");
        lab.ok("sync.run", json!({}));
        assert_eq!(lab.claude_md(), before, "{version}");
    }
}

/// A Hermes from its source, as slow as a busy machine makes it. A page shows everything else
/// and says that it is still asking; what writes waits for the answer and asks for itself.
#[test]
fn a_slow_agent_keeps_no_page_waiting() {
    const SAYS: &str = r#"#!/bin/sh
echo x >> "ROOT/starts"
until [ -e "ROOT/open" ]; do sleep 0.05; done
cat <<'END'
Hermes Agent v0.22.5+19732.ga428f53 (2026.9.24) · stable · local a428f5344f77
Install directory: /paper/hermes-agent
Install method: git
Python: 3.14.9
OpenAI SDK: 2.54.0
Update available — run 'hermes update'
END
"#;
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    let root = lab.home.join(".hermes/hermes-agent");
    // Behind the program, as it is with an installation from the source.
    fs::write(root.join("VERSION"), "0.22.4\n").unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/HEAD"), "a".repeat(40)).unwrap();
    let says = SAYS.replace("ROOT", root.to_str().unwrap());
    fs::write(root.join("hermes"), says).unwrap();
    let mode = fs::Permissions::from_mode(0o700);
    fs::set_permissions(root.join("hermes"), mode).unwrap();
    fs::create_dir_all(lab.home.join(".local/bin")).unwrap();
    let link = lab.home.join(".local/bin/hermes");
    std::os::unix::fs::symlink(root.join("hermes"), link).unwrap();
    let starts = || {
        fs::read_to_string(root.join("starts"))
            .unwrap()
            .lines()
            .count()
    };

    // The program answers when this test lets it, however long the pages take until then.
    let env = lab.service.env().clone().for_page();
    let service = Service::new(env.with_version_wait(std::time::Duration::from_secs(120)));
    let page = |method: &str| {
        let caller = Caller::web(Policy::FULL);
        service.call(&caller, method, json!({})).unwrap()
    };
    let hermes = |list: &Value| {
        let mut all = list["adapters"].as_array().unwrap().iter();
        all.find(|a| a["id"] == "hermes").unwrap()["instances"][0].clone()
    };
    let status = page("local.status");
    assert_eq!(status["asking"], json!(["hermes"]));
    for row in status["targets"].as_array().unwrap() {
        let waits = row["target"] == "hermes";
        assert_eq!(row["stopped"]["reason"] == "asking", waits, "{row}");
        assert_eq!(row["stopped"].is_null(), !waits, "{row}");
    }
    assert_eq!(hermes(&page("adapter.list"))["support"], "asking");
    let scan = page("local.scan");
    let mut found = scan["instances"].as_array().unwrap().iter();
    assert!(found.any(|i| i["agent"] == "hermes" && i["asking"] == true));
    // Nothing waits, so neither of these is about a version.
    for method in ["sync.held", "sync.status"] {
        assert!(page(method).get("asking").is_none(), "{method}");
    }

    fs::write(root.join("open"), "").unwrap();
    let status = loop {
        let status = page("local.status");
        if status.get("asking").is_none() {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    for row in status["targets"].as_array().unwrap() {
        assert!(row["stopped"].is_null(), "{row}");
    }
    let found = hermes(&page("adapter.list"));
    assert_eq!(
        (&found["version"], &found["support"]),
        (&json!("0.22.5"), &json!("supported"))
    );
    // The same code still runs: neither a page nor a command line asks again.
    assert_eq!(
        hermes(&lab.ok("adapter.list", json!({})))["version"],
        "0.22.5"
    );
    assert_eq!(starts(), 1, "asked once");

    // What writes asks again, also while the answer is known.
    lab.note("Plain words.\n");
    let apply = lab.ok("sync.run", json!({}))["apply"].clone();
    assert_eq!(apply["held"], json!([]), "{apply}");
    let soul = fs::read_to_string(lab.home.join(".hermes/SOUL.md")).unwrap();
    assert!(soul.contains("Plain words."));
    assert!(starts() > 1);
}

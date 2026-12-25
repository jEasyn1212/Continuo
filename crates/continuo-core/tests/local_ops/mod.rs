//! What "this machine" shows before it acts (docs/m1-interfaces.md §12.16): the previews of a
//! rollback, a hand edit and a takeover revert, the binding each one hands to the operation,
//! and the takeover state in `local.status`. A preview never writes, never shows a credential
//! or a path of this machine in a diff, and never lets the operation do something else.
mod retention;

use super::*;
use continuo_core::v2::{
    contract::{LocalPaths, PathGuard, TxLock},
    takeover::store::{self, BatchStatus, RevertIncomplete, TakeoverState},
};
use std::collections::BTreeMap;

type Node = (u32, i64, i64, Vec<u8>);
type Confirmed = (Result<Value, Error>, Vec<ConfirmationRequest>);

/// Every node under HOME with its mode and bytes, and a file's modification time (a private
/// export some previews read from is made and removed inside Continuo's own directory).
fn tree(root: &Path) -> BTreeMap<PathBuf, Node> {
    use std::os::unix::fs::MetadataExt;
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Node>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let mut at = (meta.mtime(), meta.mtime_nsec());
            let bytes = if meta.is_symlink() {
                fs::read_link(&path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes()
            } else if meta.is_file() {
                fs::read(&path).unwrap()
            } else {
                walk(&path, out);
                at = (0, 0);
                Vec::new()
            };
            out.insert(path, (meta.mode(), at.0, at.1, bytes));
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

impl Lab {
    /// A read that changes nothing under HOME, seen by a caller that may do everything.
    fn look(&self, method: &str, params: Value) -> Value {
        let before = tree(&self.home);
        let out = self.ok(method, params);
        let after = tree(&self.home);
        for (path, node) in &after {
            assert_eq!(Some(node), before.get(path), "{method} wrote {path:?}");
        }
        assert_eq!(before.len(), after.len(), "{method} removed something");
        out
    }

    fn does(&self, method: &str, params: Value) -> Value {
        let (result, _) = self.confirmed(method, params);
        result.unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn refuses(&self, method: &str, params: Value, code: &str) -> Error {
        let before = tree(&self.home);
        let (result, shown) = self.confirmed(method, params);
        let e = result.unwrap_err();
        assert_eq!(e.code, code, "{method}: {e} {:?}", e.details);
        assert!(shown.is_empty(), "{method}: nothing to confirm");
        assert_eq!(tree(&self.home), before, "{method} wrote something");
        e
    }

    pub(super) fn note(&self, line: &str) {
        let mut note = fs::read(self.library().join(NOTE)).unwrap();
        note.extend_from_slice(line.as_bytes());
        self.reviewed_edit(NOTE, &note);
    }

    /// The imported note, a skill with a script and a connection, reviewed but not applied.
    fn with_code(&self) {
        self.imported();
        let set = fs::read_to_string(self.library().join("sets/common.toml")).unwrap();
        let set = format!("{set}skills = [\"fold\"]\nmcp = [\"fold\"]\n");
        self.reviewed_files(&[
            ("skills/fold/SKILL.md", FOLD_SKILL, false),
            ("skills/fold/run.sh", FOLD_RUN, true),
            ("mcp/fold.toml", FOLD_MCP, false),
            ("sets/common.toml", set.as_bytes(), false),
        ]);
    }

    /// The layout installs skills as copies.
    fn copies(&self) {
        let layout = fs::read_to_string(self.library().join("layouts/default.toml")).unwrap();
        self.reviewed_edit(
            "layouts/default.toml",
            format!("{layout}install = \"copy\"\n").as_bytes(),
        );
    }

    pub(super) fn take_over(&self) -> String {
        let preview = self.ok("local.takeover_preview", json!({}));
        self.does("local.takeover", json!({"plan": preview["plan"]}))["batch_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn takeover_status(&self) -> Value {
        self.look("local.status", json!({}))["takeover"].clone()
    }

    fn state_file(&self) -> PathBuf {
        self.config().join("state/takeover/state.json")
    }

    fn takeover_state(&self) -> TakeoverState {
        store::load_state(&LocalPaths::for_home(&self.home.canonicalize().unwrap())).unwrap()
    }

    fn set_takeover_state(&self, state: &TakeoverState) {
        let home = self.home.canonicalize().unwrap();
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &LocalPaths::for_home(&home)).unwrap();
        store::save_state(&lock, state).unwrap();
    }

    /// No diff carries a path of this machine.
    fn shareable(&self, diffs: &Value) {
        fn walk(value: &Value, home: &str) {
            match value {
                Value::Object(map) => {
                    for (key, value) in map {
                        if let ("diff", Value::String(diff)) = (key.as_str(), value) {
                            assert!(!diff.contains(home), "{diff}");
                        }
                        walk(value, home);
                    }
                }
                Value::Array(list) => list.iter().for_each(|v| walk(v, home)),
                _ => {}
            }
        }
        walk(diffs, self.home.to_str().unwrap());
        walk(diffs, self.home.canonicalize().unwrap().to_str().unwrap());
    }
}

fn ids(receipts: &Value) -> Vec<&str> {
    receipts["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect()
}

fn diff(file: &Value) -> &str {
    file["diff"].as_str().unwrap_or_else(|| panic!("{file}"))
}

#[test]
fn a_rollback_is_previewed_and_only_the_previewed_one_runs() {
    let lab = Lab::new();
    lab.imported();
    assert_eq!(
        lab.look("local.receipts", json!({})),
        json!({"receipts": []})
    );
    lab.fail("local.rollback_preview", json!({}), "not_found");
    let plan = lab.look("local.plan", json!({}));
    let (first, _) = grades::check("local.apply first", || {
        lab.confirmed("local.apply", json!({"plan": plan["binding"]}))
    });
    let first = first.unwrap()["receipt"].as_str().unwrap().to_owned();
    let once = lab.claude_md();
    lab.note("Fold along the grain.\n");
    let (second, _) = grades::check("local.apply text", || {
        lab.confirmed("local.apply", json!({}))
    });
    let second = second.unwrap()["receipt"].as_str().unwrap().to_owned();
    let twice = lab.claude_md();

    // The first apply was written over since: only the second can be rolled back now.
    let listed = lab.look("local.receipts", json!({}));
    assert_eq!(ids(&listed), [second.as_str()], "{listed}");
    let row = &listed["receipts"][0];
    assert_eq!(row["kind"], "apply");
    assert_eq!(row["latest"], true);
    assert_eq!(row["targets"], json!(["claude-code"]));
    assert_eq!(row["files"][0]["change"], "modify");
    assert!(row["files"][0]["path"]
        .as_str()
        .unwrap()
        .ends_with("/.claude/CLAUDE.md"));
    assert_eq!(row["files"].as_array().unwrap().len(), 1, "{row}");
    assert!(row["at"].as_u64().unwrap() > 1_700_000_000, "{row}");
    assert_eq!(
        lab.look("local.receipts", json!({"target": "claude-code"})),
        listed
    );
    assert_eq!(
        lab.look("local.receipts", json!({"target": "codex"})),
        json!({"receipts": []})
    );

    let preview = lab.look("local.rollback_preview", json!({}));
    assert_eq!(preview["receipt"], second.as_str());
    assert_eq!(preview["effects"], json!([]));
    assert_eq!(preview["files"].as_array().unwrap().len(), 1);
    let shown = diff(&preview["files"][0]);
    assert!(shown.starts_with("--- a/~/.claude/CLAUDE.md\n"), "{shown}");
    assert!(shown.contains("\n-Fold along the grain.\n"), "{shown}");
    lab.shareable(&preview);
    assert_eq!(
        lab.look("local.rollback_preview", json!({"receipt": second})),
        preview
    );

    // A hand edit in between: refused, listed nowhere, and kept.
    let edited = format!("{twice}\nMine.\n");
    fs::write(lab.home.join(".claude/CLAUDE.md"), &edited).unwrap();
    let plan = json!({"plan": preview["binding"]});
    lab.refuses("local.rollback", plan.clone(), "external_change");
    lab.fail("local.rollback_preview", json!({}), "external_change");
    assert_eq!(lab.look("local.receipts", json!({}))["receipts"], json!([]));
    assert_eq!(lab.claude_md(), edited);
    fs::write(lab.home.join(".claude/CLAUDE.md"), &twice).unwrap();

    // Another apply in between: `latest` is a different receipt, so the plan is refused.
    lab.note("Then unfold.\n");
    applied(&lab);
    lab.refuses("local.rollback", plan.clone(), "plan_changed");
    let newer = lab.look("local.rollback_preview", json!({}));
    assert_ne!(newer["binding"], preview["binding"]);
    lab.ok("local.rollback", json!({"plan": newer["binding"]}));
    assert_eq!(lab.claude_md(), twice);

    let (rolled, shown) = grades::check("local.rollback text", || {
        lab.confirmed(
            "local.rollback",
            json!({"plan": lab.look("local.rollback_preview", json!({}))["binding"]}),
        )
    });
    assert_eq!(rolled.unwrap()["reverted"], second.as_str());
    assert!(shown.is_empty());
    assert_eq!(lab.claude_md(), once);
    let listed = lab.look("local.receipts", json!({}));
    assert_eq!(ids(&listed), [first.as_str()], "{listed}");
    lab.sentinel_intact();
}

/// Scripts and connections keep their grade with `plan`: writing them needs the owner, taking
/// them away the person, and what is confirmed is exactly what the preview named.
#[test]
fn a_plan_never_lowers_the_grade_of_an_apply_or_a_rollback() {
    let lab = Lab::new();
    lab.with_code();
    lab.copies();
    let script = lab.home.join(".claude/skills/fold/run.sh");
    let plan = lab.look("local.plan", json!({}));
    let of = |name: &str| {
        let files = plan["files"].as_array().unwrap();
        files
            .iter()
            .find(|f| f["path"].as_str().unwrap().ends_with(name))
            .unwrap_or_else(|| panic!("{name}: {plan}"))
    };
    assert_eq!(
        diff(of(".claude.json")),
        "+ /mcpServers/fold\n",
        "names only"
    );
    assert!(diff(of("fold/run.sh")).contains("+echo fold\n"));
    let (result, shown) = grades::check("local.apply mcp and script", || {
        lab.confirmed("local.apply", json!({"plan": plan["binding"]}))
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown[0].binding, plan["binding"].as_str().unwrap());
    assert_eq!(fs::read(&script).unwrap(), FOLD_RUN);
    let again = lab.ok("local.apply", json!({}));
    assert_eq!(again["writes"], 0, "{again}");

    // A second version of the script, then back to the first, then to nothing.
    lab.reviewed_files(&[("skills/fold/run.sh", b"#!/bin/sh\necho twice\n", true)]);
    let plan = lab.look("local.plan", json!({}));
    lab.does("local.apply", json!({"plan": plan["binding"]}));
    assert_ne!(fs::read(&script).unwrap(), FOLD_RUN);
    let back = |check: &dyn Fn(&dyn Fn() -> Confirmed) -> Confirmed| {
        let preview = lab.look("local.rollback_preview", json!({}));
        assert!(!preview["effects"].as_array().unwrap().is_empty());
        lab.shareable(&preview);
        let plan = json!({"plan": preview["binding"]});
        lab.fail("local.rollback", plan.clone(), "needs_local_confirmation");
        let (result, shown) = check(&|| lab.confirmed("local.rollback", plan.clone()));
        result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        assert_eq!(shown[0].binding, preview["binding"].as_str().unwrap());
    };
    back(&|call| grades::check("local.rollback script", call));
    assert_eq!(fs::read(&script).unwrap(), FOLD_RUN);
    back(&|call| grades::check("local.rollback remove", call));
    assert!(!script.exists() && !lab.home.join(".claude.json").exists());
    assert_eq!(lab.claude_md().as_bytes(), ORIGINAL);
    lab.sentinel_intact();
}

/// Copy-installed skills are written file by file, recorded at their approved copy, and a
/// later version goes through a round like any other (they used to be empty directories).
#[test]
fn a_copied_skill_is_written_whole_and_followed_by_the_rounds() {
    let lab = Lab::new();
    lab.with_code();
    lab.copies();
    let plan = lab.look("local.plan", json!({}));
    lab.does("local.apply", json!({"plan": plan["binding"]}));
    let dir = lab.home.join(".claude/skills/fold");
    assert!(fs::symlink_metadata(&dir).unwrap().is_dir());
    assert_eq!(fs::read(dir.join("SKILL.md")).unwrap(), FOLD_SKILL);
    assert_eq!(fs::read(dir.join("run.sh")).unwrap(), FOLD_RUN);
    let again = lab.ok("local.apply", json!({}));
    assert_eq!(
        (&again["writes"], &again["receipt"]),
        (&json!(0), &Value::Null)
    );

    let changed = [FOLD_SKILL, b"Then unfold.\n"].concat();
    lab.reviewed_edit("skills/fold/SKILL.md", &changed);
    lab.ok("sync.run", json!({}));
    for held in lab.ok("sync.held", json!({}))["held"].as_array().unwrap() {
        lab.does(
            "sync.decide",
            json!({"item": held["item"], "decision": "accept"}),
        );
    }
    assert_eq!(fs::read(dir.join("SKILL.md")).unwrap(), changed);
    lab.sentinel_intact();
}

#[test]
fn a_hand_edit_is_shown_with_what_each_choice_would_do() {
    let lab = Lab::new();
    lab.imported();
    applied(&lab);
    let file = lab.home.join(".claude/CLAUDE.md");
    let written = lab.claude_md();
    let edited = written.replace("<!-- continuo:end -->", "Ink last.\n<!-- continuo:end -->");
    let edited = edited.replace(
        "\n<!-- continuo:note claude-code-instructions -->\n# Paper rules",
        "\n<!-- continuo:note claude-code-instructions -->\n# Paper laws",
    );
    // Text outside the managed block is not part of the edit.
    let edited = format!("{edited}\nPrivate line outside.\n");
    fs::write(&file, &edited).unwrap();
    let params = |action: &str| json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": action});

    let mut plans = BTreeMap::new();
    for action in ["reclaim", "restore", "unmanage"] {
        let preview = lab.look("local.reclaim_preview", params(action));
        lab.shareable(&preview);
        let edit = diff(&preview["edit"]);
        assert!(edit.contains("\n-# Paper rules\n"), "{edit}");
        assert!(edit.contains("\n+# Paper laws\n"), "{edit}");
        assert!(edit.contains("\n+Ink last.\n"), "{edit}");
        assert!(!edit.contains("Private line"), "{edit}");
        assert_eq!(preview["other_targets"], json!([]));
        let native = &preview["native"][0];
        if action == "restore" {
            assert!(diff(native).contains("\n-# Paper laws\n"), "{native}");
        } else {
            assert_eq!(native["change"], "unchanged", "{native}");
        }
        if action == "reclaim" {
            assert_eq!(preview["source"][0]["path"], NOTE);
            let source = diff(&preview["source"][0]);
            assert!(source.contains("\n+# Paper laws\n"), "{source}");
        } else {
            assert_eq!(preview["source"], json!([]));
        }
        plans.insert(action, preview["binding"].as_str().unwrap().to_owned());
    }
    // One preview is never another choice.
    let with = |action: &str, plan: &str| {
        let mut p = params(action);
        p["plan"] = json!(plan);
        p
    };
    lab.refuses(
        "local.reclaim",
        with("unmanage", &plans["restore"]),
        "plan_changed",
    );
    // The person keeps typing: the earlier preview restores nothing.
    let more = edited.replace("Ink last.", "Ink first.");
    fs::write(&file, &more).unwrap();
    for action in ["reclaim", "restore", "unmanage"] {
        lab.refuses(
            "local.reclaim",
            with(action, &plans[action]),
            "plan_changed",
        );
    }
    assert_eq!(lab.claude_md(), more);
    let now = lab.look("local.reclaim_preview", params("restore"));
    let (result, shown) = grades::check("local.reclaim restore text", || {
        lab.confirmed(
            "local.reclaim",
            with("restore", now["binding"].as_str().unwrap()),
        )
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown[0].binding, now["binding"].as_str().unwrap());
    assert_eq!(
        lab.claude_md(),
        format!("{written}\nPrivate line outside.\n")
    );
    lab.sentinel_intact();
}

/// A connection sits in a file with account data: every diff names keys, no value.
#[test]
fn a_hand_edited_connection_shows_key_names_only() {
    let lab = Lab::new();
    lab.imported();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    lab.reviewed_files(&[
        ("mcp/press.toml", PRESS_MCP, false),
        (
            "sets/common.toml",
            format!("{set}mcp = [\"press\"]\n").as_bytes(),
            false,
        ),
    ]);
    let file = lab.home.join(".claude.json");
    fs::write(
        &file,
        b"{\"oauthAccount\": {\"email\": \"account-canary\"}}\n",
    )
    .unwrap();
    let plan = lab.ok("local.plan", json!({}));
    lab.does("local.apply", json!({"plan": plan["binding"]}));
    let mut native: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    native["mcpServers"]["press"]["command"] = json!("edited-canary");
    fs::write(&file, serde_json::to_vec_pretty(&native).unwrap()).unwrap();
    let mut params = json!({
        "target": "claude-code",
        "path": "~/.claude.json",
        "locator": "/mcpServers/press",
        "action": "restore",
    });
    for action in ["restore", "reclaim", "unmanage"] {
        params["action"] = json!(action);
        let preview = lab.look("local.reclaim_preview", params.clone());
        assert_eq!(
            diff(&preview["edit"]),
            "~ /mcpServers/press/command\n",
            "{action}"
        );
        match action {
            "restore" => assert_eq!(diff(&preview["native"][0]), "~ /mcpServers/press\n"),
            "reclaim" => {
                assert_eq!(preview["source"][0]["path"], "mcp/press.toml");
                assert_eq!(diff(&preview["source"][0]), "~ /command\n");
            }
            _ => assert_eq!(preview["source"], json!([])),
        }
        let text = preview.to_string();
        for canary in ["account-canary", "edited-canary", "press-server"] {
            assert!(!text.contains(canary), "{action}: {text}");
        }
    }
    lab.sentinel_intact();
}

/// The one page of a takeover shows each file's change, screened, and where the backup goes.
#[test]
fn a_takeover_preview_shows_every_change_and_no_credential() {
    let lab = Lab::new();
    three_agents(&lab);
    let agents = lab.home.join(".codex/AGENTS.md");
    let home = lab.home.canonicalize().unwrap();
    // A credential in a file stops the takeover, and is not repeated.
    let key = ["sk-", "proj-Ab12Cd34Ef56Gh78Ij90Kl12"].concat();
    fs::write(&agents, format!("{CODEX_ORIGINAL}\nkey {key}\n")).unwrap();
    let refused = lab.look("local.takeover_preview", json!({}));
    assert_eq!(refused["ready"], false);
    assert!(!refused.to_string().contains(&key));
    let text = format!(
        "{CODEX_ORIGINAL}\nsee {}/notes and /Users/someone/x\n",
        home.display()
    );
    fs::write(&agents, &text).unwrap();
    let long = "A long line of ordinary text that is not interesting.\n".repeat(3000);
    fs::write(
        lab.home.join(".hermes/SOUL.md"),
        format!("{SOUL_ORIGINAL}{long}"),
    )
    .unwrap();
    let preview = lab.look("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
    let root = PathBuf::from(preview["backup_root"].as_str().unwrap());
    assert!(
        root.ends_with(".config/continuo/state/takeover"),
        "{root:?}"
    );
    let resources = preview["resources"].as_array().unwrap();
    let of = |name: &str| {
        resources
            .iter()
            .find(|r| r["path"].as_str().unwrap().ends_with(name))
            .unwrap_or_else(|| panic!("{name}"))
    };
    let codex = diff(of(".codex/AGENTS.md"));
    assert!(codex.contains("+<!-- continuo:start -->"), "{codex}");
    assert!(codex.contains("[local path]"), "{codex}");
    assert!(codex.contains("~/notes"), "{codex}");
    lab.shareable(&preview);
    let all = preview.to_string();
    assert!(!all.contains("/Users/someone"));

    let batch = lab.take_over();
    assert!(root.join(&batch).is_dir());
}

/// The takeover part of the status stays after a revert, names the live batch, and the revert
/// runs only as previewed; `keep` leaves exactly the files listed as changed.
#[test]
fn a_takeover_revert_is_previewed_and_keeps_only_what_it_lists() {
    let lab = Lab::new();
    three_agents(&lab);
    let before = native(&lab);
    assert!(lab
        .look("local.status", json!({}))
        .get("takeover")
        .is_none());
    lab.fail(
        "local.takeover_revert_preview",
        json!({"batch": "nowhere"}),
        "not_found",
    );
    let batch = lab.take_over();
    let status = lab.takeover_status();
    assert_eq!(status["active"]["batch_id"], batch.as_str(), "{status}");
    assert_eq!(status["active"]["layout"], "default", "{status}");
    assert_eq!(
        status["active"]["targets"],
        json!(["claude-code", "codex", "hermes"])
    );
    assert!(Path::new(status["active"]["backup_path"].as_str().unwrap()).is_file());
    assert_eq!(status["revert_incomplete"], Value::Null);

    // The takeover is one row, and points at its own way back.
    let listed = lab.look("local.receipts", json!({}));
    let row = &listed["receipts"][0];
    assert_eq!(
        (&row["kind"], &row["batch"]),
        (&json!("takeover"), &json!(batch))
    );
    assert_eq!(row["latest"], false, "{row}");

    let ask = json!({"batch": batch});
    let clean = lab.look("local.takeover_revert_preview", ask.clone());
    assert_eq!(clean["ready"], true, "{clean}");
    assert_eq!(clean["external_conflicts"], json!([]));
    assert_eq!(clean["already_restored"], json!([]));

    // Changed after the preview: the plan is refused before anything is asked.
    let soul = lab.home.join(".hermes/SOUL.md");
    fs::write(&soul, "Rewritten by hand.\n").unwrap();
    let e = lab.refuses(
        "local.takeover_revert",
        json!({"batch": batch, "plan": clean["plan"]}),
        "external_change",
    );
    assert_eq!(e.details.unwrap()["paths"].as_array().unwrap().len(), 1);
    // One file was put back by hand already.
    fs::write(lab.home.join(".codex/AGENTS.md"), CODEX_ORIGINAL).unwrap();
    let blocked = lab.look("local.takeover_revert_preview", ask);
    assert_eq!(blocked["ready"], false);
    assert_eq!(blocked["binding"], Value::Null);
    let conflicts = blocked["external_conflicts"].clone();
    assert!(conflicts[0].as_str().unwrap().ends_with(".hermes/SOUL.md"));
    assert_eq!(conflicts.as_array().unwrap().len(), 1, "{blocked}");
    let restored = blocked["already_restored"].as_array().unwrap();
    assert_eq!(restored.len(), 1, "{blocked}");
    assert!(restored[0].as_str().unwrap().ends_with(".codex/AGENTS.md"));

    let keeping = |keep: Value| json!({"batch": batch, "keep": keep});
    for keep in [
        json!(["~/.claude/CLAUDE.md"]),
        json!(["~/.hermes/SOUL.md", "~/.codex/AGENTS.md"]),
        json!(["~/.hermes/SOUL.md", "~/.hermes"]),
    ] {
        lab.fail(
            "local.takeover_revert_preview",
            keeping(keep.clone()),
            "invalid_params",
        );
        lab.refuses("local.takeover_revert", keeping(keep), "invalid_params");
    }
    let kept = lab.look(
        "local.takeover_revert_preview",
        keeping(json!(["~/.hermes/SOUL.md"])),
    );
    assert_eq!(kept["ready"], true, "{kept}");
    assert_eq!(kept["kept"], conflicts, "{kept}");
    // The plan of one `keep` is not the plan of another, nor of the clean revert.
    let mut stale = keeping(json!(["~/.hermes/SOUL.md"]));
    stale["plan"] = clean["plan"].clone();
    lab.refuses("local.takeover_revert", stale.clone(), "plan_changed");
    let mut run = stale;
    run["plan"] = kept["plan"].clone();
    // Always the owner, on this machine.
    lab.fail(
        "local.takeover_revert",
        run.clone(),
        "needs_local_confirmation",
    );
    let (result, shown) = grades::check("local.takeover_revert keep", || {
        lab.confirmed("local.takeover_revert", run)
    });
    let report = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown[0].binding, kept["plan"].as_str().unwrap());
    assert!(shown[0]
        .summary
        .iter()
        .any(|l| l.contains(".hermes/SOUL.md")));
    assert_eq!(report["kept_paths"], conflicts);
    assert_eq!(
        native(&lab),
        [
            before[0].clone(),
            before[1].clone(),
            "Rewritten by hand.\n".into()
        ]
    );
    let status = lab.takeover_status();
    assert_eq!(status["active"], Value::Null, "{status}");
    assert_eq!(status["revert_incomplete"], Value::Null, "{status}");
    assert_eq!(status["alerts"], json!([]));
    assert_eq!(lab.look("local.receipts", json!({}))["receipts"], json!([]));
    // What was given back is not "unmanaged": it can be written again.
    let plan = lab.ok("local.plan", json!({"target": "hermes"}));
    assert_eq!(plan["files"][0]["change"], "modify", "{plan}");
    let again = lab.look("local.takeover_preview", json!({}));
    assert_eq!(again["ready"], true, "{}", again["blockers"]);
    lab.sentinel_intact();
}

/// A file that got a hard link since is named before anybody confirms. Left as it is, it stays
/// through the rounds that follow, and the machine can be taken over again.
#[test]
fn a_takeover_revert_goes_on_without_a_file_that_cannot_be_written() {
    let lab = Lab::new();
    three_agents(&lab);
    let before = native(&lab);
    let batch = lab.take_over();
    let taken = native(&lab);
    let (soul, other) = (lab.home.join(".hermes/SOUL.md"), lab.home.join("other"));
    fs::hard_link(&soul, &other).unwrap();

    let blocked = lab.look("local.takeover_revert_preview", json!({"batch": batch}));
    assert_eq!(blocked["ready"], false, "{blocked}");
    let row = &blocked["unwritable"][0];
    assert_eq!(blocked["external_conflicts"], json!([row["path"]]));
    assert!(row["path"].as_str().unwrap().ends_with(".hermes/SOUL.md"));
    assert!(row["reason"].as_str().unwrap().contains("硬链接"), "{row}");
    let e = lab.refuses("local.takeover_revert", json!({"batch": batch}), "blocked");
    assert!(e.message.contains("SOUL.md：这个文件在别处还有一个硬链接"));
    let details = e.details.unwrap();
    assert_eq!(details["unwritable"], blocked["unwritable"], "{details}");
    let status = lab.takeover_status();
    assert_eq!(status["revert_incomplete"], Value::Null, "{status}");

    let keep = json!({"batch": batch, "keep": ["~/.hermes/SOUL.md"]});
    let report = lab.confirmed("local.takeover_revert", keep).0.unwrap();
    assert_eq!(report["kept_paths"], blocked["external_conflicts"]);
    let kept = [before[0].clone(), before[1].clone(), taken[2].clone()];
    assert_eq!(native(&lab), kept);
    let status = lab.takeover_status();
    assert_eq!(status["revert_incomplete"], Value::Null, "{status}");
    lab.ok("sync.run", json!({}));
    assert_eq!(native(&lab), kept);

    fs::remove_file(&other).unwrap();
    lab.ok("sync.run", json!({}));
    assert_eq!(native(&lab), kept);
    let again = lab.look("local.takeover_preview", json!({}));
    assert_eq!(again["ready"], true, "{}", again["blockers"]);
    lab.take_over();
    assert_eq!(native(&lab), taken);
    lab.sentinel_intact();
}

/// Syncing after a takeover moves managed files on and installs new ones. Giving the batch back
/// undoes those writes too, as long as nobody else touched the files in between.
#[test]
fn what_continuo_wrote_since_a_takeover_is_no_external_edit() {
    let lab = Lab::new();
    three_agents(&lab);
    let before = native(&lab);
    assert!(!lab.home.join(".claude/skills").exists());
    let batch = lab.take_over();
    lab.note("Fold along the grain.\n");
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", FOLD_SKILL, false),
        (
            "sets/common.toml",
            format!("{set}skills = [\"fold\"]\n").as_bytes(),
            false,
        ),
    ]);
    let synced = lab.ok("sync.run", json!({}));
    for held in lab.ok("sync.held", json!({}))["held"].as_array().unwrap() {
        lab.does(
            "sync.decide",
            json!({"item": held["item"], "decision": "accept"}),
        );
    }
    assert!(
        lab.claude_md().contains("Fold along the grain."),
        "{synced}"
    );
    let link = lab.home.join(".claude/skills/fold");
    assert!(fs::symlink_metadata(&link).is_ok(), "{synced}");

    let preview = lab.look("local.takeover_revert_preview", json!({"batch": batch}));
    assert_eq!(preview["external_conflicts"], json!([]), "{preview}");
    // Text the person adds to one of them is theirs, also after a later write of ours.
    let claude = lab.home.join(".claude/CLAUDE.md");
    let synced = lab.claude_md();
    fs::write(&claude, format!("{synced}\nMine.\n")).unwrap();
    lab.note("Then unfold.\n");
    lab.ok("sync.run", json!({}));
    assert!(lab.claude_md().contains("Then unfold."));
    let edited = lab.look("local.takeover_revert_preview", json!({"batch": batch}));
    let conflicts = edited["external_conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1, "{edited}");
    assert!(conflicts[0]
        .as_str()
        .unwrap()
        .ends_with(".claude/CLAUDE.md"));
    fs::write(&claude, &synced).unwrap();

    // Not what our last write left: still the person's decision.
    let again = lab.look("local.takeover_revert_preview", json!({"batch": batch}));
    assert_eq!(again["ready"], false, "{again}");
    // Somebody put a link of their own in place of one Continuo installed since.
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&claude, &link).unwrap();
    let mut ask = json!({"batch": batch, "restore": ["~/.claude/CLAUDE.md"]});
    let open = lab.look("local.takeover_revert_preview", ask.clone());
    assert_eq!(open["ready"], false, "{open}");
    let changed = open["external_conflicts"].as_array().unwrap();
    assert!(changed
        .iter()
        .any(|p| p.as_str().unwrap().ends_with("/skills/fold")));
    assert_eq!(open["restorable"], open["external_conflicts"], "{open}");
    let e = lab.refuses("local.takeover_revert", ask.clone(), "external_change");
    let left = e.details.unwrap()["paths"].clone();
    assert_eq!(left.as_array().unwrap().len(), changed.len() - 1, "{left}");
    // Both back as they were: the file with its earlier text, the link gone.
    ask["restore"] = json!(changed);
    let ready = lab.look("local.takeover_revert_preview", ask.clone());
    assert_eq!(ready["ready"], true, "{ready}");
    ask["plan"] = ready["plan"].clone();
    lab.fail(
        "local.takeover_revert",
        ask.clone(),
        "needs_local_confirmation",
    );
    let (result, shown) = grades::check("local.takeover_revert restore", || {
        lab.confirmed("local.takeover_revert", ask)
    });
    let report = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let said = shown[0].summary.join("\n");
    let home = lab.home.canonicalize().unwrap();
    for path in changed {
        let path = Path::new(path.as_str().unwrap());
        let path = path.strip_prefix(&home).unwrap().display().to_string();
        assert!(said.contains(&format!("~/{path}")), "{said}");
    }
    assert_eq!(report["replaced"].as_array().unwrap().len(), changed.len());
    assert_eq!(native(&lab), before);
    assert!(fs::symlink_metadata(&link).is_err());
    lab.sentinel_intact();
}

/// A machine an earlier release left as "退回未完成" finishes through the service.
#[test]
fn an_unfinished_revert_from_an_earlier_release_is_retried_through_the_service() {
    let lab = Lab::new();
    three_agents(&lab);
    let before = native(&lab);
    let batch = lab.take_over();
    let taken = native(&lab);
    let claude = lab.home.join(".claude/CLAUDE.md");
    let mut state = lab.takeover_state();
    state.revert_incomplete = Some(RevertIncomplete {
        batch_id: batch.clone(),
        label: "退回未完成".into(),
        reason: "external modification detected on managed files before revert".into(),
        paths: vec![claude.canonicalize().unwrap()],
        recorded_at: 1_800_000_000,
    });
    state.background_paused = true;
    for b in &mut state.batches {
        b.status = BatchStatus::RevertIncomplete;
    }
    lab.set_takeover_state(&state);
    fs::write(&claude, "Rewritten by hand.\n").unwrap();

    let status = lab.takeover_status();
    let mark = &status["revert_incomplete"];
    assert_eq!(mark["batch_id"], batch.as_str(), "{status}");
    assert_eq!(mark["recorded_at"], 1_800_000_000, "{status}");
    assert_eq!(mark["paths"].as_array().unwrap().len(), 1);
    assert!(mark["reason"].is_string());
    let overview = || lab.ok("sync.status", json!({}))["interrupted"].clone();
    assert_eq!(
        overview(),
        json!({"method": "local.takeover_revert", "changed": 1})
    );
    let preview = lab.look("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], false);
    // Still refused while the file is neither, and nothing moves.
    lab.refuses(
        "local.takeover_revert",
        json!({"batch": batch}),
        "external_change",
    );
    // Put back as the takeover left it: the retry finishes.
    fs::write(&claude, &taken[0]).unwrap();
    let preview = lab.look("local.takeover_revert_preview", json!({"batch": batch}));
    assert_eq!(preview["ready"], true, "{preview}");
    lab.does(
        "local.takeover_revert",
        json!({"batch": batch, "plan": preview["plan"]}),
    );
    assert_eq!(native(&lab), before);
    assert_eq!(overview(), Value::Null);
    let status = lab.takeover_status();
    assert_eq!(status["revert_incomplete"], Value::Null, "{status}");
    assert_eq!(status["active"], Value::Null, "{status}");
    let again = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(again["ready"], true, "{}", again["blockers"]);
    lab.sentinel_intact();
}

/// Looking at the status never records a write-back; a sync records it once and lifts it when
/// the earlier tool's mark is gone.
#[test]
fn write_back_is_recorded_by_a_sync_only_and_once() {
    use continuo_core::v2::takeover::{MY_HUB_END, MY_HUB_START};
    let lab = Lab::new();
    three_agents(&lab);
    lab.take_over();
    lab.ok("sync.run", json!({}));
    let clean = fs::read(lab.state_file()).unwrap();
    let agents = lab.home.join(".codex/AGENTS.md");
    let text = fs::read_to_string(&agents).unwrap();
    fs::write(
        &agents,
        format!("{text}\n{MY_HUB_START}\nold\n{MY_HUB_END}\n"),
    )
    .unwrap();
    for _ in 0..3 {
        let seen = lab.takeover_status();
        assert_eq!(seen["alerts"].as_array().unwrap().len(), 2, "{seen}");
        assert_eq!(seen["paused_targets"], json!(["codex"]), "{seen}");
    }
    assert_eq!(fs::read(lab.state_file()).unwrap(), clean);

    let first = lab.ok("sync.run", json!({}))["takeover"].clone();
    assert_eq!(first["alerts"].as_array().unwrap().len(), 2, "{first}");
    let recorded = fs::read(lab.state_file()).unwrap();
    assert_ne!(recorded, clean);
    let second = lab.ok("sync.run", json!({}))["takeover"].clone();
    assert_eq!(second, first);
    assert_eq!(fs::read(lab.state_file()).unwrap(), recorded);

    fs::write(&agents, &text).unwrap();
    let seen = lab.takeover_status();
    assert_eq!(seen["alerts"], json!([]), "{seen}");
    assert_eq!(seen["paused_targets"], json!([]), "{seen}");
    let synced = lab.ok("sync.run", json!({}))["takeover"].clone();
    assert_eq!(synced["paused_targets"], json!([]), "{synced}");
    let state = lab.takeover_state();
    assert!(state.writeback_alerts.is_empty() && state.paused_targets.is_empty());
    assert_eq!(lab.ok("sync.status", json!({}))["paused"], Value::Null);
    lab.sentinel_intact();
}

/// The previews carry native content, so a client that may only read the library gets none.
#[test]
fn a_client_with_library_access_only_sees_none_of_the_previews() {
    let lab = Lab::new();
    lab.imported();
    applied(&lab);
    for (method, params) in [
        ("local.receipts", json!({})),
        ("local.rollback_preview", json!({})),
        (
            "local.reclaim_preview",
            json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": "restore"}),
        ),
        ("local.takeover_revert_preview", json!({"batch": "x"})),
    ] {
        let e = lab
            .service
            .call(&Caller::mcp(Policy::READ_ONLY), method, params)
            .unwrap_err();
        assert_eq!(e.code, "permission_denied", "{method}: {e}");
        assert!(
            !Service::available(&Caller::mcp(Policy::READ_ONLY))
                .iter()
                .any(|o| o.method == method),
            "{method}"
        );
    }
}

/// Changing how a layout installs skills swaps a link and a directory in one apply, both ways,
/// and each apply can be taken back to exactly what was there.
#[test]
fn an_apply_swaps_a_linked_skill_and_a_copy_both_ways() {
    use std::os::unix::fs::PermissionsExt;
    let lab = Lab::new();
    lab.with_code();
    let edge = lab.home.join(".claude/skills/fold");
    let apply = |back: bool| {
        let plan = lab.look("local.plan", json!({}));
        lab.shareable(&plan);
        let kinds: Vec<&str> = plan["effects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect();
        assert!(!kinds.contains(&"unknown"), "{plan}");
        let (done, shown) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
        done.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
        assert!(shown[0].assurance == Assurance::Owner, "{shown:?}");
        if back {
            let again = lab.ok("local.apply", json!({}));
            assert_eq!(again["writes"], 0, "{again}");
        }
        plan
    };
    let installed = || {
        let mut all = tree(&lab.home.join(".claude"));
        // Permissions, bytes and link targets; not when they were written.
        all.values_mut().for_each(|n| (n.1, n.2) = (0, 0));
        all
    };
    let is_link = || fs::symlink_metadata(&edge).unwrap().is_symlink();
    let roll = || {
        let preview = lab.look("local.rollback_preview", json!({}));
        lab.shareable(&preview);
        lab.does("local.rollback", json!({"plan": preview["binding"]}));
    };
    apply(true);
    assert!(is_link());
    let linked = installed();

    lab.copies();
    let plan = apply(true);
    let row = |name: &str| {
        let files = plan["files"].as_array().unwrap();
        files
            .iter()
            .find(|f| f["path"].as_str().unwrap().ends_with(name))
            .unwrap_or_else(|| panic!("{name}: {plan}"))
            .clone()
    };
    assert_eq!(row("skills/fold")["change"], "modify");
    assert_eq!(row("fold/run.sh")["change"], "create");
    let copied = installed();
    let mode = |p: &Path| fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&edge), 0o700);
    assert_eq!(fs::read(edge.join("run.sh")).unwrap(), FOLD_RUN);
    roll();
    assert_eq!(installed(), linked);
    apply(true);
    assert_eq!(installed(), copied);

    // Back to a link: everything in the copy has to be what Continuo wrote.
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let layout = layout.replace("install = \"copy\"\n", "");
    lab.reviewed_edit("layouts/default.toml", layout.as_bytes());
    let mine = edge.join("mine.txt");
    fs::write(&mine, "mine").unwrap();
    let error = lab.fail("local.plan", json!({}), "external_change");
    let named = error.details.unwrap()["paths"].to_string();
    assert!(named.contains("skills/fold/mine.txt"), "{named}");
    assert_eq!(fs::read(&mine).unwrap(), b"mine");
    fs::remove_file(&mine).unwrap();
    // So do its permissions.
    fs::set_permissions(&edge, fs::Permissions::from_mode(0o755)).unwrap();
    let error = lab.fail("local.plan", json!({}), "external_change");
    let named = error.details.unwrap()["paths"].to_string();
    assert!(named.contains("skills/fold"), "{named}");
    fs::set_permissions(&edge, fs::Permissions::from_mode(0o700)).unwrap();
    let plan = apply(true);
    assert!(plan["effects"].to_string().contains("换掉整个目录"));
    assert!(is_link());
    assert_eq!(installed(), linked);
    roll();
    assert_eq!(installed(), copied);
    lab.sentinel_intact();
}

/// Three standing notes make one block, and the person changed the second in the native file.
fn three_notes(lab: &Lab) -> (String, String) {
    lab.imported();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let one = "\"claude-code-instructions\"";
    assert!(set.contains(one), "{set}");
    let set = set.replace(one, &format!("{one}, \"second\", \"third\""));
    lab.reviewed_files(&[
        ("notes/second.md", b"Second line.\n", false),
        ("notes/third.md", b"Third line.\n", false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    applied(lab);
    let written = lab.claude_md();
    let edited = written.replace("Second line.", "My line.");
    assert_ne!(edited, written);
    fs::write(lab.home.join(".claude/CLAUDE.md"), &edited).unwrap();
    (written, edited)
}

/// The parameters of `local.reclaim` and its preview for that block.
fn block(action: &str, plan: Option<&Value>) -> Value {
    let mut params =
        json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": action});
    if let Some(plan) = plan {
        params["plan"] = plan.clone();
    }
    params
}

impl Lab {
    /// The one managed block of the one target, as `local.status` lists it.
    fn row(&self) -> Value {
        let status = self.look("local.status", json!({}));
        let regions = status["targets"][0]["regions"].as_array().unwrap();
        assert_eq!(regions.len(), 1, "{status}");
        regions[0].clone()
    }

    /// The preview without an action: what the person changed, and nothing to run.
    fn only_the_edit(&self) {
        let mut params = block("", None);
        params.as_object_mut().unwrap().remove("action");
        let preview = self.look("local.reclaim_preview", params.clone());
        assert_eq!(preview.as_object().unwrap().len(), 1, "{preview}");
        let edit = diff(&preview["edit"]);
        assert!(edit.contains("\n-Second line.\n"), "{edit}");
        assert!(edit.contains("\n+My line.\n"), "{edit}");
        self.shareable(&preview);
        self.refuses("local.reclaim", params, "invalid_params");
    }
}

/// The library and this machine both changed the block, and nothing says which note the
/// person's words belong to: they are shown, and the block can be restored, never claimed.
#[test]
fn an_edit_among_several_notes_is_shown_and_restored_but_never_claimed() {
    let lab = Lab::new();
    let (written, edited) = three_notes(&lab);
    lab.reviewed_edit("notes/third.md", b"Third line, new.\n");
    let row = lab.row();
    assert_eq!(row["status"], "conflict", "{row}");
    assert_eq!(row["candidates"].as_array().unwrap().len(), 3, "{row}");
    assert_eq!(row["actions"], json!(["restore", "unmanage"]), "{row}");
    lab.only_the_edit();
    for method in ["local.reclaim_preview", "local.reclaim"] {
        lab.refuses(method, block("reclaim", None), "blocked");
    }

    let preview = lab.look("local.reclaim_preview", block("restore", None));
    let native = diff(&preview["native"][0]);
    for line in ["-My line.", "+Second line.", "+Third line, new."] {
        assert!(native.contains(&format!("\n{line}\n")), "{line}: {native}");
    }
    assert_eq!(preview["source"], json!([]));
    lab.fail(
        "local.reclaim",
        block("restore", None),
        "needs_local_confirmation",
    );
    assert_eq!(lab.claude_md(), edited);
    let (result, shown) = grades::check("local.reclaim restore text", || {
        lab.confirmed("local.reclaim", block("restore", Some(&preview["binding"])))
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown[0].binding, preview["binding"].as_str().unwrap());
    let now = written.replace("Third line.", "Third line, new.");
    assert_eq!(lab.claude_md(), now);
    assert_eq!(lab.row()["status"], "clean");
    lab.ok("sync.run", json!({}));
    assert_eq!(lab.ok("sync.held", json!({}))["held"], json!([]));
    assert_eq!(lab.claude_md(), now);
}

/// After a sync the library's change waits because of the hand edit, and it cannot be decided
/// while the edit is there. What comes back is the text this machine approved; the change
/// follows the ordinary rules afterwards.
#[test]
fn a_waiting_entry_gets_its_approved_text_back_before_it_is_decided() {
    let lab = Lab::new();
    let (written, edited) = three_notes(&lab);
    lab.reviewed_files(&[
        ("notes/second.md", b"Second line, new.\n", false),
        ("notes/third.md", b"Run !`make check` first.\n", false),
    ]);
    lab.ok("sync.run", json!({}));
    let items = |lab: &Lab| -> Vec<String> {
        let held = lab.ok("sync.held", json!({}));
        let held = held["held"].as_array().unwrap().iter();
        held.map(|h| h["item"].as_str().unwrap().to_owned())
            .collect()
    };
    let (second, third) = ("claude-code:always:second", "claude-code:always:third");
    assert_eq!(items(&lab), [second, third]);
    let accept = json!({"item": third, "decision": "accept"});
    lab.refuses("sync.decide", accept.clone(), "external_change");
    assert_eq!(lab.row()["actions"], json!(["restore"]));
    lab.only_the_edit();
    for action in ["reclaim", "unmanage"] {
        let e = lab.refuses("local.reclaim", block(action, None), "blocked");
        assert_eq!(e.details.unwrap()["items"], json!([second, third]));
    }

    let preview = lab.look("local.reclaim_preview", block("restore", None));
    let native = diff(&preview["native"][0]);
    assert!(native.contains("\n+Second line.\n"), "{native}");
    assert!(
        !native.contains("new.") && !native.contains("make"),
        "{native}"
    );
    assert_eq!(lab.claude_md(), edited);
    let (result, _) = grades::check("local.reclaim restore text", || {
        lab.confirmed("local.reclaim", block("restore", Some(&preview["binding"])))
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(lab.claude_md(), written);

    // The plain text arrives by itself, the command still has to be accepted.
    lab.ok("sync.run", json!({}));
    let synced = written.replace("Second line.", "Second line, new.");
    assert_eq!(lab.claude_md(), synced);
    assert_eq!(items(&lab), [third]);
    let (result, shown) = lab.confirmed("sync.decide", accept);
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown.len(), 1);
    assert!(lab.claude_md().contains("Run !`make check` first."));
    assert_eq!(items(&lab), [""; 0]);
}

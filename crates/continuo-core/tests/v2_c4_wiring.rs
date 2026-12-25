//! C4 wiring (D1): `local.apply` records its landing in the effective ledger, `sync.run` runs a
//! C4 round on what it published, frozen entries are listed by `sync.held` and decided by
//! `sync.decide` (always on this machine), `local.rollback` sends a C4 round's receipt to
//! `sync.undo_apply`, and `secret.grant` reads this machine's trusted programs. C5's three
//! takeover operations go through the same pipeline (always confirmed on this machine).
//!
//! Every test uses a temporary HOME with a fictional Claude Code configuration and a 0.7
//! sentinel that must stay untouched.
#![cfg(unix)]

mod grades;
mod local_ops;
mod retire;
mod stored;
mod version_probe;
use continuo_core::{
    v2::{
        contract::{
            Assurance, Caller, ConfirmationRequest, Decision, EffectKind, LegacyDirs,
            LocalConfirmer, Policy,
        },
        service::{Service, ServiceEnv},
    },
    Error,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};
use tempfile::TempDir;

const ORIGINAL: &[u8] = b"# Paper rules\n\nWrite the test first.\n";
const NOTE: &str = "notes/claude-code-instructions.md";

/// Approves and keeps what it was shown.
#[derive(Default)]
struct Approve(Mutex<Vec<ConfirmationRequest>>);

impl LocalConfirmer for Approve {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.0.lock().unwrap().push(request.clone());
        continuo_core::v2::contract::owner::testing::approve(request)
    }
}

struct Lab {
    _tmp: TempDir,
    home: PathBuf,
    service: Service,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_ASKPASS", "/usr/bin/true")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.autocrlf=false",
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.invalid",
        ])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        // Deliberately not canonical: on macOS the temporary directory is reached through
        // the `/var` → `/private/var` link, so HOME goes through a symbolic link here and
        // everything that records or compares native paths must agree on one form.
        let home = tmp.path().join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        // What npm leaves: the version without starting a program.
        let package = home.join(".local/lib/node_modules/@anthropic-ai/claude-code");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        )
        .unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), ORIGINAL).unwrap();
        fs::create_dir_all(home.join(".continuo")).unwrap();
        fs::write(home.join(".continuo/sentinel.txt"), b"0.7 data\n").unwrap();
        let env = ServiceEnv::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        Self {
            _tmp: tmp,
            home,
            service: Service::new(env),
        }
    }

    fn batch(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.service
            .call(&Caller::cli_batch(Policy::FULL), method, params)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.batch(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
    }

    fn fail(&self, method: &str, params: Value, code: &str) -> Error {
        let e = self.batch(method, params).unwrap_err();
        assert_eq!(e.code, code, "{method}: {e} {:?}", e.details);
        e
    }

    /// A confirming local caller; returns the result and what it was asked to confirm.
    fn confirmed(
        &self,
        method: &str,
        params: Value,
    ) -> (Result<Value, Error>, Vec<ConfirmationRequest>) {
        grades::nobody_else(|caller| self.service.call(caller, method, params.clone()));
        let approve = std::sync::Arc::new(Approve::default());
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Shared(approve.clone())));
        let result = self.service.call(&caller, method, params);
        let shown = approve.0.lock().unwrap().clone();
        (result, shown)
    }

    fn imported(&self) {
        self.ok(
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk"}),
        );
        let preview = self.ok(
            "import.preview",
            json!({"agent": "claude-code", "root": "~/.claude"}),
        );
        self.ok(
            "import.commit",
            json!({"agent": "claude-code", "root": "~/.claude", "preview": preview["digest"]}),
        );
    }

    fn claude_md(&self) -> String {
        fs::read_to_string(self.home.join(".claude/CLAUDE.md")).unwrap()
    }

    fn config(&self) -> PathBuf {
        self.home.join(".config/continuo")
    }

    fn library(&self) -> PathBuf {
        self.home.join("library")
    }

    fn ledger(&self) -> Value {
        let paths = self.service.env().paths();
        let loaded = continuo_core::v2::effective::Ledger::load(
            paths,
            &continuo_core::v2::writer::Writer::new(paths),
        )
        .unwrap();
        serde_json::to_value(loaded.ledger).unwrap()
    }

    /// A library change that arrived reviewed (as a later sync would land it): committed in the
    /// worktree, then staging `main` moved to it.
    fn reviewed_edit(&self, path: &str, bytes: &[u8]) -> String {
        let library = self.library();
        fs::write(library.join(path), bytes).unwrap();
        git(&library, &["add", "--", path]);
        git(&library, &["commit", "--quiet", "-m", "edit: reviewed"]);
        let head = git(&library, &["rev-parse", "HEAD"]);
        git(
            &self.config().join("staging"),
            &["update-ref", "refs/heads/main", &head],
        );
        head
    }

    /// Several reviewed files in one commit (`true` marks an executable).
    fn reviewed_files(&self, files: &[(&str, &[u8], bool)]) -> String {
        use std::os::unix::fs::PermissionsExt;
        let library = self.library();
        for (path, bytes, executable) in files {
            let file = library.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, bytes).unwrap();
            let mode = if *executable { 0o755 } else { 0o644 };
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            git(&library, &["add", "--", path]);
        }
        git(&library, &["commit", "--quiet", "-m", "edit: reviewed"]);
        let head = git(&library, &["rev-parse", "HEAD"]);
        git(
            &self.config().join("staging"),
            &["update-ref", "refs/heads/main", &head],
        );
        head
    }

    fn sentinel_intact(&self) {
        assert_eq!(
            fs::read(self.home.join(".continuo/sentinel.txt")).unwrap(),
            b"0.7 data\n"
        );
    }
}

struct Shared(std::sync::Arc<Approve>);

impl LocalConfirmer for Shared {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        self.0.confirm(request)
    }
}

/// Plan and apply; the first apply of a landing is confirmed.
fn applied(lab: &Lab) -> Value {
    let plan = lab.ok("local.plan", json!({}));
    let (done, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    done.unwrap_or_else(|e| panic!("{e} {:?}", e.details))
}

#[test]
fn apply_records_its_landing_and_rollback_reverts_it_with_the_files() {
    let lab = Lab::new();
    lab.imported();
    // Import approved the landing's identity only: no entry has an approved version yet.
    let ledger = lab.ledger();
    let landing = &ledger["landings"]["claude-code"];
    assert!(landing.is_object(), "{ledger}");
    assert!(
        landing["commits"].as_object().is_none_or(|c| c.is_empty()),
        "{ledger}"
    );

    let first = applied(&lab);
    assert_eq!(first["writes"], 1, "{first}");
    let written = lab.claude_md();
    assert!(written.contains("<!-- continuo:start -->"), "{written}");
    // Same transaction: the ledger now holds the applied commit for every entry it rendered.
    let ledger = lab.ledger();
    let head = git(&lab.config().join("staging"), &["rev-parse", "main"]);
    assert_eq!(ledger["applied"], head.as_str(), "{ledger}");
    let commits = ledger["landings"]["claude-code"]["commits"]
        .as_object()
        .unwrap();
    assert!(!commits.is_empty(), "{ledger}");
    assert!(commits.values().all(|c| c == head.as_str()), "{ledger}");
    // Applying again writes nothing, not even the ledger.
    let again = applied(&lab);
    assert_eq!(again["writes"], 0, "{again}");
    assert_eq!(again["receipt"], Value::Null, "{again}");

    // Nothing is frozen on a machine that only applied what it reviewed.
    let held = lab.ok("sync.held", json!({}));
    assert_eq!(held["held"], json!([]), "{held}");
    assert_eq!(held["pins"], json!([]), "{held}");

    // A sync round with nothing new leaves the ledger alone ...
    let synced = lab.ok("sync.run", json!({}));
    assert_eq!(synced["apply"]["applied"], json!([]), "{synced}");
    assert_eq!(synced["apply"]["held"], json!([]), "{synced}");
    // ... so the rollback reverts the native file and the ledger together; the count is
    // native files. The landing is as if never applied, which nobody decides alone.
    lab.fail("local.rollback", json!({}), "needs_local_confirmation");
    let (rolled, asked) = lab.confirmed("local.rollback", json!({}));
    let rolled = rolled.unwrap();
    assert_eq!(asked[0].effects.0[0].kind, EffectKind::LayoutChange);
    assert_eq!(rolled["writes"], 1, "{rolled}");
    assert!(
        rolled["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| !f["path"].as_str().unwrap().ends_with("effective.json")),
        "{rolled}"
    );
    assert_eq!(lab.claude_md().as_bytes(), ORIGINAL);
    let ledger = lab.ledger();
    assert!(
        ledger["landings"]["claude-code"]["commits"]
            .as_object()
            .is_none_or(|c| c.is_empty()),
        "{ledger}"
    );
    lab.sentinel_intact();
}

#[test]
fn a_held_dynamic_command_waits_for_sync_decide_and_rollback_undoes_the_round() {
    let lab = Lab::new();
    lab.imported();
    applied(&lab);
    let before = lab.claude_md();

    // A reviewed change adds a dynamic command; the round sync.run runs freezes it.
    let mut text = fs::read(lab.library().join(NOTE)).unwrap();
    text.extend_from_slice(b"Run !`make check` first.\n");
    let head = lab.reviewed_edit(NOTE, &text);
    let synced = lab.ok("sync.run", json!({}));
    let round = &synced["apply"];
    assert_eq!(round["commit"], head.as_str(), "{synced}");
    let held = round["held"].as_array().unwrap();
    assert_eq!(held.len(), 1, "{synced}");
    assert_eq!(held[0]["effects"][0]["kind"], "dynamic_command", "{synced}");
    assert_eq!(
        lab.claude_md(),
        before,
        "nothing frozen reaches the native file"
    );

    let listed = lab.ok("sync.held", json!({}));
    let item = listed["held"][0]["item"].as_str().unwrap().to_owned();
    assert_eq!(
        item, "claude-code:always:claude-code-instructions",
        "{listed}"
    );
    // local.apply would bypass the freeze: it points at sync.held / sync.decide instead.
    let e = lab.fail("local.apply", json!({}), "blocked");
    assert!(e.details.as_ref().unwrap()["next"]
        .as_str()
        .unwrap()
        .contains("sync.decide"));

    // Accepting is always local: batch and MCP-like callers are refused before the handler.
    lab.fail(
        "sync.decide",
        json!({"item": item, "decision": "accept"}),
        "needs_local_confirmation",
    );
    let (result, shown) = lab.confirmed(
        "sync.decide",
        json!({"item": "claude-code:nowhere:x", "decision": "accept"}),
    );
    assert_eq!(result.unwrap_err().code, "invalid_params");
    assert!(shown.is_empty());
    let (result, shown) = grades::check("sync.decide accept script", || {
        lab.confirmed("sync.decide", json!({"item": item, "decision": "accept"}))
    });
    let accepted = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].method, "sync.decide");
    assert!(shown[0]
        .effects
        .0
        .iter()
        .any(|e| serde_json::to_value(e.kind).unwrap() == "dynamic_command"));
    let record = accepted["record"].as_str().unwrap().to_owned();
    assert!(lab.claude_md().contains("Run !`make check` first."));
    let listed = lab.ok("sync.held", json!({}));
    assert_eq!(listed["held"], json!([]), "{listed}");
    assert_eq!(listed["records"][0]["id"], record.as_str(), "{listed}");

    // A repository revert always requires an interactive local confirmation.
    lab.fail(
        "sync.undo_apply",
        json!({"record": record, "revert_repository": true}),
        "needs_local_confirmation",
    );
    // local.rollback finds the round's receipt and undoes it through C4 (the record is live).
    // The command only goes, so nothing is asked about the text.
    let (result, _) = grades::check("sync.undo_apply text", || {
        lab.confirmed("local.rollback", json!({}))
    });
    let undone = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(undone["method"], "sync.undo_apply", "{undone}");
    assert_eq!(lab.claude_md(), before);
    let listed = lab.ok("sync.held", json!({}));
    assert_eq!(listed["pins"][0]["item"], item.as_str(), "{listed}");
    // The undone record is no longer live: the next rollback reaches the native apply, whose
    // ledger node the rounds rewrote since. The file goes back to its original bytes, the
    // landing to what import approved, and the records of the rounds stay. Nobody applied the
    // landing any more, so nothing of it is kept as it is either (§12.38).
    let records = lab.ledger()["records"].clone();
    let (result, _) = lab.confirmed("local.rollback", json!({}));
    let rolled = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(rolled["writes"], 1, "{rolled}");
    assert_eq!(lab.claude_md().as_bytes(), ORIGINAL);
    let ledger = lab.ledger();
    assert!(
        ledger["landings"]["claude-code"]["commits"]
            .as_object()
            .is_none_or(|c| c.is_empty()),
        "{ledger}"
    );
    assert_eq!(ledger["records"], records, "{ledger}");
    let listed = lab.ok("sync.held", json!({}));
    assert_eq!(listed["pins"], json!([]), "{listed}");
    // Status still trusts the ledger, and nothing is left to roll back.
    lab.ok("local.status", json!({}));
    let (result, _) = lab.confirmed("local.rollback", json!({}));
    assert_eq!(result.unwrap_err().code, "not_found");
    assert_eq!(lab.claude_md().as_bytes(), ORIGINAL);
    lab.sentinel_intact();
}

const FOLD_SKILL: &[u8] =
    b"---\nname: fold\ndescription: Folds paper along a line.\n---\n\nFold once.\n";
const FOLD_RUN: &[u8] = b"#!/bin/sh\necho fold\n";
const FOLD_MCP: &[u8] = b"transport = \"stdio\"\ncommand = \"${skill_dir:fold}/run.sh\"\n";

/// A connection that runs a skill's script: `local.apply` binds it to the approved held copy
/// (never the worktree) and records the binding in the landing, so the next round sees the
/// same version and freezes nothing a second time.
#[test]
fn a_connection_bound_to_a_skill_copy_is_not_frozen_again_by_the_next_round() {
    let lab = Lab::new();
    lab.imported();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let set = format!("{set}skills = [\"fold\"]\nmcp = [\"fold\"]\n");
    let head = lab.reviewed_files(&[
        ("skills/fold/SKILL.md", FOLD_SKILL, false),
        ("skills/fold/run.sh", FOLD_RUN, true),
        ("mcp/fold.toml", FOLD_MCP, false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    let plan = lab.ok("local.plan", json!({}));
    let (result, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));

    let ledger = lab.ledger();
    let bound = &ledger["landings"]["claude-code"]["bound"]["fold"];
    assert_eq!(bound[0]["skill"]["id"], "fold", "{ledger}");
    assert_eq!(bound[0]["commit"], head.as_str(), "{ledger}");
    // The native connection runs the verified held copy, not the worktree.
    let native = fs::read_to_string(lab.home.join(".claude.json")).unwrap();
    assert!(!native.contains("${skill_dir:"), "{native}");
    assert!(native.contains("/out/held/"), "{native}");
    assert!(!native.contains("/library/"), "{native}");

    // The next round at the same commit moves nothing and freezes nothing.
    let synced = lab.ok("sync.run", json!({}));
    assert!(
        synced["apply"]["held"]
            .as_array()
            .is_none_or(|h| h.is_empty()),
        "{synced}"
    );
    let listed = lab.ok("sync.held", json!({}));
    assert_eq!(listed["held"], json!([]), "{listed}");
    assert_eq!(
        lab.ledger()["landings"]["claude-code"]["bound"],
        ledger["landings"]["claude-code"]["bound"]
    );
    // And a second apply has nothing to write.
    let plan = lab.ok("local.plan", json!({}));
    let (result, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    let again = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(again["writes"], 0, "{again}");
    assert_eq!(
        fs::read_to_string(lab.home.join(".claude.json")).unwrap(),
        native
    );
    // Rolling the apply back and applying again lands on the same bytes.
    let (result, _) = lab.confirmed("local.rollback", json!({}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let plan = lab.ok("local.plan", json!({}));
    let (result, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(
        fs::read_to_string(lab.home.join(".claude.json")).unwrap(),
        native
    );
    lab.sentinel_intact();
}

/// The skill got a head nobody can read: it waits alone, and the connection that runs its script
/// stays bound to the copy it has.
#[test]
fn a_connection_keeps_the_copy_of_a_skill_that_became_unreadable() {
    let lab = Lab::new();
    lab.imported();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let set = format!("{set}skills = [\"fold\"]\nmcp = [\"fold\"]\n");
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", FOLD_SKILL, false),
        ("skills/fold/run.sh", FOLD_RUN, true),
        ("mcp/fold.toml", FOLD_MCP, false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    let plan = lab.ok("local.plan", json!({}));
    let (result, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let native = fs::read_to_string(lab.home.join(".claude.json")).unwrap();
    let bound = lab.ledger()["landings"]["claude-code"]["bound"].clone();

    let broken = b"---\nname: fold\ndescription: Use when: folding\n---\n\nFold twice.\n";
    lab.reviewed_files(&[("skills/fold/SKILL.md", broken, false)]);
    for _ in 0..2 {
        lab.ok("sync.run", json!({}));
        let listed = lab.ok("sync.held", json!({}));
        let held = listed["held"].as_array().unwrap();
        assert_eq!(held.len(), 1, "{listed}");
        assert_eq!(held[0]["item"], "claude-code:skill:fold");
        assert_eq!(held[0]["reasons"], json!([{"reason": "unreadable"}]));
        assert_eq!(lab.ledger()["landings"]["claude-code"]["bound"], bound);
    }
    let plan = lab.ok("local.plan", json!({}));
    let (result, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    let again = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(again["writes"], 0, "{again}");
    let after = fs::read_to_string(lab.home.join(".claude.json")).unwrap();
    assert_eq!(after, native);
    lab.sentinel_intact();
}

/// Review B M3 recheck F3: a hand-edited connection is graded by what resolving it does.
/// Restoring it writes the connection back, which needs macOS to verify the device owner;
/// leaving it unmanaged changes no connection, so presence is enough.
#[test]
fn resolving_a_hand_edited_connection_is_graded_by_what_it_does() {
    let lab = Lab::new();
    lab.imported();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let set = format!("{set}mcp = [\"press\"]\n");
    lab.reviewed_files(&[
        ("mcp/press.toml", PRESS_MCP, false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    let plan = lab.ok("local.plan", json!({}));
    let (result, _) = lab.confirmed("local.apply", json!({"plan": plan["binding"]}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let file = lab.home.join(".claude.json");
    let live = fs::read_to_string(&file).unwrap();
    let mut press = serde_json::from_str::<Value>(&live).unwrap()["mcpServers"]["press"].take();
    // The way another program spells it, with what is not Continuo's around the connection.
    let spelled = |press: &Value| {
        format!("{{\n    \"projects\": {{ \"b\": 1, \"a\": [1,2] }},\n\t\"mcpServers\": {{ \"press\": {press} }},\n    \"account\": \"paper\"\n}}\n")
    };
    let live = spelled(&press);
    press["command"] = json!("press-server-edited");
    let edited = spelled(&press);
    let hand_edit = || fs::write(&file, &edited).unwrap();
    let review = |action: &str| {
        let status = lab.ok("local.status", json!({}));
        let region = status["targets"][0]["regions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| {
                r["region"]["path"]
                    .as_str()
                    .unwrap()
                    .ends_with(".claude.json")
            })
            .unwrap_or_else(|| panic!("{status}"))
            .clone();
        json!({
            "target": "claude-code",
            "path": "~/.claude.json",
            "locator": region["region"]["locator"],
            "action": action,
        })
    };

    hand_edit();
    let params = review("restore");
    lab.fail("local.reclaim", params.clone(), "needs_local_confirmation");
    let (result, shown) = grades::check("local.reclaim restore mcp", || {
        lab.confirmed("local.reclaim", params)
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert!(shown[0]
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::McpConnection));
    // The connection is back, and every other byte is where it was.
    assert_eq!(fs::read_to_string(&file).unwrap(), live);

    hand_edit();
    let params = review("unmanage");
    let (result, shown) = grades::check("local.reclaim unmanage", || {
        lab.confirmed("local.reclaim", params)
    });
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    // Nothing is deleted, and nothing says so.
    let effects = &shown[0].effects.0;
    assert_eq!(effects.len(), 1, "{effects:?}");
    assert_eq!(effects[0].kind, EffectKind::LayoutChange);
    assert!(effects[0].detail.contains("现有的内容不动"), "{effects:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    lab.sentinel_intact();
}

const PRESS_MCP: &[u8] = b"transport = \"stdio\"\ncommand = \"press-server\"\n";

/// Review B M4: once a target with an executable script and an MCP connection is live, a plan
/// whose files are all unchanged shows no effects and needs no confirmation, so batch and MCP
/// callers can apply again and it writes nothing.
#[test]
fn applying_what_is_already_live_needs_no_confirmation_and_writes_nothing() {
    let lab = Lab::new();
    lab.imported();
    let set = fs::read_to_string(lab.library().join("sets/common.toml")).unwrap();
    let set = format!("{set}skills = [\"fold\"]\nmcp = [\"fold\"]\n");
    lab.reviewed_files(&[
        ("skills/fold/SKILL.md", FOLD_SKILL, false),
        ("skills/fold/run.sh", FOLD_RUN, true),
        ("mcp/fold.toml", FOLD_MCP, false),
        ("sets/common.toml", set.as_bytes(), false),
    ]);
    // The first apply carries the script and the connection: a batch caller cannot do it.
    let first = lab.ok("local.plan", json!({}));
    assert_eq!(first["tier"], "confirm", "{first}");
    lab.fail(
        "local.apply",
        json!({"plan": first["binding"]}),
        "needs_local_confirmation",
    );
    let (result, _) = lab.confirmed("local.apply", json!({"plan": first["binding"]}));
    result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let native = fs::read(lab.home.join(".claude.json")).unwrap();
    let claude_md = lab.claude_md();

    let again = lab.ok("local.plan", json!({}));
    assert_eq!(again["tier"], "auto", "{again}");
    assert_eq!(again["effects"], json!([]), "{again}");
    assert!(
        again["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["change"] == "unchanged"),
        "{again}"
    );
    let receipts = fs::read_dir(lab.config().join("state/writer"))
        .map(|d| d.count())
        .unwrap_or(0);
    let applied = lab.ok("local.apply", json!({"plan": again["binding"]}));
    assert_eq!(applied["writes"], 0, "{applied}");
    let applied = lab
        .service
        .call(
            &Caller::mcp(Policy::FULL),
            "local.apply",
            json!({"plan": again["binding"]}),
        )
        .unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(applied["writes"], 0, "{applied}");
    assert_eq!(fs::read(lab.home.join(".claude.json")).unwrap(), native);
    assert_eq!(lab.claude_md(), claude_md);
    assert_eq!(
        fs::read_dir(lab.config().join("state/writer"))
            .map(|d| d.count())
            .unwrap_or(0),
        receipts,
        "no receipt for an apply that writes nothing"
    );

    // A plain text change next to them moves only the note: no effect from the script or the
    // connection, so a batch caller applies it.
    let mut note = fs::read(lab.library().join(NOTE)).unwrap();
    note.extend_from_slice(b"Fold along the grain.\n");
    lab.reviewed_edit(NOTE, &note);
    let third = lab.ok("local.plan", json!({}));
    assert_eq!(third["tier"], "auto", "{third}");
    assert_eq!(third["effects"], json!([]), "{third}");
    let applied = lab.ok("local.apply", json!({"plan": third["binding"]}));
    assert_eq!(applied["writes"], 1, "{applied}");
    assert!(lab.claude_md().contains("Fold along the grain."));
    assert_eq!(fs::read(lab.home.join(".claude.json")).unwrap(), native);
    lab.sentinel_intact();
}

#[test]
fn revoke_keeps_the_approved_version_and_a_stale_plan_is_refused() {
    let lab = Lab::new();
    lab.imported();
    applied(&lab);
    let before = lab.claude_md();
    let mut text = fs::read(lab.library().join(NOTE)).unwrap();
    text.extend_from_slice(b"Run !`make check` first.\n");
    lab.reviewed_edit(NOTE, &text);
    lab.ok("sync.run", json!({}));
    let item = "claude-code:always:claude-code-instructions";
    // A plan digest that is not the one listed is refused before anything is shown.
    let (result, shown) = lab.confirmed(
        "sync.decide",
        json!({"item": item, "decision": "revoke", "plan": "0".repeat(64)}),
    );
    assert_eq!(result.unwrap_err().code, "plan_changed");
    assert!(shown.is_empty());
    // Deferring leaves it frozen and changes nothing, so it only needs the person's presence.
    let (result, shown) = grades::check("sync.decide defer", || {
        lab.confirmed("sync.decide", json!({"item": item, "decision": "defer"}))
    });
    let deferred = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(deferred["decision"], "defer");
    assert_eq!(shown.len(), 1);
    assert_eq!(lab.claude_md(), before);
    let (result, shown) = grades::check("sync.decide revoke", || {
        lab.confirmed("sync.decide", json!({"item": item, "decision": "revoke"}))
    });
    let revoked = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(revoked["decision"], "revoke");
    assert_eq!(shown.len(), 1);
    assert_eq!(lab.claude_md(), before);
    let (result, _) = lab.confirmed("sync.decide", json!({"item": item, "decision": "defer"}));
    assert_eq!(result.unwrap_err().code, "not_found");
    lab.sentinel_intact();
}

#[test]
fn secret_grant_reads_trusted_programs_from_this_machine_only() {
    let lab = Lab::new();
    lab.imported();
    let programs = lab.config().join("programs.toml");
    let grant = json!({"id": "paper", "target": "claude-code"});
    // Malformed: relative program path, unknown key, bad variable name.
    for text in [
        "[programs.claude-code]\nnode = \"bin/node\"\n",
        "[programs.claude-code]\n\"a/b\" = \"/usr/bin/env\"\n",
        "[variables.claude-code]\npaper = \"BAD-NAME\"\n",
        "[elsewhere]\nx = 1\n",
    ] {
        fs::write(&programs, text).unwrap();
        let (result, shown) = lab.confirmed("secret.grant", grant.clone());
        assert_eq!(result.unwrap_err().code, "invalid_format_v1", "{text}");
        assert!(shown.is_empty(), "{text}");
    }
    // Well formed: the grant reaches C3, which finds no such secret here.
    fs::write(
        &programs,
        "[programs.claude-code]\nnode = \"/usr/bin/env\"\n\n[variables.claude-code]\npaper = \"PAPER_TOKEN\"\n",
    )
    .unwrap();
    let (result, _) = lab.confirmed("secret.grant", grant.clone());
    let e = result.unwrap_err();
    assert_ne!(e.code, "invalid_format_v1", "{e}");
    assert_ne!(e.code, "not_implemented", "{e}");
    // Background callers never get there.
    let e = lab.fail("secret.grant", grant, "needs_local_confirmation");
    assert!(e.details.is_some());
    lab.sentinel_intact();
}

/// C5 through the service: the preview is one page that names what blocks it, a takeover and a
/// revert are always confirmed on this machine, and nothing is written while it is blocked.
/// Without a Codex installation the host can verify, Codex stays read-only and the whole batch
/// stays in preview (the full flow is `three_agents_are_taken_over_and_reverted_...`).
#[test]
fn takeover_is_previewed_on_one_page_and_only_confirmed_locally() {
    let lab = Lab::new();
    lab.imported();
    // Codex and Hermes notes come in through ordinary imports.
    for (agent, dir, file, text) in [
        (
            "codex",
            ".codex",
            "AGENTS.md",
            "# Codex rules\n\nSmall diffs.\n",
        ),
        ("hermes", ".hermes", "SOUL.md", "# Soul\n\nBe calm.\n"),
    ] {
        fs::create_dir_all(lab.home.join(dir)).unwrap();
        fs::write(lab.home.join(dir).join(file), text).unwrap();
        let root = format!("~/{dir}");
        let preview = lab.ok("import.preview", json!({"agent": agent, "root": root}));
        lab.ok(
            "import.commit",
            json!({"agent": agent, "root": root, "preview": preview["digest"]}),
        );
    }
    let kinds = |v: &Value| -> Vec<(String, String)> {
        v["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                (
                    b["kind"].as_str().unwrap().to_owned(),
                    b["detail"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    };
    // The layout lands on Claude Code only: the other two agents are missing.
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], false, "{preview}");
    assert_eq!(preview["plan"], "", "{preview}");
    let blockers = kinds(&preview);
    assert!(
        blockers
            .iter()
            .filter(|(k, _)| k == "missing_required_resource")
            .count()
            == 2,
        "{blockers:?}"
    );
    assert_eq!(preview["legacy_entries"].as_array().unwrap().len(), 5);
    assert!(
        !lab.config().join("state/takeover").exists(),
        "a preview writes nothing"
    );

    // A reviewed layout adds both landings; Hermes has a version this machine can verify,
    // Codex does not, so the whole batch stays in preview.
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let more = format!(
        "{layout}\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n\n[[targets]]\nid = \"hermes\"\nagent = \"hermes\"\nhome = \"~/.hermes\"\n"
    );
    lab.reviewed_edit("layouts/default.toml", more.as_bytes());
    fs::create_dir_all(lab.home.join(".hermes/hermes-agent")).unwrap();
    fs::write(lab.home.join(".hermes/hermes-agent/VERSION"), b"0.22.5\n").unwrap();
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], false, "{preview}");
    let blockers = kinds(&preview);
    assert_eq!(
        blockers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        ["adapter_read_only"],
        "{blockers:?}"
    );
    let targets: Vec<&str> = preview["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(targets, ["claude-code", "codex", "hermes"]);

    // Always local: batch and MCP callers are refused before anything is planned ...
    lab.fail(
        "local.takeover",
        json!({"plan": "0".repeat(64)}),
        "needs_local_confirmation",
    );
    let e = lab
        .service
        .call(
            &Caller::mcp(Policy::FULL),
            "local.takeover_revert",
            json!({"batch": "nowhere"}),
        )
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    // ... and a confirming caller is never asked to confirm a blocked batch.
    let (result, shown) = lab.confirmed("local.takeover", json!({"plan": "0".repeat(64)}));
    let e = result.unwrap_err();
    assert_eq!(e.code, "blocked", "{e}");
    assert!(e.details.unwrap()["blockers"].is_array());
    assert!(shown.is_empty());
    let (result, shown) = lab.confirmed("local.takeover_revert", json!({"batch": "nowhere"}));
    assert_eq!(result.unwrap_err().code, "not_found");
    assert!(shown.is_empty());
    // No takeover on this machine: status carries no write-back report, nothing was written.
    let status = lab.ok("local.status", json!({}));
    assert!(status.get("takeover").is_none(), "{status}");
    assert_eq!(lab.claude_md().as_bytes(), ORIGINAL);
    assert!(!lab.config().join("state/takeover").exists());
    lab.sentinel_intact();
}

const CODEX_ORIGINAL: &str = "# Codex rules\n\nSmall diffs.\n";
const SOUL_ORIGINAL: &str = "# Soul\n\nBe calm.\n";

/// Three agents on one machine with fictional configurations: installed Codex metadata with the
/// one version the manifest writes to, a Hermes install stamp, the three imports, and a
/// reviewed layout that lands on all three.
fn three_agents(lab: &Lab) {
    // Installed metadata, so that no version probe has to start a process while other tests run.
    let codex = lab
        .home
        .join(".local/lib/node_modules/@openai/codex/package.json");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::write(
        codex,
        "{\"name\":\"@openai/codex\",\"version\":\"0.177.4\"}",
    )
    .unwrap();
    fs::create_dir_all(lab.home.join(".hermes/hermes-agent")).unwrap();
    fs::write(lab.home.join(".hermes/hermes-agent/VERSION"), b"0.22.5\n").unwrap();
    lab.imported();
    for (agent, dir, file, text) in [
        ("codex", ".codex", "AGENTS.md", CODEX_ORIGINAL),
        ("hermes", ".hermes", "SOUL.md", SOUL_ORIGINAL),
    ] {
        fs::create_dir_all(lab.home.join(dir)).unwrap();
        fs::write(lab.home.join(dir).join(file), text).unwrap();
        let root = format!("~/{dir}");
        let preview = lab.ok("import.preview", json!({"agent": agent, "root": root}));
        lab.ok(
            "import.commit",
            json!({"agent": agent, "root": root, "preview": preview["digest"]}),
        );
    }
    let layout = fs::read_to_string(lab.library().join("layouts/default.toml")).unwrap();
    let more = format!(
        "{layout}\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\n\n[[targets]]\nid = \"hermes\"\nagent = \"hermes\"\nhome = \"~/.hermes\"\n"
    );
    lab.reviewed_edit("layouts/default.toml", more.as_bytes());
}

fn native(lab: &Lab) -> [String; 3] {
    [
        lab.claude_md(),
        fs::read_to_string(lab.home.join(".codex/AGENTS.md")).unwrap(),
        fs::read_to_string(lab.home.join(".hermes/SOUL.md")).unwrap(),
    ]
}

/// C5 through the service, start to end: Codex's version comes from the host probe, so all
/// three landings are writable; one confirmation takes all three over (the imported text is
/// kept once, inside the block), takeover receipts are never ordinary rollbacks, and one
/// confirmation reverts the whole batch to the exact earlier bytes.
#[test]
fn three_agents_are_taken_over_and_reverted_through_the_service() {
    let lab = Lab::new();
    three_agents(&lab);
    let before = native(&lab);
    assert_eq!(before[1], CODEX_ORIGINAL);
    let preview = lab.ok("local.takeover_preview", json!({}));
    assert_eq!(preview["ready"], true, "{}", preview["blockers"]);
    assert_eq!(preview["blockers"], json!([]));
    let plan = preview["plan"].as_str().unwrap().to_owned();
    assert_eq!(plan.len(), 64);
    let targets: Vec<&str> = preview["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(targets, ["claude-code", "codex", "hermes"]);
    assert_eq!(native(&lab), before, "a preview writes nothing");

    // Only this machine confirms, and only the previewed plan.
    lab.fail(
        "local.takeover",
        json!({"plan": plan}),
        "needs_local_confirmation",
    );
    let e = lab
        .service
        .call(
            &Caller::mcp(Policy::FULL),
            "local.takeover",
            json!({"plan": plan}),
        )
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    let (result, shown) = lab.confirmed("local.takeover", json!({"plan": "0".repeat(64)}));
    assert_eq!(result.unwrap_err().code, "plan_changed");
    assert!(shown.is_empty());
    assert_eq!(native(&lab), before);

    let (result, shown) = grades::check("local.takeover", || {
        lab.confirmed("local.takeover", json!({"plan": plan}))
    });
    let report = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].method, "local.takeover");
    assert_eq!(shown[0].binding, plan);
    // Review B M3: taking agents over needs macOS to verify the device owner.
    assert_eq!(shown[0].assurance, Assurance::Owner);
    assert!(shown[0]
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::Takeover));
    let batch = report["batch_id"].as_str().unwrap().to_owned();
    let receipt = report["receipt_id"].as_str().unwrap().to_owned();
    let taken = native(&lab);
    for (file, original) in taken.iter().zip(&before) {
        assert!(file.starts_with("<!-- continuo:start -->"), "{file}");
        assert_ne!(file, original);
    }
    // The imported text is not read twice: it lives once, inside the block.
    assert_eq!(
        taken[0].matches("Write the test first.").count(),
        1,
        "{}",
        taken[0]
    );
    assert_eq!(taken[1].matches("Small diffs.").count(), 1, "{}", taken[1]);
    assert!(lab.config().join("state/takeover").is_dir());
    let status = lab.ok("local.status", json!({}));
    assert_eq!(status["takeover"]["alerts"], json!([]), "{status}");

    // Review B M4: what the takeover made live is applied again by a batch caller with no
    // confirmation and no write, target by target.
    for target in ["claude-code", "codex", "hermes"] {
        let plan = lab.ok("local.plan", json!({"target": target}));
        assert_eq!(plan["tier"], "auto", "{target}: {plan}");
        assert_eq!(plan["effects"], json!([]), "{target}: {plan}");
        let applied = lab.ok(
            "local.apply",
            json!({"target": target, "plan": plan["binding"]}),
        );
        assert_eq!(applied["writes"], 0, "{target}: {applied}");
    }
    assert_eq!(native(&lab), taken);

    // A takeover is reverted as a batch, never as one receipt.
    lab.fail("local.rollback", json!({}), "not_found");
    let e = lab.fail("local.rollback", json!({"receipt": receipt}), "not_found");
    assert!(e.message.contains("local.takeover_revert"), "{e}");
    assert_eq!(native(&lab), taken);

    lab.fail(
        "local.takeover_revert",
        json!({"batch": batch}),
        "needs_local_confirmation",
    );
    let (result, shown) = grades::check("local.takeover_revert", || {
        lab.confirmed("local.takeover_revert", json!({"batch": batch}))
    });
    let reverted = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].method, "local.takeover_revert");
    assert_eq!(
        shown[0].assurance,
        Assurance::Owner,
        "giving agents back too"
    );
    // The long identifiers are in the details; tools only a person runs are named apart.
    assert!(!shown[0].summary.join("\n").contains(&batch));
    assert!(shown[0].details.join("\n").contains(&batch));
    assert!(shown[0]
        .summary
        .iter()
        .any(|l| l.starts_with("只能手动运行的旧工具不受影响")));
    assert_eq!(reverted["legacy_restored"], true);
    assert_eq!(
        native(&lab),
        before,
        "the revert restores the exact earlier bytes"
    );
    assert!(Path::new(reverted["backup_preserved"].as_str().unwrap()).is_file());
    // The batch is no longer active.
    let (result, _) = lab.confirmed("local.takeover_revert", json!({"batch": batch}));
    assert_eq!(result.unwrap_err().code, "blocked");
    lab.sentinel_intact();
}

/// An earlier tool that writes its block back after the takeover is reported on the status
/// and sync paths and pauses that landing; the revert then refuses to overwrite the edit.
#[test]
fn legacy_write_back_after_a_takeover_is_reported_and_never_overwritten() {
    use continuo_core::v2::takeover::{MY_HUB_END, MY_HUB_START};
    let lab = Lab::new();
    three_agents(&lab);
    let preview = lab.ok("local.takeover_preview", json!({}));
    let (result, _) = lab.confirmed("local.takeover", json!({"plan": preview["plan"]}));
    let batch = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details))["batch_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let agents = lab.home.join(".codex/AGENTS.md");
    let written = format!(
        "{}\n{MY_HUB_START}\nold identity\n{MY_HUB_END}\n",
        fs::read_to_string(&agents).unwrap()
    );
    fs::write(&agents, &written).unwrap();
    let status = lab.ok("local.status", json!({}));
    let report = &status["takeover"];
    assert!(!report["alerts"].as_array().unwrap().is_empty(), "{status}");
    assert!(
        report["paused_targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "codex"),
        "{status}"
    );
    let synced = lab.ok("sync.run", json!({}));
    assert!(synced["takeover"]["paused_targets"].is_array(), "{synced}");
    let (result, shown) = lab.confirmed("local.takeover_revert", json!({"batch": batch}));
    let e = result.unwrap_err();
    assert_eq!(e.code, "external_change", "{e}");
    assert!(shown.is_empty());
    assert_eq!(fs::read_to_string(&agents).unwrap(), written);
    lab.sentinel_intact();
}

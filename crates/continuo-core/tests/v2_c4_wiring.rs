//! C4 wiring (D1): `local.apply` records its landing in the effective ledger, `sync.run` runs a
//! C4 round on what it published, frozen entries are listed by `sync.held` and decided by
//! `sync.decide` (always on this machine), `local.rollback` sends a C4 round's receipt to
//! `sync.undo_apply`, and `secret.grant` reads this machine's trusted programs. C5's three
//! takeover operations go through the same pipeline (always confirmed on this machine).
//!
//! Every test uses a temporary HOME with a fictional Claude Code configuration and a 0.7
//! sentinel that must stay untouched.
#![cfg(unix)]

use continuo_core::{
    v2::{
        contract::{Caller, ConfirmationRequest, Decision, LegacyDirs, LocalConfirmer, Policy},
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
        Decision::Approve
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
        // Physical paths: C4's planner resolves `/var` to `/private/var` on macOS, and
        // ownership records are keyed by the path as written (see §6 of m1-interfaces).
        let home = tmp.path().canonicalize().unwrap().join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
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
        serde_json::from_slice(&fs::read(self.config().join("effective.json")).unwrap()).unwrap()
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

/// Plan and apply without effects (a batch caller is enough).
fn applied(lab: &Lab) -> Value {
    let plan = lab.ok("local.plan", json!({}));
    lab.ok("local.apply", json!({"plan": plan["binding"]}))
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
    // native files.
    let rolled = lab.ok("local.rollback", json!({}));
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
    let (result, shown) = lab.confirmed("sync.decide", json!({"item": item, "decision": "accept"}));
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
    let (result, _) = lab.confirmed("local.rollback", json!({}));
    let undone = result.unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    assert_eq!(undone["method"], "sync.undo_apply", "{undone}");
    assert_eq!(lab.claude_md(), before);
    let listed = lab.ok("sync.held", json!({}));
    assert_eq!(listed["pins"][0]["item"], item.as_str(), "{listed}");
    // The undone record is no longer live: the next rollback reaches the native apply, whose
    // ledger node the rounds rewrote since. It is refused with a way forward, nothing moves.
    let (result, _) = lab.confirmed("local.rollback", json!({}));
    let e = result.unwrap_err();
    assert_eq!(e.code, "external_change", "{e}");
    assert!(e.details.unwrap()["next"]
        .as_str()
        .unwrap()
        .contains("sync.undo_apply"));
    assert_eq!(lab.claude_md(), before);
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
    let (result, shown) = lab.confirmed("sync.decide", json!({"item": item, "decision": "revoke"}));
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
/// (The full takeover and revert run in `v2_c5` against the engine; on a real machine the
/// service cannot reach `ready` yet because the host has no Codex version probe, see §6.)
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

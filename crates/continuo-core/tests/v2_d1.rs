//! D1 · four entries on one local service: one catalog for App, CLI, Web and MCP; nothing but
//! a confirming host approves; a cancelled call changes nothing; and the batch-2 operations D1
//! registered (layouts, composition, drift, secrets) answer from the approved library.
//!
//! Every test uses a temporary HOME with a fictional Claude Code configuration and a 0.7
//! sentinel that must stay untouched.
#![cfg(unix)]
mod grades;

use continuo_core::{
    v2::{
        contract::{
            catalog, catalog::Confirm, Caller, Cancel, ConfirmationRequest, Decision, LegacyDirs,
            LocalConfirmer, Policy,
        },
        service::{Service, ServiceEnv},
    },
    Error,
};
use serde_json::{json, Map, Value};
use std::{fs, path::PathBuf};
use tempfile::TempDir;

const ORIGINAL: &[u8] = b"# Paper rules\n\nWrite the test first.\n";

struct Approve;

impl LocalConfirmer for Approve {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        continuo_core::v2::contract::owner::testing::approve(r)
    }
}

struct Lab {
    _tmp: TempDir,
    home: PathBuf,
    service: Service,
}

impl Lab {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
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

    fn confirmed(&self, method: &str, params: Value) -> Result<Value, Error> {
        grades::nobody_else(|caller| self.service.call(caller, method, params.clone()));
        let caller = Caller::cli_interactive(Policy::FULL, Box::new(Approve));
        self.service.call(&caller, method, params)
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.batch(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e} {:?}", e.details))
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

    fn claude_md(&self) -> PathBuf {
        self.home.join(".claude/CLAUDE.md")
    }

    fn sentinel_intact(&self) {
        assert_eq!(
            fs::read(self.home.join(".continuo/sentinel.txt")).unwrap(),
            b"0.7 data\n"
        );
    }
}

/// A value of the schema subset the catalog uses.
fn sample(spec: &Value) -> Value {
    if let Some(first) = spec["enum"].as_array().and_then(|e| e.first()) {
        return first.clone();
    }
    match spec["type"].as_str() {
        Some("string") => match spec["format"].as_str() {
            Some("sha256") => json!("0".repeat(64)),
            _ => json!("paper"),
        },
        Some("integer") => json!(spec["minimum"].as_u64().unwrap_or(1).max(1)),
        Some("boolean") => json!(false),
        Some("object") if spec["properties"].is_object() => required(spec),
        Some("object") => json!({}),
        Some("array") => json!([sample(&spec["items"])]),
        _ => Value::Null,
    }
}

/// Every required parameter of `schema`, with a schema-valid value.
fn required(schema: &Value) -> Value {
    let mut params = Map::new();
    for key in schema["required"].as_array().unwrap() {
        let key = key.as_str().unwrap();
        params.insert(key.to_owned(), sample(&schema["properties"][key]));
    }
    Value::Object(params)
}

/// The callers that can never confirm, each with every capability.
fn unconfirming() -> Vec<(&'static str, Caller)> {
    vec![
        ("web", Caller::web(Policy::FULL)),
        ("mcp", Caller::mcp(Policy::FULL)),
        ("background", Caller::background(Policy::FULL)),
        ("cli_batch", Caller::cli_batch(Policy::FULL)),
    ]
}

#[test]
fn four_entries_share_one_catalog_and_only_a_confirming_host_approves() {
    let lab = Lab::new();
    // One catalog: with the same policy, every entry sees exactly the same operations, and
    // App and interactive CLI differ from the rest only in being able to confirm.
    let methods = |caller: &Caller| -> Vec<&str> {
        Service::available(caller)
            .into_iter()
            .map(|o| o.method)
            .collect()
    };
    let all: Vec<&str> = catalog().iter().map(|o| o.method).collect();
    assert_eq!(methods(&Caller::app(Policy::FULL, Box::new(Approve))), all);
    assert_eq!(
        methods(&Caller::cli_interactive(Policy::FULL, Box::new(Approve))),
        all
    );
    for (name, caller) in unconfirming() {
        assert_eq!(methods(&caller), all, "{name}");
        assert!(!caller.can_confirm(), "{name}");
        assert!(caller.local_input().is_none(), "{name}");
    }
    let read_only: Vec<&str> = catalog()
        .iter()
        .filter(|o| !o.access.write && !o.access.network && !o.access.admin)
        .map(|o| o.method)
        .collect();
    assert_eq!(methods(&Caller::mcp(Policy::READ_ONLY)), read_only);

    for op in catalog() {
        let params = required(&op.input_schema);
        for (name, caller) in unconfirming() {
            // A confirmation can never ride along as a parameter, from any entry.
            let mut smuggled = params.as_object().unwrap().clone();
            smuggled.insert("approved".into(), json!(true));
            let e = lab
                .service
                .call(&caller, op.method, Value::Object(smuggled))
                .unwrap_err();
            assert_eq!(e.code, "invalid_params", "{name} {}", op.method);
            if op.confirm == Confirm::Always {
                let e = lab
                    .service
                    .call(&caller, op.method, params.clone())
                    .unwrap_err();
                assert_eq!(e.code, "needs_local_confirmation", "{name} {}", op.method);
            }
        }
    }
    assert!(!lab.home.join(".config").exists(), "nothing was written");
    lab.sentinel_intact();
}

#[test]
fn d1_registers_the_batch_two_operations() {
    for method in [
        "compose.preview",
        "layout.list",
        "layout.preview_switch",
        "layout.select",
        "local.status",
        "local.reclaim",
        "secret.list",
        "secret.set",
        "secret.publish",
        "secret.forget",
        "library.encrypt",
        "recovery.create",
        "device.list",
        "device.request",
        "device.approve",
        "device.revoke",
        "device.confirm_recipient",
    ] {
        assert!(Service::implemented(method), "{method}");
    }
    // N1 (docs/m1-interfaces.md §6) is closed by C4: library code a connection loads indirectly
    // freezes the connection and its credential until confirmed, so grants are registered.
    for method in [
        "secret.grant",
        "secret.grant_again",
        "secret.revoke",
        "sync.held",
        "sync.decide",
        "sync.undo_apply",
        "local.takeover_preview",
        "local.takeover",
        "local.takeover_revert",
        "local.recover_preview",
        "local.recover",
        // The App's pages (docs/m1-interfaces.md §12.14).
        "library.list",
        "library.read",
        "library.preview",
        "library.write",
        "library.delete",
        "library.rename_id",
        "adapter.list",
    ] {
        assert!(Service::implemented(method), "{method}");
    }
}

#[test]
fn a_cancelled_call_changes_nothing() {
    let lab = Lab::new();
    let cancel = Cancel::new();
    cancel.cancel();
    for (method, params) in [
        ("local.scan", json!({})),
        (
            "repo.init",
            json!({"repo": "~/library", "device": "paper-desk"}),
        ),
    ] {
        let caller =
            Caller::cli_interactive(Policy::FULL, Box::new(Approve)).with_cancel(cancel.clone());
        let e = lab.service.call(&caller, method, params).unwrap_err();
        assert_eq!(e.code, "cancelled", "{method}");
    }
    assert!(!lab.home.join(".config").exists());
    assert!(!lab.home.join("library").exists());
    lab.sentinel_intact();
}

#[test]
fn layouts_composition_and_status_come_from_the_approved_library() {
    let lab = Lab::new();
    lab.imported();
    let layouts = lab.ok("layout.list", json!({}));
    assert!(layouts.to_string().contains("\"default\""), "{layouts}");
    let composed = lab.ok("compose.preview", json!({}));
    let target = &composed["targets"][0];
    assert_eq!(target["target"], "claude-code", "{composed}");
    assert_eq!(target["always"], json!(["claude-code-instructions"]));
    assert!(target["sources"].as_array().unwrap().len() >= 1);
    let status = lab.ok("local.status", json!({}));
    assert_eq!(status["targets"][0]["target"], "claude-code", "{status}");

    // Switching layouts is previewed and bound to that preview.
    let preview = lab.ok("layout.preview_switch", json!({"layout": "default"}));
    let digest = preview["digest"].as_str().unwrap().to_owned();
    let stale = lab
        .confirmed(
            "layout.select",
            json!({"layout": "default", "plan": "0".repeat(64)}),
        )
        .unwrap_err();
    assert_eq!(stale.code, "plan_changed");
    let batch = lab
        .batch(
            "layout.select",
            json!({"layout": "default", "plan": digest}),
        )
        .unwrap_err();
    assert_eq!(batch.code, "needs_local_confirmation");
    let selected = grades::check("layout.select", || {
        lab.confirmed(
            "layout.select",
            json!({"layout": "default", "plan": digest}),
        )
    })
    .unwrap();
    assert_eq!(selected["layout"], "default");
    lab.sentinel_intact();
}

#[test]
fn a_hand_edit_is_resolved_only_with_local_confirmation() {
    let lab = Lab::new();
    lab.imported();
    lab.confirmed("local.apply", json!({})).unwrap();
    let written = fs::read_to_string(lab.claude_md()).unwrap();
    assert!(written.contains("<!-- continuo:start -->"), "{written}");
    let edited = written.replace(
        "Write the test first.\n<!-- continuo:end -->",
        "Edited by hand.\n<!-- continuo:end -->",
    );
    assert_ne!(edited, written, "the managed block ends with the note body");
    fs::write(lab.claude_md(), &edited).unwrap();
    let status = lab.ok("local.status", json!({}));
    let regions = status["targets"][0]["regions"].as_array().unwrap();
    assert!(!regions.is_empty(), "{status}");
    let params =
        json!({"target": "claude-code", "path": "~/.claude/CLAUDE.md", "action": "restore"});
    let e = lab.batch("local.reclaim", params.clone()).unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    assert_eq!(fs::read_to_string(lab.claude_md()).unwrap(), edited);
    grades::check("local.reclaim restore text", || {
        lab.confirmed("local.reclaim", params)
    })
    .unwrap_or_else(|e| panic!("{e} {:?}", e.details));
    let restored = fs::read_to_string(lab.claude_md()).unwrap();
    assert!(!restored.contains("Edited by hand."), "{restored}");
    lab.sentinel_intact();
}

#[test]
fn secret_grants_reach_c3_and_device_reads_reach_their_package() {
    let lab = Lab::new();
    lab.imported();
    let params = json!({"id": "paper", "target": "claude-code"});
    // A grant is always confirmed on this machine; a batch caller cannot give it ...
    let e = lab.batch("secret.grant", params.clone()).unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation", "{e}");
    // ... and a confirming caller reaches C3 (there is no such secret here).
    let e = lab.confirmed("secret.grant", params).unwrap_err();
    assert_ne!(e.code, "not_implemented", "{e}");
    assert_ne!(e.code, "needs_local_confirmation", "{e}");
    let e = lab.batch("device.list", json!({}));
    if let Err(e) = e {
        assert_ne!(e.code, "not_implemented", "{e}");
    }
    lab.sentinel_intact();
}

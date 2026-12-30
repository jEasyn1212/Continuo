//! A0 acceptance: operation catalog, permissions, caller origins, forged local confirmation,
//! side-effect-free unimplemented branches, untouched 0.7 sentinels (including aliases),
//! restricted read view, plan → change set materialization with modes and fragments, derived
//! effects, the locked re-verification of mutating calls, redaction and contract
//! serialization. Temporary directories only.
use continuo_core::v2::{
    adapter::transforms,
    contract::{
        api::{Describe, Version},
        authorize, catalog,
        catalog::{BATCH_ONE, OWNERS},
        digest_json, is_sha256, operation, redact, sha256_hex, Access, ApprovedBinding, Assurance,
        Caller, Changeset, Code, Confirm, ConfirmationBinding, ConfirmationRequest, Decision,
        Effect, EffectKind, Effects, EntryKind, FieldRule, FileChange, FileOp, Fragment,
        FragmentSource, ImportContent, ImportItem, ImportSet, Layer, LegacyDirs, LocalConfirmer,
        LocalPaths, MemoryView, NodeKind, NodeState, Ownership, PathGuard, PathScope, Plan, PlanOp,
        Policy, ReadOnlyView, Receipt, ReceiptEntry, RepoBlob, RepoChangeset, RepoEntry,
        RepoFileChange, ResolvedNote, ResolvedTarget, ScopedView, SkillInstall, SourceRef,
        StructFormat, Tier, TxLock,
    },
    service::{envelope, validate, Ctx, Handler, HandlerKind, Prepared, Service, ServiceEnv, Tx},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use tempfile::TempDir;

/// A confirmer that records how often it was asked and answers fixed.
struct Counting(Decision, AtomicUsize);
impl LocalConfirmer for Counting {
    fn confirm(&self, r: &ConfirmationRequest) -> Decision {
        self.1.fetch_add(1, Ordering::SeqCst);
        match self.0 {
            Decision::Approve => continuo_core::v2::contract::owner::testing::approve(r),
            other => other,
        }
    }
}

fn callers(policy: Policy) -> Vec<(&'static str, Caller)> {
    vec![
        ("app", Caller::app(policy, Box::new(approved("unused")))),
        (
            "cli_interactive",
            Caller::cli_interactive(policy, Box::new(approved("unused"))),
        ),
        ("cli_batch", Caller::cli_batch(policy)),
        ("web", Caller::web(policy)),
        ("mcp", Caller::mcp(policy)),
        ("background", Caller::background(policy)),
    ]
}

fn sample(spec: &Value) -> Value {
    match spec["type"].as_str() {
        Some("string") => match (spec["format"].as_str(), spec["enum"].as_array()) {
            (_, Some(values)) => values[0].clone(),
            (Some("id"), _) => json!("sample"),
            (Some("sha256"), _) => json!("0".repeat(64)),
            _ => json!("sample"),
        },
        Some("integer") => json!(spec["minimum"].as_u64().unwrap_or(0)),
        Some("boolean") => json!(false),
        Some("object") => Value::Object(
            spec["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, value)| (key.clone(), sample(value)))
                .collect(),
        ),
        Some("array") => json!([sample(&spec["items"])]),
        other => panic!("schema type {other:?} has no sample"),
    }
}

/// Parameters that satisfy the schema with every property set.
fn full_params(method: &str) -> Value {
    let schema = &operation(method).unwrap().input_schema;
    let props = schema["properties"].as_object().unwrap();
    Value::Object(props.iter().map(|(k, v)| (k.clone(), sample(v))).collect())
}

#[derive(Debug, PartialEq, Eq)]
enum Node {
    File(Vec<u8>, u32),
    Dir(u32),
    Link(PathBuf),
}

/// Every node under `root` with bytes, mode and link target (links not followed).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Node, Option<std::time::SystemTime>)> {
    use std::os::unix::fs::PermissionsExt;
    let mut out = BTreeMap::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let mode = meta.permissions().mode();
            let node = if meta.file_type().is_symlink() {
                Node::Link(fs::read_link(&path).unwrap())
            } else if meta.is_dir() {
                dirs.push(path.clone());
                Node::Dir(mode)
            } else {
                Node::File(fs::read(&path).unwrap(), mode)
            };
            out.insert(
                path.strip_prefix(root).unwrap().to_path_buf(),
                (node, meta.modified().ok()),
            );
        }
    }
    out
}

struct Home {
    dir: TempDir,
    data_dir: PathBuf,
}

impl Home {
    /// Temporary HOME with 0.7 sentinels and a fictional native file.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        fs::create_dir_all(home.join(".continuo")).unwrap();
        fs::write(home.join(".continuo/vault.sqlite"), b"0.7 sentinel").unwrap();
        let data_dir = home.join("legacy-data");
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(data_dir.join("sentinel"), b"CONTINUO_DATA_DIR sentinel").unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        // What npm leaves: the version without starting a program.
        let package = home.join(".local/lib/node_modules/@anthropic-ai/claude-code");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
        )
        .unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), b"# mine\n").unwrap();
        Self { dir, data_dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn service(&self) -> Service {
        let legacy = LegacyDirs::new(self.path(), Some(&self.data_dir));
        Service::new(ServiceEnv::new(self.path().to_path_buf(), legacy).unwrap())
    }
}

#[test]
fn catalog_is_complete_and_consistent() {
    let ops = catalog();
    let methods: BTreeSet<_> = ops.iter().map(|o| o.method).collect();
    assert_eq!(methods.len(), ops.len(), "duplicate method");
    let tools: BTreeSet<_> = ops.iter().map(|o| o.tool()).collect();
    assert_eq!(tools.len(), ops.len(), "duplicate tool name");
    for method in BATCH_ONE {
        let op = operation(method).unwrap_or_else(|| panic!("batch-1 op {method} missing"));
        assert!(["A0", "A4", "A6"].contains(&op.owner), "{method}");
    }
    let star = [
        "import.batch_commit",
        "repo.join",
        "repo.remote",
        "sync.remove_path_backup",
        "sync.repair",
        "sync.rebuild",
        "secret.set",
        "secret.grant",
        "secret.grant_again",
        "secret.revoke",
        "device.setup",
        "device.approve",
        "device.confirm_recipient",
        "recovery.create",
        "merge_driver.register",
        "adapter.install",
        "adapter.trust",
        "local.takeover",
        "local.takeover_revert",
        // D1: resolving a hand edit is always confirmed on this machine (B8).
        "local.reclaim",
        // What an interrupted write did is taken back only after the person saw it.
        "local.recover",
        // C4 wiring: accepting a held entry is always a local decision.
        "sync.decide",
        "sync.unpin",
        "sync.acknowledge",
        "sync.resolve",
        // Someone else's text and code replaces what is stored: never without the person.
        "vendor.add",
        "vendor.update",
    ];
    for op in ops {
        assert!(OWNERS.contains(&op.owner), "{} owner", op.method);
        let schema = &op.input_schema;
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false, "{}", op.method);
        for (key, spec) in schema["properties"].as_object().unwrap() {
            let lower = key.to_ascii_lowercase();
            assert!(
                !lower.contains("confirm") && !lower.contains("approv"),
                "{} declares confirmation-like parameter {key}",
                op.method
            );
            sample(spec);
        }
        // Writes never skip the plan check; reads never need confirmation.
        let expected = if star.contains(&op.method) {
            Confirm::Always
        } else if op.access.write {
            Confirm::IfHighRisk
        } else {
            Confirm::Never
        };
        assert_eq!(op.confirm, expected, "{}", op.method);
        if op.access.write {
            assert_ne!(
                Service::handler_kind(op.method),
                Some(HandlerKind::Read),
                "{} writes but is registered as a read handler",
                op.method
            );
        }
        validate(schema, &full_params(op.method))
            .unwrap_or_else(|e| panic!("{}: sample rejected: {e}", op.method));
        if schema["required"].as_array().unwrap().is_empty() {
            validate(schema, &json!({})).unwrap();
        }
    }
    let codes: BTreeSet<_> = Code::ALL.iter().map(|c| c.as_str()).collect();
    assert_eq!(codes.len(), Code::ALL.len());
    // Listing devices, recipients and adapter trust is about this machine, not the library.
    for method in ["device.list", "adapter.list", "layout.save_from_local"] {
        assert!(operation(method).unwrap().access.admin, "{method}");
    }
    // Takeover: read-only preview, then confirmed execute and revert.
    assert_eq!(
        operation("local.takeover_preview").unwrap().confirm,
        Confirm::Never
    );
    assert!(!operation("local.takeover_preview").unwrap().access.write);
}

#[test]
fn permissions_are_checked_before_anything_else() {
    let home = Home::new();
    let service = home.service();
    let read_only = Caller::mcp(Policy::READ_ONLY);
    let before = snapshot(home.path());
    for op in catalog() {
        let result = service.call(&read_only, op.method, full_params(op.method));
        let gated = op.access.write || op.access.network || op.access.admin;
        if gated {
            let e = result.unwrap_err();
            assert_eq!(e.code, "permission_denied", "{}", op.method);
        }
    }
    // Each flag is checked on its own.
    let write_only = Caller::cli_batch(Policy {
        write: true,
        network: false,
        admin: false,
    });
    assert_eq!(
        service
            .call(&write_only, "sync.run", json!({}))
            .unwrap_err()
            .code,
        "permission_denied"
    );
    assert_eq!(
        service
            .call(&write_only, "local.apply", json!({}))
            .unwrap_err()
            .code,
        "permission_denied"
    );
    assert_eq!(
        Service::available(&read_only)
            .iter()
            .map(|o| o.access)
            .filter(|a| a.write || a.network || a.admin)
            .count(),
        0
    );
    assert_eq!(snapshot(home.path()), before);
}

#[test]
fn confirmation_cannot_come_from_parameters() {
    let home = Home::new();
    let service = home.service();
    let forged = [
        ("confirmed", json!(true)),
        ("confirm_apply", json!(true)),
        ("local_confirmation", json!({"binding": "0".repeat(64)})),
        ("Approved", json!(true)),
        ("approval", json!("yes")),
    ];
    for (_, caller) in callers(Policy::FULL) {
        for op in catalog() {
            for (key, value) in &forged {
                let mut params = full_params(op.method);
                params[*key] = value.clone();
                let e = service.call(&caller, op.method, params).unwrap_err();
                assert_eq!(e.code, "invalid_params", "{} {key}", op.method);
                assert!(e.message.contains("confirmation"), "{e}");
            }
        }
        // Nested attempts are refused too.
        let e = service
            .call(
                &caller,
                "import.preview",
                json!({"agent": "claude-code", "root": "/x", "select": [{"confirmed": true}]}),
            )
            .unwrap_err();
        assert_eq!(e.code, "invalid_params");
    }
}

#[test]
fn always_confirm_operations_refuse_callers_without_a_confirmer() {
    let home = Home::new();
    let service = home.service();
    let always: Vec<_> = catalog()
        .iter()
        .filter(|o| o.confirm == Confirm::Always)
        .collect();
    assert!(always.len() >= 10);
    let before = snapshot(home.path());
    for (name, caller) in callers(Policy::FULL) {
        for op in &always {
            let e = service
                .call(&caller, op.method, full_params(op.method))
                .unwrap_err();
            if !caller.can_confirm() {
                assert_eq!(e.code, "needs_local_confirmation", "{name} {}", op.method);
            } else if !Service::implemented(op.method) {
                assert_eq!(e.code, "not_implemented", "{name} {}", op.method);
            } else {
                // The confirmer approved some other binding: prepare ran, commit did not.
                assert_ne!(e.code, "needs_local_confirmation", "{name} {}", op.method);
            }
        }
    }
    assert_eq!(snapshot(home.path()), before);
    for caller in [
        Caller::web(Policy::FULL),
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        assert!(!caller.can_confirm());
    }
}

fn binding(before: &str) -> ConfirmationBinding {
    ConfirmationBinding::new(
        "local.apply",
        vec!["claude-desk".into(), "claude-desk".into()],
        before,
        "target-version",
        "operations",
    )
}

#[test]
fn authorize_binds_confirmation_to_the_exact_plan() {
    let text = Effects::none();
    let mut script = Effects::none();
    script.push(
        EffectKind::DynamicCommand,
        Some("skills/x/SKILL.md".into()),
        "runs a command when loaded",
    );
    let mut unknown = Effects::none();
    unknown.push(EffectKind::Unknown, None, "adapter is read-only");
    assert_eq!(text.tier(), Tier::Auto);
    assert_eq!(script.tier(), Tier::Confirm);
    assert_eq!(unknown.tier(), Tier::Pause);

    let b = binding("a");
    assert_eq!(b.scope, vec!["claude-desk".to_string()]);
    let summary = vec!["1 file".to_string()];

    // Plain text needs nobody, even from MCP.
    let mcp = Caller::mcp(Policy::FULL);
    assert!(authorize(Confirm::IfHighRisk, &mcp, &b, &text, &summary)
        .unwrap()
        .is_none());
    // High risk from a caller without a confirmer: needs_local_confirmation with the digest.
    let e = authorize(Confirm::IfHighRisk, &mcp, &b, &script, &summary).unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    assert_eq!(e.details.as_ref().unwrap()["binding"], b.digest().unwrap());
    // Always-confirm even without effects.
    let e = authorize(Confirm::Always, &mcp, &b, &text, &summary).unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    // Undetermined effects cannot be confirmed by anyone.
    let app = Caller::app(Policy::FULL, Box::new(approved(b.digest().unwrap())));
    let e = authorize(Confirm::IfHighRisk, &app, &b, &unknown, &summary).unwrap_err();
    assert_eq!(e.code, "blocked");
    // An approval of exactly this binding passes and is bound to it.
    let ok = authorize(Confirm::IfHighRisk, &app, &b, &script, &summary)
        .unwrap()
        .unwrap();
    assert_eq!(ok.binding(), b.digest().unwrap());
    // Any change in old content, version, ops or scope makes the approval stale.
    for changed in [
        binding("b"),
        ConfirmationBinding::new(
            "local.apply",
            vec!["claude-desk".into()],
            "a",
            "v2",
            "operations",
        ),
        ConfirmationBinding::new(
            "local.apply",
            vec!["claude-desk".into()],
            "a",
            "target-version",
            "other",
        ),
        ConfirmationBinding::new(
            "local.apply",
            vec!["codex".into()],
            "a",
            "target-version",
            "operations",
        ),
        ConfirmationBinding::new(
            "layout.select",
            vec!["claude-desk".into()],
            "a",
            "target-version",
            "operations",
        ),
    ] {
        assert_ne!(changed.digest().unwrap(), b.digest().unwrap());
        let e = authorize(Confirm::IfHighRisk, &app, &changed, &script, &summary).unwrap_err();
        assert_eq!(e.code, "confirmation_stale");
    }
    // Declines are reported, and the confirmer is not consulted for plain text.
    let declining = Caller::cli_interactive(
        Policy::FULL,
        Box::new(Counting(Decision::Decline, AtomicUsize::new(0))),
    );
    assert_eq!(
        authorize(Confirm::IfHighRisk, &declining, &b, &script, &summary)
            .unwrap_err()
            .code,
        "confirmation_declined"
    );
    let counter = std::sync::Arc::new(Counting(Decision::Approve, AtomicUsize::new(0)));
    struct Shared(std::sync::Arc<Counting>);
    impl LocalConfirmer for Shared {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            self.0.confirm(r)
        }
    }
    let cli = Caller::cli_interactive(Policy::FULL, Box::new(Shared(counter.clone())));
    assert!(authorize(Confirm::IfHighRisk, &cli, &b, &text, &summary)
        .unwrap()
        .is_none());
    assert_eq!(counter.1.load(Ordering::SeqCst), 0);
    authorize(Confirm::IfHighRisk, &cli, &b, &script, &summary).unwrap();
    assert_eq!(counter.1.load(Ordering::SeqCst), 1);
}

#[test]
fn unimplemented_operations_have_no_side_effects_and_leave_legacy_sentinels() {
    let home = Home::new();
    let before = snapshot(home.path());
    let service = home.service();
    let mut checked = 0;
    let inert = catalog()
        .iter()
        .filter(|o| Service::handler_kind(o.method) != Some(HandlerKind::Mutate))
        .count();
    assert!(inert > 0);
    for policy in [Policy::FULL, Policy::READ_ONLY] {
        for (name, caller) in callers(policy) {
            for op in catalog() {
                let kind = Service::handler_kind(op.method);
                if kind == Some(HandlerKind::Mutate) {
                    continue; // implemented mutations are tested by their owners
                }
                let result = service.call(&caller, op.method, full_params(op.method));
                match kind {
                    None => {
                        let e = result.unwrap_err();
                        assert!(
                            [
                                "not_implemented",
                                "needs_local_confirmation",
                                "permission_denied"
                            ]
                            .contains(&e.code.as_str()),
                            "{name} {}: {e}",
                            op.method
                        );
                        if e.code == "not_implemented" {
                            assert_eq!(e.details.as_ref().unwrap()["owner"], op.owner);
                        }
                    }
                    Some(_) => {
                        // Read handlers may fail on missing state but never write.
                    }
                }
                checked += 1;
            }
            // Unknown and malformed calls are just as inert.
            assert_eq!(
                service
                    .call(&caller, "entity.create", json!({}))
                    .unwrap_err()
                    .code,
                "unknown_method"
            );
        }
    }
    // Every non-mutating operation, for 6 callers and 2 policies; registered mutations are
    // exercised through `call_with` below and by their owners.
    assert_eq!(checked, inert * 6 * 2);
    assert_eq!(
        snapshot(home.path()),
        before,
        "an unimplemented branch wrote something"
    );
    assert!(!home.path().join(".config").exists());
}

#[test]
fn legacy_directories_are_refused() {
    let home = Home::new();
    let h = home.path();
    let legacy = LegacyDirs::new(h, Some(&home.data_dir));
    for config in [
        h.join(".continuo"),
        h.join(".continuo/v2"),
        h.join(".config/../.continuo/x"),
        home.data_dir.join("config"),
        h.to_path_buf(),
    ] {
        let e = ServiceEnv::with_paths(h.to_path_buf(), LocalPaths::new(&config), legacy.clone())
            .unwrap_err();
        assert_eq!(e.code, "legacy_path_refused", "{}", config.display());
    }
    let env = ServiceEnv::new(h.to_path_buf(), legacy).unwrap();
    // HOME is kept in its physical form (the temporary directory may be reached through a link).
    assert_eq!(
        env.paths().config_dir(),
        h.canonicalize().unwrap().join(".config/continuo")
    );
    assert_eq!(
        env.check_path(&h.join(".continuo/../.continuo"))
            .unwrap_err()
            .code,
        "legacy_path_refused"
    );
    assert_eq!(
        env.check_path(Path::new("relative")).unwrap_err().code,
        "out_of_scope"
    );
    env.check_path(&h.join("continuo-home")).unwrap();
    assert!(ServiceEnv::new(PathBuf::from("relative"), LegacyDirs::new(h, None)).is_err());
    // Constructing the environment touched nothing.
    assert!(!h.join(".config").exists());
}

#[test]
fn interfaces_get_identical_results() {
    let home = Home::new();
    let service = home.service();
    let mut versions = BTreeSet::new();
    for (_, caller) in callers(Policy::READ_ONLY) {
        let v = service.call(&caller, "system.version", json!({})).unwrap();
        let parsed: Version = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(parsed.api_version, "2");
        assert_eq!(parsed.format, 1);
        // This test build carries the device-owner test double and says so (recheck F6).
        assert_eq!(parsed.owner_auth, "test-double");
        versions.insert(v.to_string());
    }
    assert_eq!(versions.len(), 1);
    for policy in [Policy::READ_ONLY, Policy::FULL] {
        let described: BTreeSet<_> = callers(policy)
            .iter()
            .map(|(_, c)| {
                service
                    .call(c, "system.describe", json!({}))
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(described.len(), 1, "describe differs by origin");
        let d: Describe = serde_json::from_str(described.iter().next().unwrap()).unwrap();
        assert_eq!(
            d.operations.len(),
            Service::available(&Caller::mcp(policy)).len()
        );
        let describe = d
            .operations
            .iter()
            .find(|o| o.method == "system.describe")
            .unwrap();
        assert!(describe.implemented);
        assert_eq!(describe.tool, "continuo_system_describe");
    }
    let full: Describe = serde_json::from_value(
        service
            .call(&Caller::mcp(Policy::FULL), "system.describe", json!({}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(full.operations.len(), catalog().len());
    let grant = full
        .operations
        .iter()
        .find(|o| o.method == "secret.grant")
        .unwrap();
    assert_eq!(grant.confirm, "always");
    assert_eq!(
        envelope(Err(Code::Busy.err("x"))),
        json!({"api_version": "2", "ok": false, "error": {"code": "busy", "message": "x"}})
    );
    assert_eq!(
        envelope(Ok(json!(1))),
        json!({"api_version": "2", "ok": true, "data": 1})
    );
}

#[test]
fn schema_validation_rejects_malformed_input() {
    let home = Home::new();
    let service = home.service();
    let caller = Caller::app(Policy::FULL, Box::new(approved("x")));
    for (method, params) in [
        ("import.preview", json!({"agent": "claude-code"})),
        (
            "import.preview",
            json!({"agent": "Claude Code", "root": "/x"}),
        ),
        (
            "import.preview",
            json!({"agent": "claude-code", "root": ""}),
        ),
        (
            "import.preview",
            json!({"agent": "claude-code", "root": "/x", "select": []}),
        ),
        (
            "import.preview",
            json!({"agent": "claude-code", "root": "/x", "select": ["a", "a"]}),
        ),
        (
            "import.commit",
            json!({"agent": "claude-code", "root": "/x", "preview": "ABC"}),
        ),
        ("local.apply", json!({"plan": "0".repeat(63)})),
        ("local.apply", json!({"extra": 1})),
        (
            "local.reclaim",
            json!({"target": "t", "path": "/p", "action": "delete"}),
        ),
        ("device.confirm_recipient", json!({"generation": 0})),
        ("system.version", json!([])),
    ] {
        let e = service.call(&caller, method, params.clone()).unwrap_err();
        assert_eq!(e.code, "invalid_params", "{method} {params}");
    }
    let big = json!({"agent": "claude-code", "root": "x".repeat(1024 * 1024)});
    assert_eq!(
        service
            .call(&caller, "import.preview", big)
            .unwrap_err()
            .code,
        "input_too_large"
    );
}

#[test]
fn scoped_view_stays_inside_roots() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let outside = dir.path().join("outside");
    fs::create_dir_all(root.join("skills")).unwrap();
    fs::create_dir_all(root.join("sessions")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(root.join("CLAUDE.md"), b"hello").unwrap();
    fs::write(root.join("run.sh"), b"#!/bin/sh\n").unwrap();
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("sessions/s1"), b"private").unwrap();
    fs::write(outside.join("secret"), b"nope").unwrap();
    symlink(&outside, root.join("escape")).unwrap();
    symlink(outside.join("secret"), root.join("skills/leak")).unwrap();
    symlink("../CLAUDE.md", root.join("skills/inside")).unwrap();
    fs::write(root.join("big"), vec![b'x'; 2048]).unwrap();
    let before = snapshot(dir.path());

    let scope = PathScope::new(&root).tree("").exclude("sessions");
    let view = ScopedView::new(&[scope]).unwrap().with_limit(1024);
    assert_eq!(
        view.read(&root.join("CLAUDE.md")).unwrap().unwrap(),
        b"hello"
    );
    assert_eq!(
        view.read(&root.join("skills/inside")).unwrap().unwrap(),
        b"hello"
    );
    assert!(view.read(&root.join("missing")).unwrap().is_none());
    for refused in [
        outside.join("secret"),
        root.join("escape/secret"),
        root.join("skills/leak"),
        root.join("skills/../../outside/secret"),
        root.join("sessions/s1"),
        PathBuf::from("CLAUDE.md"),
    ] {
        let e = view.read(&refused).unwrap_err();
        assert_eq!(e.code, "out_of_scope", "{}", refused.display());
    }
    assert_eq!(view.read(&root.join("big")).unwrap_err().code, "too_large");
    assert_eq!(
        view.list(&root.join("escape")).unwrap_err().code,
        "out_of_scope"
    );
    assert_eq!(
        view.stat(&root.join("escape/secret")).unwrap_err().code,
        "out_of_scope"
    );
    // A link is reported as a link, not followed.
    let link = view.stat(&root.join("skills/leak")).unwrap().unwrap();
    assert_eq!(link.kind, NodeKind::Symlink);
    assert_eq!(link.link.unwrap(), outside.join("secret"));
    let script = view.stat(&root.join("run.sh")).unwrap().unwrap();
    assert!(script.executable && script.kind == NodeKind::File);
    assert_eq!(script.mode, 0o755);
    // Excluded names are not even listed.
    assert_eq!(
        view.list(&root).unwrap(),
        ["CLAUDE.md", "big", "escape", "run.sh", "skills"]
    );
    assert!(view.list(&root.join("nothing")).unwrap().is_empty());
    // A root that does not exist yet simply has nothing in it.
    let later = ScopedView::new(&[PathScope::new(dir.path().join("later")).tree("")]).unwrap();
    assert!(later.read(&dir.path().join("later/x")).unwrap().is_none());
    // Crossing into another root needs a scope for it: the person's explicit choice.
    let both = ScopedView::new(&[
        PathScope::new(&root).tree("skills"),
        PathScope::new(&outside).file("secret"),
    ])
    .unwrap();
    assert_eq!(
        both.read(&root.join("skills/leak")).unwrap().unwrap(),
        b"nope"
    );
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn scoped_view_single_file_root_never_widens_to_its_link_target() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join(".claude");
    let hub = dir.path().join("hub");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&hub).unwrap();
    fs::write(hub.join("CLAUDE.md"), b"shared rules").unwrap();
    fs::write(hub.join("other.md"), b"not declared").unwrap();
    symlink(hub.join("CLAUDE.md"), root.join("CLAUDE.md")).unwrap();
    symlink(root.join("gone.md"), root.join("dangling.md")).unwrap();
    let scope = PathScope::new(&root).file("CLAUDE.md").file("dangling.md");
    let view = ScopedView::new(&[scope.clone()]).unwrap();
    // The declared file is a link to another tool's directory: reported, not read.
    let stat = view.stat(&root.join("CLAUDE.md")).unwrap().unwrap();
    assert_eq!(stat.kind, NodeKind::Symlink);
    assert_eq!(
        view.read(&root.join("CLAUDE.md")).unwrap_err().code,
        "out_of_scope"
    );
    for path in [hub.join("CLAUDE.md"), hub.join("other.md")] {
        assert_eq!(view.read(&path).unwrap_err().code, "out_of_scope");
    }
    // Undeclared siblings are out of scope; the root itself may be stat'ed, not listed.
    assert_eq!(
        view.read(&root.join("settings.json")).unwrap_err().code,
        "out_of_scope"
    );
    assert_eq!(view.stat(&root).unwrap().unwrap().kind, NodeKind::Dir);
    assert_eq!(view.list(&root).unwrap_err().code, "out_of_scope");
    // A dangling link inside the scope is a link that leads nowhere, not an error.
    assert_eq!(
        view.stat(&root.join("dangling.md")).unwrap().unwrap().kind,
        NodeKind::Symlink
    );
    assert_eq!(
        view.read(&root.join("dangling.md")).unwrap_err().code,
        "out_of_scope"
    );
    // With the source chosen explicitly, the link is followed.
    let chosen = ScopedView::new(&[scope, PathScope::new(&hub).file("CLAUDE.md")]).unwrap();
    assert_eq!(
        chosen.read(&root.join("CLAUDE.md")).unwrap().unwrap(),
        b"shared rules"
    );
    assert_eq!(
        chosen.read(&hub.join("other.md")).unwrap_err().code,
        "out_of_scope"
    );
}

#[test]
fn scoped_view_keeps_the_root_it_was_built_with() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let outside = dir.path().join("outside");
    fs::create_dir_all(root.join("notes")).unwrap();
    fs::create_dir_all(outside.join("notes")).unwrap();
    fs::write(root.join("notes/a.md"), b"original").unwrap();
    fs::write(outside.join("notes/a.md"), b"redirected").unwrap();
    let view = ScopedView::new(&[PathScope::new(&root).tree("notes")]).unwrap();
    // Swap the root for a link after the view was built: reads stay on the original directory.
    fs::rename(&root, dir.path().join("moved")).unwrap();
    symlink(&outside, &root).unwrap();
    assert_eq!(
        view.read(&root.join("notes/a.md")).unwrap().unwrap(),
        b"original"
    );
    // Swap a directory inside the root for a link: refused, not followed.
    let moved = dir.path().join("moved");
    fs::rename(moved.join("notes"), moved.join("old-notes")).unwrap();
    symlink(outside.join("notes"), moved.join("notes")).unwrap();
    assert_eq!(
        view.read(&root.join("notes/a.md")).unwrap_err().code,
        "out_of_scope"
    );
}

#[test]
fn suspected_credentials_never_leave_the_host() {
    let token = format!("ghp_{}", "A1b2C3d4".repeat(5));
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("CLAUDE.md"), format!("use {token}\n")).unwrap();
    let view = ScopedView::new(&[PathScope::new(dir.path()).file("CLAUDE.md")]).unwrap();
    let e = view.read(&dir.path().join("CLAUDE.md")).unwrap_err();
    assert_eq!(e.code, "blocked");
    assert!(!serde_json::to_string(&e).unwrap().contains(&token));
    let memory = MemoryView::new().file("/h/CLAUDE.md", format!("key {token}"));
    assert_eq!(
        memory.read(Path::new("/h/CLAUDE.md")).unwrap_err().code,
        "blocked"
    );
    // Shapes, not words: ordinary prose passes.
    for clean in [
        "task-runner and desk-lamp",
        "Bearer short",
        "-----BEGIN NOTES-----",
    ] {
        assert!(redact::suspect(clean.as_bytes()).is_none(), "{clean}");
    }
    for leaked in [
        token.clone(),
        format!("sk-ant-{}", "x".repeat(30)),
        "AKIAABCDEFGHIJKLMNOP".to_string(),
        format!("Authorization: Bearer {}", "t".repeat(32)),
        "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----".into(),
    ] {
        assert!(redact::suspect(leaked.as_bytes()).is_some(), "{leaked}");
        assert!(
            !redact::redact(&leaked).contains(&leaked[8..20]),
            "{leaked}"
        );
    }
    // Parameter names and values are never echoed by validation or the confirmation filter.
    let home = Home::new();
    let service = home.service();
    let caller = Caller::mcp(Policy::FULL);
    for params in [
        json!({"agent": "claude-code", "root": "/x", (token.as_str()): 1}),
        json!({"agent": "claude-code", "root": "/x", (format!("confirm_{token}")): 1}),
        json!({"agent": token, "root": "/x"}),
    ] {
        let e = service.call(&caller, "import.preview", params).unwrap_err();
        assert_eq!(e.code, "invalid_params");
        let shown = envelope(Err(e)).to_string();
        assert!(!shown.contains(&token), "{shown}");
    }
    // Confirmation prompts are redacted.
    struct Capture(std::sync::Mutex<Vec<ConfirmationRequest>>);
    impl LocalConfirmer for Capture {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            self.0.lock().unwrap().push(request.clone());
            Decision::Decline
        }
    }
    let seen = std::sync::Arc::new(Capture(Default::default()));
    struct Shared(std::sync::Arc<Capture>);
    impl LocalConfirmer for Shared {
        fn confirm(&self, request: &ConfirmationRequest) -> Decision {
            self.0.confirm(request)
        }
    }
    let app = Caller::app(Policy::FULL, Box::new(Shared(seen.clone())));
    let mut effects = Effects::none();
    effects.push(EffectKind::DynamicCommand, None, format!("runs {token}"));
    let _ = authorize(
        Confirm::IfHighRisk,
        &app,
        &binding("a"),
        &effects,
        &[format!("writes {token}")],
    );
    let shown = serde_json::to_string(&*seen.0.lock().unwrap()).unwrap();
    assert!(
        shown.contains("[redacted]") && !shown.contains(&token),
        "{shown}"
    );
}

#[test]
fn memory_view_supports_pure_adapter_tests() {
    let view = MemoryView::new()
        .file("/h/.claude/CLAUDE.md", "# rules\n")
        .executable("/h/.claude/skills/x/run.sh", "#!/bin/sh\n")
        .symlink("/h/.claude/skills/y", "x");
    assert_eq!(
        view.read(Path::new("/h/.claude/CLAUDE.md"))
            .unwrap()
            .unwrap(),
        b"# rules\n"
    );
    assert_eq!(
        view.list(Path::new("/h/.claude/skills")).unwrap(),
        ["x", "y"]
    );
    assert_eq!(
        view.stat(Path::new("/h/.claude/skills/y"))
            .unwrap()
            .unwrap()
            .kind,
        NodeKind::Symlink
    );
    assert_eq!(
        view.stat(Path::new("/h/.claude/skills"))
            .unwrap()
            .unwrap()
            .kind,
        NodeKind::Dir
    );
    let script = view
        .stat(Path::new("/h/.claude/skills/x/run.sh"))
        .unwrap()
        .unwrap();
    assert!(script.executable);
    assert_eq!(script.mode, 0o755);
    assert_eq!(
        view.read(Path::new("/h/../etc")).unwrap_err().code,
        "out_of_scope"
    );
}

fn plan(root: &Path, ops: Vec<FileOp>) -> Plan {
    let _ = root;
    Plan {
        target: "claude-desk".into(),
        agent: "claude-code".into(),
        ops: ops.into_iter().map(PlanOp::from).collect(),
        effects: Effects::none(),
        degradations: vec![],
        budget: Default::default(),
        manual_steps: vec![],
    }
}

fn whole(path: PathBuf, content: &[u8], executable: bool, private: bool) -> FileOp {
    FileOp::WholeFile {
        path,
        content: content.to_vec(),
        executable,
        private,
    }
}

#[test]
fn changeset_materializes_plans_and_detects_noops() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("cc");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("keep.md"), b"same").unwrap();
    fs::set_permissions(root.join("keep.md"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(root.join("token.env"), b"old").unwrap();
    fs::set_permissions(root.join("token.env"), fs::Permissions::from_mode(0o600)).unwrap();
    let scope = [PathScope::new(&root).tree("")];
    let view = ScopedView::new(&scope).unwrap();
    let p = plan(
        &root,
        vec![
            whole(root.join("keep.md"), b"same", false, false),
            whole(root.join("new.md"), b"new", true, false),
            FileOp::Symlink {
                path: root.join("link"),
                target: PathBuf::from("keep.md"),
            },
            FileOp::Remove {
                path: root.join("absent"),
            },
            whole(root.join("token.env"), b"new", false, false),
        ],
    );
    let set = transforms::changeset(&p, &scope, &view).unwrap();
    assert_eq!(set.changes.len(), 5);
    assert!(set.changes[0].is_noop());
    assert!(set.changes[3].is_noop());
    assert_eq!(set.effective().count(), 3);
    // Modes: new files 0644/0755, existing files keep their bits (0600 stays 0600).
    assert_eq!(set.changes[1].after.as_ref().unwrap().mode(), Some(0o755));
    assert_eq!(set.changes[4].after.as_ref().unwrap().mode(), Some(0o600));
    // One whole-node fragment per path, read by the plan's target.
    for c in &set.changes {
        assert_eq!(c.fragments.len(), 1);
        assert_eq!(c.fragments[0].readers, ["claude-desk"]);
        assert_eq!(
            c.fragments[0].sha256,
            c.after.as_ref().map(NodeState::sha256)
        );
    }
    assert_eq!(
        set.digest().unwrap(),
        transforms::changeset(&p, &scope, &view)
            .unwrap()
            .digest()
            .unwrap()
    );
    // A plan written into its own view's future state is a no-op: the basis of "③ zero writes".
    let applied = Changeset {
        changes: set
            .changes
            .iter()
            .map(|c| FileChange {
                before: c.after.clone(),
                ..c.clone()
            })
            .collect(),
        reverts: None,
        links: Vec::new(),
    };
    assert!(applied.is_noop());
    // Paths outside the write scope never reach the writer, even inside the read view.
    let narrow = [PathScope::new(&root).file("keep.md")];
    assert_eq!(
        transforms::changeset(&p, &narrow, &view).unwrap_err().code,
        "out_of_scope"
    );
    let escape = plan(
        &root,
        vec![whole(dir.path().join("elsewhere.md"), b"", false, false)],
    );
    assert_eq!(
        transforms::changeset(&escape, &scope, &view)
            .unwrap_err()
            .code,
        "out_of_scope"
    );
    // A whole-node op cannot share its path; two ops on one region are refused.
    let mut twice = p.clone();
    twice.ops.push(twice.ops[0].clone());
    assert_eq!(
        transforms::changeset(&twice, &scope, &view)
            .unwrap_err()
            .code,
        "blocked"
    );
    let block = |body: &str| FileOp::MarkedBlock {
        path: root.join("CLAUDE.md"),
        start: "<!-- a -->".into(),
        end: "<!-- /a -->".into(),
        body: Some(body.into()),
    };
    let same_region = plan(&root, vec![block("x"), block("y")]);
    assert_eq!(
        transforms::changeset(&same_region, &scope, &view)
            .unwrap_err()
            .code,
        "blocked"
    );
    let mut blocked = p.clone();
    blocked
        .degradations
        .push(continuo_core::v2::contract::Degradation {
            item: "x".into(),
            support: continuo_core::v2::contract::Support::Blocked,
            reason: "unsupported".into(),
        });
    assert_eq!(
        transforms::changeset(&blocked, &scope, &view)
            .unwrap_err()
            .code,
        "blocked"
    );
    // Node digests cover mode and kind.
    let plain = NodeState::file(b"x".to_vec());
    let private = NodeState::file_mode(b"x".to_vec(), 0o600);
    let exec = NodeState::file_mode(b"x".to_vec(), 0o755);
    assert_ne!(plain.sha256(), exec.sha256());
    assert_ne!(plain.sha256(), private.sha256());
    assert_ne!(NodeState::Dir.sha256(), plain.sha256());
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        2,
        "materializing wrote files"
    );
}

#[test]
fn modes_follow_the_plan_and_the_existing_file() {
    use continuo_core::v2::adapter::transforms::materialize;
    let at = |mode| NodeState::file_mode(b"old".to_vec(), mode);
    let mode = |op: FileOp, current: Option<NodeState>| {
        materialize(&op, current.as_ref())
            .unwrap()
            .unwrap()
            .mode()
            .unwrap()
    };
    let p = PathBuf::from("/h/x");
    assert_eq!(mode(whole(p.clone(), b"n", false, false), None), 0o644);
    assert_eq!(mode(whole(p.clone(), b"n", true, false), None), 0o755);
    assert_eq!(mode(whole(p.clone(), b"n", false, true), None), 0o600);
    assert_eq!(mode(whole(p.clone(), b"n", true, true), None), 0o700);
    assert_eq!(
        mode(whole(p.clone(), b"n", false, false), Some(at(0o600))),
        0o600
    );
    assert_eq!(
        mode(whole(p.clone(), b"n", true, false), Some(at(0o600))),
        0o700
    );
    assert_eq!(
        mode(whole(p.clone(), b"n", false, false), Some(at(0o755))),
        0o644
    );
    assert_eq!(
        mode(whole(p.clone(), b"n", false, true), Some(at(0o644))),
        0o600
    );
}

#[test]
fn link_targets_compare_by_raw_bytes_and_never_panic() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let a = NodeState::Symlink {
        target: PathBuf::from("demo"),
    };
    let b = NodeState::Symlink {
        target: PathBuf::from("demo/"),
    };
    assert_eq!(PathBuf::from("demo"), PathBuf::from("demo/"));
    assert_ne!(a, b, "a respelled target is a real change");
    let change = FileChange {
        path: "/h/link".into(),
        before: Some(a.clone()),
        after: Some(b),
        fragments: vec![],
    };
    assert!(!change.is_noop());
    // A target that is not UTF-8 makes the digest fail instead of panicking.
    let odd = PathBuf::from(OsStr::from_bytes(b"x\xff"));
    let bad = Changeset {
        changes: vec![FileChange {
            path: "/h/link".into(),
            before: None,
            after: Some(NodeState::Symlink {
                target: odd.clone(),
            }),
            fragments: vec![],
        }],
        reverts: None,
        links: Vec::new(),
    };
    assert!(bad.digest().is_err());
    // The materializer refuses such paths and targets up front.
    let dir = tempfile::tempdir().unwrap();
    let scope = [PathScope::new(dir.path()).tree("")];
    let view = ScopedView::new(&scope).unwrap();
    for op in [
        FileOp::Symlink {
            path: dir.path().join("l"),
            target: odd.clone(),
        },
        whole(
            dir.path().join(OsStr::from_bytes(b"f\xff")),
            b"",
            false,
            false,
        ),
    ] {
        let e = transforms::changeset(&plan(dir.path(), vec![op]), &scope, &view).unwrap_err();
        assert_eq!(e.code, "out_of_scope");
    }
}

#[test]
fn host_derives_effects_from_the_final_diff() {
    let file = |mode| Some(NodeState::file_mode(b"x".to_vec(), mode));
    let fragment = |readers: &[&str]| Fragment {
        locator: Some("<!-- continuo:start -->".into()),
        sources: vec![FragmentSource {
            kind: EntryKind::Note,
            id: "rules".into(),
            layer: Layer::Common,
            sha256: sha256_hex(b"rules"),
        }],
        readers: readers.iter().map(|r| r.to_string()).collect(),
        sha256: Some(sha256_hex(b"body")),
        mode: None,
    };
    let set = Changeset {
        changes: vec![
            FileChange {
                path: "/h/gone".into(),
                before: file(0o644),
                after: None,
                fragments: vec![],
            },
            FileChange {
                path: "/h/run.sh".into(),
                before: None,
                after: Some(NodeState::file_mode(b"#!/bin/sh".to_vec(), 0o755)),
                fragments: vec![],
            },
            FileChange {
                path: "/h/token".into(),
                before: file(0o600),
                after: Some(NodeState::file_mode(b"y".to_vec(), 0o644)),
                fragments: vec![],
            },
            FileChange {
                path: "/h/CLAUDE.md".into(),
                before: file(0o644),
                after: file(0o644),
                fragments: vec![fragment(&["claude-desk", "claude-work"])],
            },
            FileChange {
                path: "/h/shared".into(),
                before: Some(NodeState::file_mode(b"x".to_vec(), 0o640)),
                after: Some(NodeState::file_mode(b"y".to_vec(), 0o660)),
                fragments: vec![],
            },
            FileChange {
                path: "/h/group".into(),
                before: Some(NodeState::file_mode(b"x".to_vec(), 0o640)),
                after: Some(NodeState::file_mode(b"y".to_vec(), 0o644)),
                fragments: vec![],
            },
            FileChange {
                path: "/h/open".into(),
                before: file(0o644),
                after: Some(NodeState::file_mode(b"y".to_vec(), 0o666)),
                fragments: vec![],
            },
        ],
        reverts: None,
        links: Vec::new(),
    };
    let dir = |path: &str, before, after| FileChange {
        path: path.into(),
        before: Some(NodeState::DirMode { mode: before }),
        after: Some(NodeState::DirMode { mode: after }),
        fragments: vec![],
    };
    let mut set = set;
    set.changes.extend([
        dir("/h/private-dir", 0o700, 0o755),
        dir("/h/group-dir", 0o750, 0o770),
        dir("/h/open-dir", 0o750, 0o755),
        dir("/h/closed-dir", 0o755, 0o700),
    ]);
    let mut owned = Ownership::new();
    owned.insert("/h/CLAUDE.md".into(), vec![fragment(&["claude-desk"])]);
    let kinds: BTreeSet<_> = transforms::derive_effects(&set, &owned)
        .0
        .into_iter()
        .map(|e| (e.kind, e.path.unwrap()))
        .collect();
    for expected in [
        (EffectKind::Deletion, "/h/gone"),
        (EffectKind::ExecutableBit, "/h/run.sh"),
        (EffectKind::ExecutableContent, "/h/run.sh"),
        (EffectKind::VisibilityExpansion, "/h/token"),
        (EffectKind::VisibilityExpansion, "/h/CLAUDE.md"),
        (EffectKind::VisibilityExpansion, "/h/shared"),
        // Review B M3 recheck F4: opening a file only its owner could read (where credentials
        // live) needs the device owner, and so does letting everybody read or change one the
        // group already shared (N2); widening it for that group only needs presence.
        (EffectKind::SecretDestination, "/h/token"),
        (EffectKind::SecretDestination, "/h/group"),
        (EffectKind::SecretDestination, "/h/open"),
        // What is in a directory is behind its permissions too.
        (EffectKind::VisibilityExpansion, "/h/private-dir"),
        (EffectKind::SecretDestination, "/h/private-dir"),
        (EffectKind::VisibilityExpansion, "/h/group-dir"),
        (EffectKind::VisibilityExpansion, "/h/open-dir"),
        (EffectKind::SecretDestination, "/h/open-dir"),
    ] {
        assert!(
            kinds.contains(&(expected.0, expected.1.to_string())),
            "{expected:?} in {kinds:?}"
        );
    }
    let graded = |path: &str| {
        let only = Changeset {
            changes: set
                .changes
                .iter()
                .filter(|c| c.path == Path::new(path))
                .cloned()
                .collect(),
            reverts: None,
            links: Vec::new(),
        };
        transforms::derive_effects(&only, &Ownership::new()).assurance()
    };
    assert_eq!(graded("/h/token"), Assurance::Owner);
    assert_eq!(graded("/h/group"), Assurance::Owner);
    assert_eq!(graded("/h/open"), Assurance::Owner);
    assert_eq!(graded("/h/shared"), Assurance::Presence);
    assert_eq!(graded("/h/private-dir"), Assurance::Owner);
    assert_eq!(graded("/h/open-dir"), Assurance::Owner);
    assert_eq!(graded("/h/group-dir"), Assurance::Presence);
    assert!(!kinds.iter().any(|(_, path)| path == "/h/closed-dir"));
    // Ownership-only change: bytes equal, readers differ.
    assert!(set.changes[3].is_noop());
    assert!(set.ownership_changed(&owned));
    let mut now = owned.clone();
    for c in &set.changes {
        now.insert(c.path.clone(), c.fragments.clone());
    }
    assert!(!set.ownership_changed(&now));
    assert!(transforms::derive_effects(&set, &now)
        .0
        .iter()
        .all(|e| e.path.as_deref() != Some("/h/CLAUDE.md")));
    // What the person had there is on record for nobody: the one it is taken over for is not
    // told as one more reader, two are.
    let wider = |readers: &[&str]| {
        let (mut had, mut set) = (now.clone(), set.clone());
        let c = &mut set.changes[3];
        for f in had.get_mut(&c.path).unwrap() {
            f.readers.clear();
        }
        for f in &mut c.fragments {
            f.readers = readers.iter().map(|r| r.to_string()).collect();
        }
        let path = c.path.to_str().map(str::to_owned);
        let effects = transforms::derive_effects(&set, &had).0;
        effects.iter().any(|e| e.path == path)
    };
    assert!(!wider(&["work"]));
    assert!(wider(&["personal", "work"]));
    // Effects are required on the wire: a plan or item without them does not decode.
    let mut wire = serde_json::to_value(plan(
        Path::new("/h"),
        vec![FileOp::Remove {
            path: "/h/gone".into(),
        }],
    ))
    .unwrap();
    wire.as_object_mut().unwrap().remove("effects");
    assert!(serde_json::from_value::<Plan>(wire).is_err());
}

static PREPARED: AtomicUsize = AtomicUsize::new(0);
static DRIFTING: AtomicUsize = AtomicUsize::new(0);

fn stable_prepare(_: &Ctx, _: &Value) -> continuo_core::Result<Prepared> {
    PREPARED.fetch_add(1, Ordering::SeqCst);
    let mut effects = Effects::none();
    effects.push(
        EffectKind::ExecutableContent,
        Some("/h/run.sh".into()),
        "script",
    );
    Ok(Prepared {
        binding: ConfirmationBinding::new("local.apply", vec!["t".into()], "b", "v", "o"),
        effects,
        summary: vec!["1 file".into()],
        details: Vec::new(),
        state: Box::new(7u32),
    })
}

fn drifting_prepare(_: &Ctx, _: &Value) -> continuo_core::Result<Prepared> {
    let n = DRIFTING.fetch_add(1, Ordering::SeqCst);
    Ok(Prepared {
        binding: ConfirmationBinding::new(
            "local.apply",
            vec!["t".into()],
            format!("b{n}"),
            "v",
            "o",
        ),
        effects: Effects::none(),
        summary: vec![],
        details: Vec::new(),
        state: Box::new(()),
    })
}

fn locked_commit(
    ctx: &Ctx,
    tx: Tx,
    prepared: Prepared,
    confirmation: Option<continuo_core::v2::contract::Confirmation>,
) -> continuo_core::Result<Value> {
    // The lock is held for the whole commit; nobody else can take it.
    assert_eq!(ctx.env.lock().unwrap_err().code, "busy");
    assert_eq!(
        tx.writer.action,
        continuo_core::v2::contract::Recovery::None
    );
    assert!(tx.lock.paths() == ctx.env.paths());
    Ok(json!({
        "state": *prepared.state.downcast::<u32>().unwrap_or(Box::new(0)),
        "confirmed": confirmation.map(|c| c.binding().to_owned()),
    }))
}

#[test]
fn mutations_are_prepared_again_under_the_lock() {
    let home = Home::new();
    let service = home.service();
    let digest = ConfirmationBinding::new("local.apply", vec!["t".into()], "b", "v", "o")
        .digest()
        .unwrap();
    // Approved binding, same plan under the lock: commit runs with the proof.
    let app = Caller::app(Policy::FULL, Box::new(approved(digest.clone())));
    let mutate = || Handler::Mutate {
        prepare: stable_prepare,
        commit: locked_commit,
    };
    let out = service
        .call_with(&app, "local.apply", json!({}), mutate())
        .unwrap();
    assert_eq!(out, json!({"state": 7, "confirmed": digest}));
    assert_eq!(
        PREPARED.load(Ordering::SeqCst),
        2,
        "prepare runs before and under the lock"
    );
    // High risk from MCP stops before the lock is ever taken.
    let e = service
        .call_with(
            &Caller::mcp(Policy::FULL),
            "local.apply",
            json!({}),
            mutate(),
        )
        .unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    // A plan that changes between the two runs never commits.
    let drift = || Handler::Mutate {
        prepare: drifting_prepare,
        commit: locked_commit,
    };
    let e = service
        .call_with(
            &Caller::mcp(Policy::FULL),
            "local.apply",
            json!({}),
            drift(),
        )
        .unwrap_err();
    assert_eq!(e.code, "plan_changed");
    struct Always;
    impl LocalConfirmer for Always {
        fn confirm(&self, r: &ConfirmationRequest) -> Decision {
            continuo_core::v2::contract::owner::testing::approve(r)
        }
    }
    let e = service
        .call_with(
            &Caller::cli_interactive(Policy::FULL, Box::new(Always)),
            "local.takeover",
            json!({"plan": "0".repeat(64)}),
            drift(),
        )
        .unwrap_err();
    assert_eq!(e.code, "confirmation_stale");
    // The lock lives under the verified configuration root and is released afterwards.
    let env = service.env();
    drop(env.lock().unwrap());
    assert!(env.paths().lock_file().exists());
    // Sentinels are untouched by all of this.
    assert_eq!(
        fs::read(home.path().join(".continuo/vault.sqlite")).unwrap(),
        b"0.7 sentinel"
    );
}

#[test]
fn contract_types_round_trip_through_json() {
    fn round<T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(
        value: T,
    ) {
        let text = serde_json::to_string(&value).unwrap();
        assert_eq!(serde_json::from_str::<T>(&text).unwrap(), value, "{text}");
    }
    let mut effects = Effects::none();
    effects.0.push(Effect {
        kind: EffectKind::ExternalReference,
        path: Some("/h/CLAUDE.md".into()),
        entry: Some("rules".into()),
        detail: "@~/notes.md".into(),
    });
    let source = FragmentSource {
        kind: EntryKind::Note,
        id: "rules".into(),
        layer: Layer::Common,
        sha256: sha256_hex(b"# rules\n"),
    };
    round(Plan {
        target: "claude-desk".into(),
        agent: "claude-code".into(),
        ops: vec![
            PlanOp::new(
                FileOp::MarkedBlock {
                    path: "/h/CLAUDE.md".into(),
                    start: "<!-- continuo:start -->".into(),
                    end: "<!-- continuo:end -->".into(),
                    body: Some("rules\n".into()),
                },
                vec![source.clone()],
            ),
            FileOp::StructKey {
                path: "/h/.claude.json".into(),
                format: continuo_core::v2::contract::StructFormat::Json,
                pointer: "/mcpServers/archive".into(),
                value: Some(json!({"url": "https://x.invalid"})),
            }
            .into(),
            whole("/h/bin".into(), &[0, 159, 255], true, true).into(),
        ],
        effects: effects.clone(),
        degradations: vec![],
        budget: Default::default(),
        manual_steps: vec!["reload".into()],
    });
    round(Receipt {
        id: "r".into(),
        changeset: "c".into(),
        writes: 1,
        entries: vec![ReceiptEntry {
            path: "/h/CLAUDE.md".into(),
            before: None,
            after: Some("a".into()),
            before_mode: None,
            after_mode: None,
            backup: None,
            baseline: Some("baseline-r-0".into()),
            written: true,
            fragments: vec![Fragment {
                locator: Some("<!-- continuo:start -->".into()),
                sources: vec![source],
                readers: vec!["claude-desk".into()],
                sha256: Some(sha256_hex(b"rules\n")),
                mode: None,
            }],
        }],
        reverts: None,
        rebuilt: None,
        tightens: false,
    });
    round(RepoChangeset {
        message: "import: claude-code (1 note)".into(),
        parent: Some("0".repeat(40)),
        changes: vec![RepoFileChange {
            path: "notes/rules.md".into(),
            before: Some(RepoEntry::of(b"old", false)),
            after: Some(RepoBlob::text("# rules\n")),
        }],
    });
    assert_eq!(RepoBlob::text("x").entry(), RepoEntry::of(b"x", false));
    round(ImportSet {
        agent: "claude-code".into(),
        home: "/h/.claude".into(),
        items: vec![ImportItem {
            kind: EntryKind::Note,
            id: "rules".into(),
            source: SourceRef {
                path: "/h/.claude/CLAUDE.md".into(),
                locator: None,
                link: None,
                sha256: sha256_hex(b"# rules\n"),
            },
            class: continuo_core::v2::contract::ImportClass::External,
            load: Some(continuo_core::v2::contract::LoadMode::Always),
            when: None,
            column: continuo_core::v2::contract::Column::Common,
            content: ImportContent::Note {
                markdown: "# rules\n".into(),
            },
            effects,
            secrets: vec![],
            untranslatable: vec![],
        }],
        skipped: vec![],
    });
    let target = ResolvedTarget {
        layout: "mini".into(),
        id: "claude-desk".into(),
        agent: "claude-code".into(),
        home: "/h/.claude".into(),
        native_profile: None,
        persona: None,
        install: SkillInstall::Symlink,
        always: vec![ResolvedNote {
            id: "rules".into(),
            layer: Layer::Common,
            title: "rules".into(),
            body: "# rules\n".into(),
            sha256: sha256_hex(b"# rules\n"),
        }],
        on_demand: vec![],
        manual: vec![],
        skills: vec![],
        mcp: vec![],
        extension: Default::default(),
    };
    assert!(is_sha256(&target.digest().unwrap()));
    assert_eq!(target.digest().unwrap(), digest_json(&target).unwrap());
    round(target);
}

#[test]
fn transaction_lock_is_exclusive_and_local() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let paths = LocalPaths::new(home.join("continuo"));
    let held = TxLock::acquire(&guard, &paths).unwrap();
    assert_eq!(TxLock::acquire(&guard, &paths).unwrap_err().code, "busy");
    assert_eq!(held.paths(), &paths);
    drop(held);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&paths.state()), 0o700);
    assert_eq!(mode(&paths.lock_file()), 0o600);
    // Correct modes are left alone (no chmod on every call); wrong ones are repaired.
    let changed = fs::metadata(paths.state()).unwrap().ctime_nsec_compat();
    TxLock::acquire(&guard, &paths).unwrap();
    assert_eq!(
        fs::metadata(paths.state()).unwrap().ctime_nsec_compat(),
        changed
    );
    fs::set_permissions(paths.state(), fs::Permissions::from_mode(0o755)).unwrap();
    TxLock::acquire(&guard, &paths).unwrap();
    assert_eq!(mode(&paths.state()), 0o700);
    // A lock file replaced by a link is refused, not followed.
    fs::remove_file(paths.lock_file()).unwrap();
    symlink(home.join("elsewhere"), paths.lock_file()).unwrap();
    assert_eq!(
        TxLock::acquire(&guard, &paths).unwrap_err().code,
        "out_of_scope"
    );
    assert!(!home.join("elsewhere").exists());
    assert!(paths.lock_file().starts_with(paths.state()));
    for owned in [
        paths.writer_state(),
        paths.git_state(),
        paths.import_state(),
        paths.repo_state(),
    ] {
        assert!(owned.starts_with(paths.state()));
    }
    assert_eq!(paths.staging(), home.join("continuo/staging"));
    let access: Access = operation("sync.run").unwrap().access;
    assert!(access.write && access.network && access.admin);
}

trait CtimeCompat {
    fn ctime_nsec_compat(&self) -> (i64, i64);
}

impl CtimeCompat for fs::Metadata {
    fn ctime_nsec_compat(&self) -> (i64, i64) {
        use std::os::unix::fs::MetadataExt;
        (self.ctime(), self.ctime_nsec())
    }
}

#[test]
fn legacy_aliases_are_refused_before_any_io() {
    use std::os::unix::fs::symlink;
    let home = Home::new();
    let h = home.path().to_path_buf();
    let legacy = LegacyDirs::new(&h, Some(&home.data_dir));
    let guard = PathGuard::new(h.clone(), legacy.clone()).unwrap();
    // Config root redirected into ~/.continuo by a link: lexically fine, physically refused.
    fs::create_dir_all(h.join(".config")).unwrap();
    symlink(h.join(".continuo"), h.join(".config/continuo")).unwrap();
    let env = ServiceEnv::new(h.clone(), legacy.clone()).unwrap();
    for e in [
        env.lock().unwrap_err(),
        env.verify_path(&env.paths().state()).unwrap_err(),
    ] {
        assert!(
            ["legacy_path_refused", "out_of_scope"].contains(&e.code.as_str()),
            "{e}"
        );
    }
    // A parent alias of the data directory and a link to it are both refused.
    symlink(&home.data_dir, h.join("work")).unwrap();
    assert_eq!(
        guard.verify(&h.join("work/repo")).unwrap_err().code,
        "out_of_scope"
    );
    let other = tempfile::tempdir().unwrap();
    symlink(h.join(".continuo"), other.path().join("alias")).unwrap();
    // A link below the home is refused as a link ...
    let e = guard.verify(&other.path().join("alias/new")).unwrap_err();
    assert!(
        ["legacy_path_refused", "out_of_scope"].contains(&e.code.as_str()),
        "{e}"
    );
    // ... and a link at or above the home (allowed as a link) is still refused by identity.
    let aliased = PathGuard::new(other.path().join("alias"), legacy.clone()).unwrap();
    let e = aliased.verify(&other.path().join("alias/new")).unwrap_err();
    assert_eq!(e.code, "legacy_path_refused");
    // Relative and `~/` values of CONTINUO_DATA_DIR are refused against every base.
    let cwd = h.join("cwd");
    let rel = LegacyDirs::with_cwd(&h, Some(Path::new("data")), Some(&cwd));
    assert!(rel.dirs().contains(&h.join("data")) && rel.dirs().contains(&cwd.join("data")));
    let tilde = LegacyDirs::with_cwd(&h, Some(Path::new("~/old")), None);
    assert!(tilde.dirs().contains(&h.join("old")));
    assert_eq!(
        tilde.refuse(&h.join("old/x")).unwrap_err().code,
        "legacy_path_refused"
    );
    // A native node next to the 0.7 directory is fine; its parent alone is not a v2 root.
    assert_eq!(guard.verify(&h).unwrap_err().code, "legacy_path_refused");
    guard.verify_node(&h.join(".claude.json")).unwrap();
    for inside in [h.join(".continuo/x"), h.join(".continuo")] {
        assert_eq!(
            guard.verify_node(&inside).unwrap_err().code,
            "legacy_path_refused"
        );
    }
    // None of this created anything next to the sentinels.
    assert_eq!(
        fs::read_dir(h.join(".continuo")).unwrap().count(),
        1,
        "the 0.7 directory gained entries"
    );
    assert_eq!(fs::read_dir(&home.data_dir).unwrap().count(), 1);
}

/// Review item 11: what a plan writes must be readable by the next plan. The read limit is
/// inclusive, so a rendered file of exactly `DEFAULT_LIMIT` bytes reads back and one more byte
/// does not (the service refuses to write the latter, `v2_service`).
#[cfg(unix)]
#[test]
fn the_read_limit_is_inclusive() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    let limit = ScopedView::DEFAULT_LIMIT as usize;
    fs::write(root.join("at"), vec![b'x'; limit]).unwrap();
    fs::write(root.join("over"), vec![b'x'; limit + 1]).unwrap();
    let view = ScopedView::new(&[PathScope::new(&root).tree("")]).unwrap();
    assert_eq!(view.read(&root.join("at")).unwrap().unwrap().len(), limit);
    assert_eq!(view.read(&root.join("over")).unwrap_err().code, "too_large");
}

/// Review item 19: a field rule binds to the file it names, whichever path reaches it. A link
/// to the structured file, or a directory link on the way, meets the same rule (field
/// filtering is B3's; until then the read is `not_implemented`).
#[cfg(unix)]
#[test]
fn field_rules_follow_links_to_their_target() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("settings.json"), b"{\"env\": {}}").unwrap();
    fs::write(root.join("notes.md"), b"# Notes\n").unwrap();
    symlink("settings.json", root.join("alias.json")).unwrap();
    symlink(".", root.join("here")).unwrap();
    let rule = FieldRule {
        path: root.join("settings.json"),
        format: StructFormat::Json,
        portable: vec!["/env".into()],
        secret: Vec::new(),
    };
    let view = ScopedView::new(&[PathScope::new(&root).tree("")])
        .unwrap()
        .with_fields(&[rule]);
    for path in [
        "settings.json",
        "alias.json",
        "here/settings.json",
        "here/alias.json",
    ] {
        assert_eq!(
            view.read(&root.join(path)).unwrap_err().code,
            "not_implemented",
            "{path}"
        );
    }
    assert_eq!(
        view.read(&root.join("notes.md")).unwrap().unwrap(),
        b"# Notes\n"
    );
    assert_eq!(
        view.read(&root.join("here/notes.md")).unwrap().unwrap(),
        b"# Notes\n"
    );
}

/// `ApprovedBinding` for this one digest. When it approves a request that needs the device
/// owner, the simulated owner passes the macOS verification for that one request
/// (`owner::testing::approve`); Presence requests script nothing (`tests/v2_owner.rs` covers
/// refusals, `tests/grades` the grade of each operation).
fn approved(
    binding: impl Into<String>,
) -> continuo_core::v2::contract::owner::testing::OwnerPresent<ApprovedBinding> {
    continuo_core::v2::contract::owner::testing::OwnerPresent(ApprovedBinding::new(binding))
}

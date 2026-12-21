//! A0 acceptance: operation catalog, permissions, caller origins, forged local confirmation,
//! side-effect-free unimplemented branches, untouched 0.7 sentinels, restricted read view,
//! plan → change set materialization and contract serialization. Temporary directories only.
use continuo_core::v2::{
    adapter::transforms,
    contract::{
        api::{Describe, Version},
        authorize, catalog,
        catalog::{BATCH_ONE, OWNERS},
        digest_json, is_sha256, operation, sha256_hex, Access, ApprovedBinding, Caller, Changeset,
        Code, Confirm, ConfirmationBinding, ConfirmationRequest, Decision, Effect, EffectKind,
        Effects, FileChange, FileOp, ImportContent, ImportItem, ImportSet, Layer, LegacyDirs,
        LocalConfirmer, LocalPaths, MemoryView, NodeKind, NodeState, Plan, Policy, ReadOnlyView,
        Receipt, ReceiptEntry, RepoBlob, RepoChangeset, RepoFileChange, ResolvedNote,
        ResolvedTarget, ScopedView, SkillInstall, SourceRef, Tier, TxLock,
    },
    service::{envelope, validate, HandlerKind, Service, ServiceEnv},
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
    fn confirm(&self, _: &ConfirmationRequest) -> Decision {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0
    }
}

fn callers(policy: Policy) -> Vec<(&'static str, Caller)> {
    vec![
        (
            "app",
            Caller::app(policy, Box::new(ApprovedBinding::new("unused"))),
        ),
        (
            "cli_interactive",
            Caller::cli_interactive(policy, Box::new(ApprovedBinding::new("unused"))),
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
        "secret.set",
        "secret.grant",
        "device.approve",
        "device.confirm_recipient",
        "recovery.create",
        "merge_driver.register",
        "adapter.install",
        "adapter.trust",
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
    assert!(always.len() >= 8);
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
    assert_eq!(e.details.as_ref().unwrap()["binding"], b.digest());
    // Always-confirm even without effects.
    let e = authorize(Confirm::Always, &mcp, &b, &text, &summary).unwrap_err();
    assert_eq!(e.code, "needs_local_confirmation");
    // Undetermined effects cannot be confirmed by anyone.
    let app = Caller::app(Policy::FULL, Box::new(ApprovedBinding::new(b.digest())));
    let e = authorize(Confirm::IfHighRisk, &app, &b, &unknown, &summary).unwrap_err();
    assert_eq!(e.code, "blocked");
    // An approval of exactly this binding passes and is bound to it.
    let ok = authorize(Confirm::IfHighRisk, &app, &b, &script, &summary)
        .unwrap()
        .unwrap();
    assert_eq!(ok.binding(), b.digest());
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
        assert_ne!(changed.digest(), b.digest());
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
    assert!(checked > 400);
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
    assert_eq!(env.paths().config_dir(), h.join(".config/continuo"));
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
    let caller = Caller::app(Policy::FULL, Box::new(ApprovedBinding::new("x")));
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
    fs::create_dir_all(&outside).unwrap();
    fs::write(root.join("CLAUDE.md"), b"hello").unwrap();
    fs::write(root.join("run.sh"), b"#!/bin/sh\n").unwrap();
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(outside.join("secret"), b"nope").unwrap();
    symlink(&outside, root.join("escape")).unwrap();
    symlink(outside.join("secret"), root.join("skills/leak")).unwrap();
    symlink("../CLAUDE.md", root.join("skills/inside")).unwrap();
    fs::write(root.join("big"), vec![b'x'; 2048]).unwrap();
    let before = snapshot(dir.path());

    let view = ScopedView::new(&[root.clone()]).unwrap().with_limit(1024);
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
    assert_eq!(
        view.list(&root).unwrap(),
        ["CLAUDE.md", "big", "escape", "run.sh", "skills"]
    );
    assert!(view.list(&root.join("nothing")).unwrap().is_empty());
    // A root that does not exist yet simply has nothing in it.
    let later = ScopedView::new(&[dir.path().join("later")]).unwrap();
    assert!(later.read(&dir.path().join("later/x")).unwrap().is_none());
    assert_eq!(snapshot(dir.path()), before);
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
    assert!(
        view.stat(Path::new("/h/.claude/skills/x/run.sh"))
            .unwrap()
            .unwrap()
            .executable
    );
    assert_eq!(
        view.read(Path::new("/h/../etc")).unwrap_err().code,
        "out_of_scope"
    );
}

#[test]
fn changeset_materializes_plans_and_detects_noops() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("cc");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("keep.md"), b"same").unwrap();
    let view = ScopedView::new(&[root.clone()]).unwrap();
    let plan = Plan {
        target: "claude-desk".into(),
        agent: "claude-code".into(),
        ops: vec![
            FileOp::WholeFile {
                path: root.join("keep.md"),
                content: b"same".to_vec(),
                executable: false,
            },
            FileOp::WholeFile {
                path: root.join("new.md"),
                content: b"new".to_vec(),
                executable: true,
            },
            FileOp::Symlink {
                path: root.join("link"),
                target: PathBuf::from("keep.md"),
            },
            FileOp::Remove {
                path: root.join("absent"),
            },
        ],
        effects: Effects::none(),
        degradations: vec![],
        budget: Default::default(),
        manual_steps: vec![],
    };
    let set = transforms::changeset(&plan, &view).unwrap();
    assert_eq!(set.changes.len(), 4);
    assert!(set.changes[0].is_noop());
    assert!(set.changes[3].is_noop());
    assert_eq!(set.effective().count(), 2);
    assert!(set.changes.iter().all(|c| c.readers == ["claude-desk"]));
    assert_eq!(
        set.digest(),
        transforms::changeset(&plan, &view).unwrap().digest()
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
    };
    assert!(applied.is_noop());
    // Paths outside the target root never reach the writer.
    let mut escape = plan.clone();
    escape.ops = vec![FileOp::WholeFile {
        path: dir.path().join("elsewhere.md"),
        content: vec![],
        executable: false,
    }];
    assert_eq!(
        transforms::changeset(&escape, &view).unwrap_err().code,
        "out_of_scope"
    );
    // Two ops on one path wait for the shared-resource planner; blocked plans are refused.
    let mut twice = plan.clone();
    twice.ops.push(twice.ops[0].clone());
    assert_eq!(
        transforms::changeset(&twice, &view).unwrap_err().code,
        "blocked"
    );
    let mut blocked = plan.clone();
    blocked
        .degradations
        .push(continuo_core::v2::contract::Degradation {
            item: "x".into(),
            support: continuo_core::v2::contract::Support::Blocked,
            reason: "unsupported".into(),
        });
    assert_eq!(
        transforms::changeset(&blocked, &view).unwrap_err().code,
        "blocked"
    );
    // Node digests cover the executable bit and kind.
    let plain = NodeState::file(b"x".to_vec());
    let exec = NodeState::File {
        content: b"x".to_vec(),
        executable: true,
    };
    assert_ne!(plain.sha256(), exec.sha256());
    assert_ne!(NodeState::Dir.sha256(), plain.sha256());
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        1,
        "materializing wrote files"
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
    round(Plan {
        target: "claude-desk".into(),
        agent: "claude-code".into(),
        ops: vec![
            FileOp::MarkedBlock {
                path: "/h/CLAUDE.md".into(),
                start: "<!-- continuo:start -->".into(),
                end: "<!-- continuo:end -->".into(),
                body: Some("rules\n".into()),
            },
            FileOp::StructKey {
                path: "/h/.claude.json".into(),
                format: continuo_core::v2::contract::StructFormat::Json,
                pointer: "/mcpServers/archive".into(),
                value: Some(json!({"url": "https://x.invalid"})),
            },
            FileOp::WholeFile {
                path: "/h/bin".into(),
                content: vec![0, 159, 255],
                executable: true,
            },
        ],
        effects,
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
            locator: Some("<!-- continuo:start -->".into()),
            readers: vec!["claude-desk".into()],
            before: None,
            after: Some("a".into()),
            backup: None,
            written: true,
        }],
        reverts: None,
    });
    round(RepoChangeset {
        message: "import: claude-code (1 note)".into(),
        changes: vec![RepoFileChange {
            path: "notes/rules.md".into(),
            before: None,
            after: Some(RepoBlob::text("# rules\n")),
        }],
    });
    round(ImportSet {
        agent: "claude-code".into(),
        home: "/h/.claude".into(),
        items: vec![ImportItem {
            kind: continuo_core::v2::contract::EntryKind::Note,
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
    assert!(is_sha256(&target.digest()));
    assert_eq!(target.digest(), digest_json(&target));
    round(target);
}

#[test]
fn transaction_lock_is_exclusive_and_local() {
    let dir = tempfile::tempdir().unwrap();
    let paths = LocalPaths::new(dir.path().join("continuo"));
    let held = TxLock::acquire(&paths).unwrap();
    assert_eq!(TxLock::acquire(&paths).unwrap_err().code, "busy");
    drop(held);
    TxLock::acquire(&paths).unwrap();
    assert!(paths.lock_file().starts_with(paths.state()));
    for owned in [
        paths.writer_state(),
        paths.git_state(),
        paths.import_state(),
    ] {
        assert!(owned.starts_with(paths.state()));
    }
    assert_eq!(paths.staging(), dir.path().join("continuo/staging"));
    let access: Access = operation("sync.run").unwrap().access;
    assert!(access.write && access.network && access.admin);
}

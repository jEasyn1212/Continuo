use super::*;
use crate::v2::{
    adapter::{
        planner::{self, PhysicalPaths, TargetPlan},
        transforms,
    },
    contract::{
        authorize, ApprovedBinding, Caller, Confirm, ConfirmationBinding, FileOp, Layer,
        LegacyDirs, LocalPaths, Ownership, PathGuard, Policy, ReadOnlyView, SkillInstall, Tier,
        TxLock,
    },
    service::{Service, ServiceEnv},
    writer::Writer,
};
use serde_json::json;
use std::{fs, path::Path};

const ORIGINAL: &str = r#"{
    "oauthAccount" : { "email":"account-canary", "id":1.00, "name":"\u0041" },
    "mcpServers" : { "peer" : {"url":"https://peer.invalid","type":"http","headers": {"Authorization":"Bearer imaginary-peer-credential-123456"}} },
    "projects" : [ 1e0, 2, "private-project" ]
}
"#;

fn assert_safe(text: &str) {
    for marker in [
        "oauthAccount",
        "account-canary",
        "imaginary-peer",
        "private-project",
    ] {
        assert!(!text.contains(marker));
    }
}

fn setup(home: &Path, root: &str) -> (AdapterHost, Instance, ResolvedTarget) {
    let dir = home.join(root);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CLAUDE.md"), "Personal instructions.\n").unwrap();
    let instance = Instance {
        home: dir.clone(),
        agent: "claude-code".into(),
        native_profile: None,
        version: Some("2.1.0".into()),
        read_only: false,
        skills_home: None,
        skills_with: Vec::new(),
    };
    let target = ResolvedTarget {
        id: "demo".into(),
        agent: instance.agent.clone(),
        layout: "layout".into(),
        home: dir,
        persona: None,
        native_profile: None,
        install: SkillInstall::Symlink,
        always: vec![],
        manual: vec![],
        on_demand: vec![],
        skills: vec![],
        extension: Map::new(),
        mcp: vec![ResolvedMcp {
            id: "demo".into(),
            layer: Layer::Common,
            transport: "http".into(),
            fields: json!({"transport":"http","url":"https://demo.invalid/mcp"}),
            sha256: sha256_hex(b"demo"),
        }],
    };
    (AdapterHost::new(home), instance, target)
}

#[test]
fn native_account_bytes_survive_apply_repeat_and_rollback_without_reaching_the_adapter() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let (host, instance, target) = setup(&home, ".claude");
    let path = home.join(".claude.json");
    fs::write(&path, ORIGINAL).unwrap();
    let read = host.open_read_view(&instance).unwrap();
    let visible = String::from_utf8(read.read(&path).unwrap().unwrap()).unwrap();
    assert_safe(&visible);
    assert!(visible.contains("peer") && visible.contains("Bearer ${secret:"));
    let imported = host.import(&instance, &read).unwrap();
    assert_safe(&serde_json::to_string(&imported.import).unwrap());
    assert_safe(&format!("{imported:?}"));

    let rendered = host.render(&instance, &target).unwrap();
    assert_safe(&serde_json::to_string(&rendered.plan).unwrap());
    let scope = &rendered.scope;
    let view = HostView::open(&scope.write, &scope.fields).unwrap();
    let materialize =
        || transforms::changeset(&rendered.plan, &scope.write, view.materializer()).unwrap();
    let changes = materialize();
    let tp = TargetPlan {
        target_id: target.id.clone(),
        plan: rendered.plan.clone(),
        write_scope: scope.write.clone(),
        read_paths: vec![path.clone()],
        skills: vec![],
    };
    let merged = planner::plan(
        &[tp],
        &[],
        &PhysicalPaths::from_fs(),
        view.materializer(),
        None,
        &Ownership::new(),
    )
    .unwrap();
    assert!(merged.changeset == changes);
    assert!(!format!("{merged:?}").contains("content"));
    let paths = LocalPaths::for_home(&home);
    let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let writer = Writer::new(&paths);
    let receipt = writer.apply(&lock, &changes).unwrap().unwrap();
    assert_safe(&serde_json::to_string(&receipt).unwrap());
    let written = fs::read_to_string(&path).unwrap();
    for line in ORIGINAL
        .lines()
        .filter(|line| line.contains("oauthAccount") || line.contains("projects"))
    {
        assert!(written.contains(line));
    }
    assert!(written.contains(
        ORIGINAL
            .lines()
            .find(|s| s.contains("peer"))
            .unwrap()
            .split_once('{')
            .unwrap()
            .1
    ));
    let doc: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(doc["mcpServers"]["demo"]["url"], "https://demo.invalid/mcp");
    assert_safe(&String::from_utf8(view.read(&path).unwrap().unwrap()).unwrap());
    let repeat = materialize();
    assert!(repeat.is_noop());
    assert!(writer.apply(&lock, &repeat).unwrap().is_none());
    writer
        .apply(&lock, &writer.rollback_plan(&receipt.id).unwrap())
        .unwrap();
    assert!(fs::read(&path).unwrap() == ORIGINAL.as_bytes());
}

#[test]
fn custom_root_without_config_creates_it_only_for_confirmed_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (host, instance, target) = setup(home, ".claude-personal");
    fs::write(home.join(".claude.json"), ORIGINAL).unwrap();
    let path = instance.home.join(".claude.json");
    let view = host.open_read_view(&instance).unwrap();
    assert!(view.read(&path).unwrap().is_none());
    host.import(&instance, &view).unwrap();
    let mut notes_only = target.clone();
    notes_only.mcp.clear();
    let notes = host.render(&instance, &notes_only).unwrap();
    let view = HostView::open(&notes.scope.write, &notes.scope.fields).unwrap();
    let changes =
        transforms::changeset(&notes.plan, &notes.scope.write, view.materializer()).unwrap();
    assert!(changes.changes.iter().all(|c| c.path != path));
    let with_mcp = host.render(&instance, &target).unwrap();
    let changes =
        transforms::changeset(&with_mcp.plan, &with_mcp.scope.write, view.materializer()).unwrap();
    assert!(changes
        .effective()
        .any(|c| c.path == path && c.before.is_none() && c.after.is_some()));
    assert_eq!(with_mcp.plan.effects.tier(), Tier::Confirm);
    let binding = ConfirmationBinding::new(
        "local.apply",
        vec![target.id.clone()],
        "absent",
        target.digest().unwrap(),
        changes.digest().unwrap(),
    );
    let err = authorize(
        Confirm::IfHighRisk,
        &Caller::cli_batch(Policy::FULL),
        &binding,
        &with_mcp.plan.effects,
        &[],
    )
    .unwrap_err();
    assert_eq!(err.code, "needs_local_confirmation");
    assert!(!path.exists());
    let app = Caller::app(Policy::FULL, Box::new(approved(binding.digest().unwrap())));
    assert!(authorize(
        Confirm::IfHighRisk,
        &app,
        &binding,
        &with_mcp.plan.effects,
        &[]
    )
    .unwrap()
    .is_some());
    let paths = LocalPaths::for_home(home);
    let guard = PathGuard::new(home.to_path_buf(), LegacyDirs::new(home, None)).unwrap();
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    Writer::new(&paths).apply(&lock, &changes).unwrap().unwrap();
    let doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(doc["mcpServers"]["demo"]["url"], "https://demo.invalid/mcp");
    assert!(fs::read(home.join(".claude.json")).unwrap() == ORIGINAL.as_bytes());
}

#[test]
fn service_import_filters_account_and_peer_before_note_review() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    setup(home, ".claude");
    fs::write(home.join(".claude.json"), ORIGINAL).unwrap();
    let service =
        Service::new(ServiceEnv::new(home.to_path_buf(), LegacyDirs::new(home, None)).unwrap());
    let caller = Caller::cli_batch(Policy::FULL);
    service
        .call(
            &caller,
            "repo.init",
            json!({"repo":home.join("repo"),"device":"test"}),
        )
        .unwrap();
    let preview = service
        .call(
            &caller,
            "import.preview",
            json!({"agent":"claude-code","root":"~/.claude","select":["claude-code-instructions"]}),
        )
        .unwrap();
    assert_safe(&preview.to_string());
    assert!(preview["effects"].as_array().is_some_and(|e| !e.is_empty()));
}

#[test]
fn malformed_or_linked_native_config_is_refused_without_disclosure() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (host, instance, target) = setup(home, ".claude");
    let path = home.join(".claude.json");
    let rendered = host.render(&instance, &target).unwrap();
    let view = HostView::open(&rendered.scope.write, &rendered.scope.fields).unwrap();
    let reject = || {
        let err = transforms::changeset(&rendered.plan, &rendered.scope.write, view.materializer())
            .unwrap_err();
        assert_eq!(err.code, "blocked");
        assert_safe(&format!("{err:?}"));
    };
    fs::write(&path, &ORIGINAL.as_bytes()[..ORIGINAL.len() - 3]).unwrap();
    reject();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(home.join("outside"), &path).unwrap();
    reject();
    let mut escaped = rendered.plan;
    for op in &mut escaped.ops {
        if let FileOp::StructKey { path, .. } = &mut op.op {
            *path = home.join("outside");
        }
    }
    assert_eq!(
        transforms::changeset(&escaped, &rendered.scope.write, view.materializer())
            .unwrap_err()
            .code,
        "out_of_scope"
    );
}

#[test]
fn native_json_replace_and_remove_touch_only_the_managed_member() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (host, instance, target) = setup(home, ".claude");
    let path = home.join(".claude.json");
    let rendered = host.render(&instance, &target).unwrap();
    let scope = &rendered.scope;
    let view = HostView::open(&scope.write, &scope.fields).unwrap();
    let mut plan = rendered.plan;
    plan.ops
        .retain(|p| matches!(p.op, FileOp::StructKey { .. }));
    let prefix = r#"{"oauthAccount": { "id":1e2 }, "mcp\u0053ervers":{"peer": [3.00, "},\""]"#;
    let original = format!(r#"{prefix}, "demo" : {{"old":1}}}}}}"#);
    fs::write(&path, original).unwrap();
    let materialize = |plan: &Plan| {
        let changes = transforms::changeset(plan, &scope.write, view.materializer()).unwrap();
        let Some(crate::v2::contract::NodeState::File { content, .. }) = &changes.changes[0].after
        else {
            panic!("expected native file")
        };
        String::from_utf8(content.clone()).unwrap()
    };
    let changed = materialize(&plan);
    assert!(changed.starts_with(prefix) && changed.contains("https://demo.invalid/mcp"));
    if let FileOp::StructKey { value, .. } = &mut plan.ops[0].op {
        *value = None;
    }
    assert!(materialize(&plan) == format!("{prefix}}}}}"));
    fs::write(&path, r#"{"mcpServers":{"demo":0,"demo":1}}"#).unwrap();
    let err = transforms::changeset(&plan, &scope.write, view.materializer()).unwrap_err();
    assert_eq!(err.code, "blocked");
}

#[test]
fn native_materializer_refuses_non_managed_keys_and_whole_config_overwrites() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (host, instance, target) = setup(home, ".claude");
    let path = home.join(".claude.json");
    fs::write(&path, ORIGINAL).unwrap();
    let rendered = host.render(&instance, &target).unwrap();
    let scope = &rendered.scope;
    let view = HostView::open(&scope.write, &scope.fields).unwrap();
    let mut plan = rendered.plan;
    for op in ["/oauthAccount", "/mcpServers"]
        .map(|key| FileOp::StructKey {
            path: path.clone(),
            format: crate::v2::contract::StructFormat::Json,
            pointer: key.into(),
            value: None,
        })
        .into_iter()
        .chain([FileOp::Remove { path: path.clone() }])
    {
        plan.ops = vec![op.into()];
        let err = transforms::changeset(&plan, &scope.write, view.materializer()).unwrap_err();
        assert_eq!(err.code, "out_of_scope");
        assert_safe(&format!("{err:?}"));
    }
    assert!(fs::read(&path).unwrap() == ORIGINAL.as_bytes());
}

/// `ApprovedBinding` for this one digest. When it approves a request that needs the device
/// owner, the simulated owner passes the macOS verification for that one request
/// (`owner::testing::approve`); Presence requests script nothing (`tests/v2_owner.rs` covers
/// refusals, `tests/grades` the grade of each operation).
fn approved(
    binding: impl Into<String>,
) -> crate::v2::contract::owner::testing::OwnerPresent<ApprovedBinding> {
    crate::v2::contract::owner::testing::OwnerPresent(ApprovedBinding::new(binding))
}

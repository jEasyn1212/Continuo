//! B5 uses the real B1 composition, B3 host/planner and A3 transaction writer.
//! All native files and symlinks live under a temporary HOME.
#![cfg(unix)]

use continuo_core::v2::compose;
use continuo_core::{v2, Result};

use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};
use v2::{
    adapter::{
        host::{AdapterHost, HostImportResult, HostView},
        manifest::{self, DeclarativeAdapter},
        planner::{self, KnownReader, MergedPlan, PhysicalPaths, TargetPlan},
    },
    contract::{
        authorize, sha256_hex, view, Adapter, ApprovedBinding, Caller, Column, Confirm,
        ConfirmationBinding, EffectKind, FileOp, HostEnv, ImportContent, ImportSet, Instance,
        Layer, LegacyDirs, LocalPaths, PathGuard, Policy, ReadOnlyView, Recovery, RepoBlob,
        RepoChangeset, RepoEntry, RepoFileChange, ResolvedMcp, ResolvedTarget, Resource,
        SkillInstall, SkipReason, Tier, TxLock,
    },
    git::scan,
    library::Library,
    writer::Writer,
};

macro_rules! sample {
    ($path:literal) => {
        include_str!(concat!("../src/v2/adapter/first_party/codex/", $path))
    };
}
const MANIFEST: &str = sample!("manifest.toml");
const CONFIG: &str = sample!("samples/config.toml");
const COMMON: &str = sample!("samples/AGENTS.md");
const ARCHIVE: &str = sample!("samples/archive.toml");
const PROFILES: [(&str, &str); 2] = [
    ("work", sample!("samples/work.config.toml")),
    ("personal", sample!("samples/personal.config.toml")),
];

struct Paper {
    _dir: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
    shared: PathBuf,
    host: AdapterHost,
    adapter: DeclarativeAdapter,
    lock: TxLock,
    writer: Writer,
}

// Inventory the checked-in sample, never derive approval from the active copy.
fn copy_sample(from: &Path, to: &Path, relative: &Path, entries: &mut BTreeMap<String, RepoEntry>) {
    fs::create_dir_all(to.join(relative)).unwrap();
    for entry in fs::read_dir(from.join(relative)).unwrap() {
        let entry = entry.unwrap();
        let path = relative.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_sample(from, to, &path, entries);
        } else {
            assert!(entry.file_type().unwrap().is_file());
            let bytes = fs::read(entry.path()).unwrap();
            entries.insert(path.to_str().unwrap().into(), RepoEntry::of(&bytes, false));
            fs::write(to.join(path), bytes).unwrap();
        }
    }
}

impl Paper {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let root = home.join(".codex");
        let shared = home.join(".agents/skills");
        fs::create_dir_all(root.join("skills")).unwrap();
        fs::create_dir_all(&shared).unwrap();
        fs::write(root.join("AGENTS.md"), COMMON).unwrap();
        fs::write(root.join("config.toml"), CONFIG).unwrap();
        let mut host = AdapterHost::new(&home);
        host.register_verified(MANIFEST).unwrap();
        let adapter = manifest::load(MANIFEST)
            .unwrap()
            .with_user_home(home.clone());
        let paths = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        Self {
            _dir: dir,
            home,
            root,
            shared,
            host,
            adapter,
            lock,
            writer: Writer::new(&paths),
        }
    }

    fn instance(&self, profile: Option<&str>) -> Instance {
        Instance {
            agent: "codex".into(),
            home: self.root.clone(),
            native_profile: profile.map(String::from),
            version: Some("0.177.4".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        }
    }

    fn binding(&self, profile: Option<&str>) -> ResolvedTarget {
        ResolvedTarget {
            layout: "mini-daily".into(),
            id: profile.map_or_else(|| "codex".into(), |p| format!("codex/{p}")),
            agent: "codex".into(),
            home: self.root.clone(),
            native_profile: profile.map(String::from),
            persona: profile.map(String::from),
            install: SkillInstall::Symlink,
            always: vec![],
            on_demand: vec![],
            manual: vec![],
            skills: vec![],
            mcp: vec![],
            extension: Default::default(),
        }
    }

    fn library(&self) -> (Library, BTreeMap<String, RepoEntry>) {
        let repo = self.home.join("active");
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/format-v1/sample-repo");
        let mut approved = BTreeMap::new();
        copy_sample(&source, &repo, Path::new(""), &mut approved);
        (Library::open(&repo).unwrap(), approved)
    }

    fn targets(&self) -> Vec<ResolvedTarget> {
        let (lib, approved) = self.library();
        let reviewed = lib.reviewed(&approved).unwrap();
        [None, Some("work"), Some("personal")]
            .into_iter()
            .map(|profile| {
                compose::resolve(&reviewed, self.binding(profile), None, &BTreeMap::new())
                    .unwrap()
                    .target
            })
            .collect()
    }

    fn import(&self, profile: Option<&str>) -> ImportSet {
        self.inspect(profile).import
    }

    fn inspect(&self, profile: Option<&str>) -> HostImportResult {
        let instance = self.instance(profile);
        let view = self.host.open_read_view(&instance).unwrap();
        self.host.import(&instance, &view).unwrap()
    }

    fn plan(&self, targets: &[ResolvedTarget]) -> Result<MergedPlan> {
        let mut plans = vec![];
        let mut scopes = vec![];
        for target in targets {
            let instance = self.instance(target.native_profile.as_deref());
            let rendered = self.host.render(&instance, target)?;
            scopes.extend(rendered.scope.write.clone());
            plans.push(TargetPlan {
                target_id: target.id.clone(),
                plan: rendered.plan,
                read_paths: self.adapter.read_resources(&instance)?,
                write_scope: rendered.scope.write,
                skills: target.skills.clone(),
            });
        }
        let native = HostView::open(&scopes, &[])?;
        let others = [KnownReader {
            reader: "opencode".into(),
            paths: vec![self.shared.clone()],
        }];
        planner::plan(
            &plans,
            &others,
            &PhysicalPaths::from_fs(),
            &native,
            None,
            &self.writer.ownership()?,
        )
    }
}

#[test]
fn detect_profiles_filter_separate_imports_and_ignore_builtin_and_foreign_skills() {
    let p = Paper::new();
    for (name, sample) in PROFILES {
        fs::write(p.root.join(format!("{name}.config.toml")), sample).unwrap();
    }
    for dir in [
        p.root.join("skills/.system"),
        p.shared.join(".system"),
        p.shared.join("orca-print"),
        p.root.join("skills/legacy"),
        p.shared.join("proof"),
    ] {
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: paper\ndescription: Paper\n---\nPrint",
        )
        .unwrap();
    }
    let env = HostEnv {
        home: p.home.clone(),
        ..Default::default()
    };
    let detect = HostView::open(&p.adapter.detect_scope(&env).unwrap(), &[]).unwrap();
    let found = p.adapter.detect(&env, &detect).unwrap();
    assert_eq!(found.len(), 3);
    for profile in [None, Some("work"), Some("personal")] {
        assert!(found
            .iter()
            .any(|i| i.native_profile.as_deref() == profile && i.home == p.root));
        let set = p.import(profile);
        let notes: Vec<_> = set
            .items
            .iter()
            .filter_map(|item| match &item.content {
                ImportContent::Note { markdown } => Some((&item.column, markdown.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 1 + usize::from(profile.is_some()));
        assert_eq!(notes[0], (&Column::Common, COMMON));
        if let Some(name) = profile {
            let text = if name == "work" {
                "按馆藏编号排序。"
            } else {
                "按旅行日期排序。"
            };
            assert_eq!(notes[1], (&Column::Persona { set: name.into() }, text));
        }
        for id in ["legacy", "proof"] {
            assert!(set.items.iter().any(|i| i.id == id));
        }
        for path in [p.shared.join(".system"), p.shared.join("orca-print")] {
            assert!(set
                .skipped
                .iter()
                .any(|s| s.path == path && s.reason == SkipReason::OtherTool));
        }
        assert!(!set
            .items
            .iter()
            .any(|i| i.source.path.starts_with(p.root.join("skills/.system"))));
        let encoded = serde_json::to_string(&set).unwrap();
        for private in ["indigo", "paper_event", "paper_layout", "trusted"] {
            assert!(!encoded.contains(private));
        }
    }
}

#[test]
fn unverified_version_or_capability_and_missing_profile_stop_writes() {
    let p = Paper::new();
    let mut target = p.binding(Some("work"));
    let mut inst = p.instance(Some("work"));
    let caps = p.adapter.capabilities(&inst);
    for (scope, resource) in [
        ("shared", Resource::Instructions),
        ("profile", Resource::Persona),
        ("shared", Resource::Mcp),
        ("shared", Resource::Skills),
    ] {
        assert!(caps.get(scope, resource).unwrap().write);
    }
    for version in [
        None,
        Some("unknown"),
        Some("0.133.0"),
        Some("0.177.3"),
        Some("1.0.0"),
        Some("0.178.0-alpha.1"),
        Some("0.177.4-rc.1"),
        Some("0.177.4"),
    ] {
        inst.version = version.map(String::from);
        inst.read_only = version == Some("0.177.4");
        let r = p.host.render(&inst, &target).unwrap();
        assert!(r.instance.read_only && r.scope.write.is_empty() && r.plan.blocked());
        assert!(p
            .adapter
            .capabilities(&inst)
            .0
            .iter()
            .all(|c| c.read && !c.write));
        assert!(!p
            .host
            .import(&inst, &p.host.open_read_view(&inst).unwrap())
            .unwrap()
            .import
            .items
            .is_empty());
    }
    target.native_profile = None;
    target.always.push(v2::contract::ResolvedNote {
        id: "catalog".into(),
        layer: Layer::Persona,
        title: "Private".into(),
        body: "Work only".into(),
        sha256: sha256_hex(b"Work only"),
    });
    let r = p.host.render(&p.instance(None), &target).unwrap();
    assert!(r.plan.blocked());
    assert!(!serde_json::to_string(&r.plan)
        .unwrap()
        .contains("Work only"));
    assert_eq!(p.plan(&[target]).unwrap_err().code, "blocked");
    assert_eq!(
        fs::read_to_string(p.root.join("AGENTS.md")).unwrap(),
        COMMON
    );
}

fn binding(plan: &MergedPlan, targets: &[ResolvedTarget]) -> ConfirmationBinding {
    let before: Vec<_> = plan
        .changeset
        .changes
        .iter()
        .map(|c| (&c.path, &c.before))
        .collect();
    let readers = plan.known_readers.values().flatten().cloned().collect();
    ConfirmationBinding::new(
        "local.apply",
        readers,
        sha256_hex(&serde_json::to_vec(&before).unwrap()),
        sha256_hex(&serde_json::to_vec(targets).unwrap()),
        plan.changeset.digest().unwrap(),
    )
}

fn approve(plan: &MergedPlan, targets: &[ResolvedTarget]) {
    let b = binding(plan, targets);
    let local = Caller::app(Policy::FULL, Box::new(approved(b.digest().unwrap())));
    authorize(Confirm::IfHighRisk, &local, &b, &plan.effects, &[]).unwrap();
}

fn instructions(p: &Paper) -> Vec<ResolvedTarget> {
    let mut targets = p.targets();
    // Deliberately skip the work connection in instruction-only tests.
    targets[1].mcp.clear();
    targets
}

fn profile_text(p: &Paper, profile: &str) -> String {
    let text = fs::read_to_string(p.root.join(format!("{profile}.config.toml"))).unwrap();
    let doc: toml::Value = toml::from_str(&text).unwrap();
    doc["developer_instructions"].as_str().unwrap().into()
}

#[test]
fn paper_layout_round_trip_real_links_zero_reapply_and_byte_exact_rollback() {
    let p = Paper::new();
    let targets = instructions(&p);
    let plan = p.plan(&targets).unwrap();
    assert_eq!(plan.changeset.changes.len(), 6);
    approve(&plan, &targets);
    let receipt = p.writer.apply(&p.lock, &plan.changeset).unwrap().unwrap();
    let global = fs::read_to_string(p.root.join("AGENTS.md")).unwrap();
    let work = profile_text(&p, "work");
    let personal = profile_text(&p, "personal");
    assert!(global.starts_with(COMMON));
    assert_eq!(global.matches("标签先写").count(), 1);
    assert!(work.contains("馆内编目") && work.contains("给馆内展签补图注时"));
    assert!(work.contains("notes/captions.md") && !work.contains("《作品名》"));
    assert!(personal.contains("旅行剪贴簿") && !personal.contains("captions"));
    for (text, forbidden) in [
        (&global, ["馆内编目", "旅行剪贴簿", "captions"]),
        (&work, ["标签先写", "旅行剪贴簿", "海蓝用"]),
        (&personal, ["标签先写", "馆内编目", "海蓝用"]),
    ] {
        assert!(forbidden.iter().all(|s| !text.contains(s)));
    }
    assert_eq!(
        fs::read_to_string(p.root.join("config.toml")).unwrap(),
        CONFIG
    );
    assert!(!p.shared.join("captions").exists());
    assert!(fs::read_to_string(p.shared.join("palette/SKILL.md"))
        .unwrap()
        .contains("海蓝用"));
    for skill in &targets[0].skills {
        let link = p.shared.join(&skill.id);
        assert_eq!(fs::read_link(&link).unwrap(), skill.source);
        assert_eq!(
            fs::read(link.join("SKILL.md")).unwrap(),
            fs::read(skill.source.join("SKILL.md")).unwrap()
        );
        assert_eq!(
            plan.known_readers[&link],
            ["codex", "codex/personal", "codex/work", "opencode"]
        );
        assert!(!p.root.join("skills").join(&skill.id).exists());
    }
    for (name, expected) in [("work", &work), ("personal", &personal)] {
        let imported = p.import(Some(name));
        assert!(imported
            .items
            .iter()
            .any(|i| i.column == Column::Persona { set: name.into() }
                && matches!(&i.content, ImportContent::Note { markdown } if markdown == expected)));
        assert!(imported.items.iter().any(|i| {
            i.column == Column::Common
                && matches!(&i.content, ImportContent::Note { markdown } if markdown.contains("标签先写"))
        }));
    }
    let again = p.plan(&targets).unwrap();
    assert!(again.changeset.is_noop());
    assert!(p.writer.apply(&p.lock, &again.changeset).unwrap().is_none());
    let undo = p.writer.rollback_plan(&receipt.id).unwrap();
    p.writer.apply(&p.lock, &undo).unwrap().unwrap();
    assert_eq!(
        fs::read_to_string(p.root.join("AGENTS.md")).unwrap(),
        COMMON
    );
    for (profile, _) in PROFILES {
        assert!(!p.root.join(format!("{profile}.config.toml")).exists());
    }
    for skill in &targets[0].skills {
        assert!(!p.shared.join(&skill.id).is_symlink());
        assert!(skill.source.join("SKILL.md").is_file());
    }
    assert!(!p.shared.join("palette/SKILL.md").exists());
}

#[test]
fn unreviewed_skill_bytes_cannot_be_composed_for_shared_links() {
    let p = Paper::new();
    let (lib, approved) = p.library();
    let reviewed = lib.reviewed(&approved).unwrap();
    fs::write(lib.root().join("skills/folio/SKILL.md"), "unreviewed").unwrap();
    assert_eq!(
        compose::resolve(&reviewed, p.binding(None), None, &BTreeMap::new())
            .unwrap_err()
            .code,
        "external_change"
    );
    assert!(lib.reviewed(&approved).is_err());
    assert!(!p.shared.join("folio").is_symlink());
}

#[test]
fn interruption_after_first_rename_restores_every_target() {
    let p = Paper::new();
    let targets = instructions(&p);
    let plan = p.plan(&targets).unwrap();
    approve(&plan, &targets);
    let interrupted = p
        .writer
        .clone()
        .with_fault(|phase, step| phase == "node" && step == "rename");
    assert_eq!(
        interrupted
            .apply(&p.lock, &plan.changeset)
            .unwrap_err()
            .code,
        "io_error"
    );
    let restart = Writer::new(&LocalPaths::for_home(&p.home));
    assert_eq!(
        restart.recover(&p.lock).unwrap().action,
        Recovery::RolledBack
    );
    assert_eq!(restart.recover(&p.lock).unwrap().action, Recovery::None);
    assert!(restart.receipts().unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(p.root.join("AGENTS.md")).unwrap(),
        COMMON
    );
    assert_eq!(p.plan(&targets).unwrap().changeset, plan.changeset);
}

#[test]
fn hand_edit_blocks_reapply_and_rollback_and_local_index_cannot_be_committed() {
    let p = Paper::new();
    let targets = instructions(&p);
    let plan = p.plan(&targets).unwrap();
    approve(&plan, &targets);
    let receipt = p.writer.apply(&p.lock, &plan.changeset).unwrap().unwrap();
    let inst = p.instance(Some("work"));
    let owned = || {
        p.adapter
            .read_owned(&inst, &p.host.open_read_view(&inst).unwrap(), &receipt)
            .unwrap()
            .regions
            .into_iter()
            .find(|r| r.locator.as_deref() == Some("/developer_instructions"))
            .unwrap()
    };
    let before = owned();
    assert_eq!(before.recorded, before.current);
    let candidate = RepoChangeset {
        message: "import: codex work".into(),
        parent: None,
        changes: vec![RepoFileChange {
            path: "notes/work.md".into(),
            before: None,
            after: Some(RepoBlob::text(before.text.unwrap())),
        }],
    };
    let scan_host = scan::Host::with_roots(&[&p.home], None);
    let err = scan::precommit_with(&candidate, None, &scan_host, None).unwrap_err();
    assert_eq!(err.code, "scan_rejected");
    assert!(format!("{err:?}").contains("absolute_path"));
    let path = p.root.join("work.config.toml");
    fs::write(&path, PROFILES[0].1).unwrap();
    let edited = owned();
    assert_ne!(edited.recorded, edited.current);
    assert_eq!(edited.text.as_deref(), Some("按馆藏编号排序。"));
    assert_eq!(p.plan(&targets).unwrap_err().code, "external_change");
    assert_eq!(
        p.writer.rollback_plan(&receipt.id).unwrap_err().code,
        "external_change"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), PROFILES[0].1);
}

fn connection(set: ImportSet, id: &str) -> ResolvedMcp {
    let item = set.items.into_iter().find(|i| i.id == id).unwrap();
    let ImportContent::Mcp { fields } = item.content else {
        panic!("expected MCP")
    };
    ResolvedMcp {
        id: id.into(),
        layer: Layer::Persona,
        transport: fields["transport"].as_str().unwrap().into(),
        fields,
        sha256: item.source.sha256,
    }
}

/// Model the person's explicit plain choice for this one fixture field. An
/// adapter import alone contains a temporary handle, not a renderable setting.
fn choose_plain(imported: HostImportResult, id: &str, group: &str, key: &str) -> ResolvedMcp {
    let mut mcp = connection(imported.import, id);
    let record = imported
        .secrets
        .records()
        .iter()
        .find(|r| r.uncertain && r.pointer == format!("/mcp_servers/{id}/{group}/{key}"))
        .unwrap();
    let portable = if group == "http_headers" {
        "headers"
    } else {
        group
    };
    let value = &mut mcp.fields[portable][key];
    assert_eq!(*value, format!("${{secret:{}}}", record.handle.0));
    let raw = imported.secrets.raw_value(&record.handle).unwrap();
    *value = json!(std::str::from_utf8(raw.as_bytes()).unwrap());
    mcp
}

#[test]
fn http_round_trip_requires_actual_readers_preserves_siblings_and_rejects_stale_confirmation() {
    let source = Paper::new();
    fs::write(source.root.join("config.toml"), ARCHIVE).unwrap();
    let archive = choose_plain(
        source.inspect(Some("work")),
        "archive",
        "http_headers",
        "X-Locale",
    );
    assert_eq!(
        archive.fields["headers"]["Authorization"],
        "Bearer ${env:PAPER_ARCHIVE}"
    );
    assert_eq!(archive.fields["x"]["startup_timeout_sec"], 30);
    let p = Paper::new();
    let path = p.root.join("config.toml");
    let mut targets = instructions(&p);
    targets[1].mcp.push(archive.clone());
    let plan = p.plan(&targets).unwrap();
    assert_eq!(
        plan.known_readers[&path],
        ["codex", "codex/personal", "codex/work"]
    );
    assert!(plan
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::VisibilityExpansion
            && e.entry.as_deref() == Some("archive")
            && e.detail.contains("codex/personal")));
    assert_eq!(plan.effects.tier(), Tier::Confirm);
    let b = binding(&plan, &targets);
    for caller in [
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        assert_eq!(
            authorize(Confirm::IfHighRisk, &caller, &b, &plan.effects, &[])
                .unwrap_err()
                .code,
            "needs_local_confirmation"
        );
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), CONFIG);
    let local = Caller::app(Policy::FULL, Box::new(approved(b.digest().unwrap())));
    let mut changed = targets.clone();
    changed[1].mcp[0].fields["url"] = json!("https://other.paper.invalid/mcp");
    let revised = p.plan(&changed).unwrap();
    assert_eq!(
        authorize(
            Confirm::IfHighRisk,
            &local,
            &binding(&revised, &changed),
            &revised.effects,
            &[]
        )
        .unwrap_err()
        .code,
        "confirmation_stale"
    );
    assert!(
        authorize(Confirm::IfHighRisk, &local, &b, &plan.effects, &[])
            .unwrap()
            .is_some()
    );
    let receipt = p.writer.apply(&p.lock, &plan.changeset).unwrap().unwrap();
    let current = fs::read_to_string(&path).unwrap();
    assert!(current.starts_with(CONFIG));
    let doc: toml::Value = toml::from_str(&current).unwrap();
    let expected: toml::Value = toml::from_str(ARCHIVE).unwrap();
    assert_eq!(
        doc["mcp_servers"]["archive"],
        expected["mcp_servers"]["archive"]
    );
    assert!(doc.get("developer_instructions").is_none());
    assert!(!current.contains("馆内编目"));
    assert_eq!(
        choose_plain(
            p.inspect(Some("personal")),
            "archive",
            "http_headers",
            "X-Locale"
        )
        .fields,
        archive.fields
    );
    let again = p.plan(&targets).unwrap();
    assert!(again.changeset.is_noop());
    assert!(p.writer.apply(&p.lock, &again.changeset).unwrap().is_none());
    let undo = p.writer.rollback_plan(&receipt.id).unwrap();
    p.writer.apply(&p.lock, &undo).unwrap().unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), CONFIG);
}

#[test]
fn stdio_codec_preserves_native_fields_and_unowned_server_cannot_be_overwritten() {
    let p = Paper::new();
    let imported = p.inspect(Some("work"));
    let item = imported
        .import
        .items
        .iter()
        .find(|i| i.id == "printer")
        .unwrap();
    assert!(item.untranslatable.contains(&"paper_tray".to_string()));
    let printer = choose_plain(imported, "printer", "env", "PAPER_SIZE");
    assert_eq!(printer.fields["x"], json!({"enabled":false}));
    assert_eq!(printer.fields["env"]["PAPER_INK"], "${env:PAPER_INK}");
    assert!(printer.fields.get("paper_tray").is_none());
    let mut target = p.binding(Some("work"));
    target.mcp.push(printer);
    let instance = p.instance(Some("work"));
    let rendered = p.host.render(&instance, &target).unwrap();
    let entry = rendered
        .plan
        .ops
        .iter()
        .find_map(|op| match &op.op {
            FileOp::StructKey { pointer, value, .. } if pointer == "/mcp_servers/printer" => {
                value.as_ref()
            }
            _ => None,
        })
        .unwrap();
    let codec = p.adapter.mcp_codec(instance.version.as_deref()).unwrap();
    let merged = codec
        .merge_document(
            Some(CONFIG),
            "printer",
            Some(entry),
            &p.adapter.mcp_extension_schema().field_names(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        toml::from_str::<toml::Value>(&merged).unwrap(),
        toml::from_str::<toml::Value>(CONFIG).unwrap()
    );
    assert_eq!(p.plan(&[target]).unwrap_err().code, "blocked");
    assert_eq!(
        fs::read_to_string(p.root.join("config.toml")).unwrap(),
        CONFIG
    );
}

#[test]
fn secrets_stay_in_host_on_both_paths_and_unapproved_plan_is_inert() {
    let p = Paper::new();
    let token = format!("ghp_{}", "pA9c".repeat(9));
    let native=format!("[mcp_servers.archive]\nurl='https://catalog.paper.invalid/mcp'\nhttp_headers={{Authorization='Bearer {token}'}}\n");
    let path = p.root.join("config.toml");
    fs::write(&path, &native).unwrap();
    let inst = p.instance(Some("work"));
    let view = p.host.open_read_view(&inst).unwrap();
    let visible = String::from_utf8(view.read(&path).unwrap().unwrap()).unwrap();
    assert!(visible.contains("${secret:") && !visible.contains(&token));
    let imported = p.host.import(&inst, &view).unwrap();
    assert!(!imported.secrets.is_empty());
    assert!(!format!("{imported:?}").contains(&token));
    assert!(!serde_json::to_string(&imported.import)
        .unwrap()
        .contains(&token));
    let mut target = p.binding(Some("work"));
    let mut archive = connection(imported.import, "archive");
    archive.fields["headers"]["Authorization"] = json!(format!("Bearer {token}"));
    target.mcp.push(archive);
    let rendered = p.host.render(&inst, &target).unwrap();
    assert!(!rendered.secrets.is_empty());
    assert!(!format!("{rendered:?}").contains(&token));
    let encoded = serde_json::to_string(&rendered.plan).unwrap();
    assert!(encoded.contains("${secret:") && !encoded.contains(&token));
    for kind in [
        EffectKind::SecretDestination,
        EffectKind::VisibilityExpansion,
        EffectKind::McpConnection,
    ] {
        assert!(rendered.plan.effects.0.iter().any(|e| e.kind == kind));
    }
    assert_eq!(fs::read_to_string(path).unwrap(), native);
}

#[test]
fn deny_out_of_scope_reads_writes_and_real_symlink_escape() {
    let p = Paper::new();
    let inst = p.instance(Some("work"));
    let scope = p.host.scope(&inst).unwrap();
    let view = p.host.open_read_view(&inst).unwrap();
    for name in [
        "auth.json",
        "sessions/log",
        "memories_1.sqlite",
        "history.jsonl",
        "skills/.system/helper/SKILL.md",
        "personal.config.toml",
    ] {
        let path = p.root.join(name);
        assert!(!view::allowed(&scope.write, &path));
        assert_eq!(view.read(&path).unwrap_err().code, "out_of_scope");
    }
    assert!(!view::allowed(&scope.write, &p.root.join("skills/legacy")));
    assert!(p.host.scope(&p.instance(Some("../escape"))).is_err());
    let outside = p.home.join("outside.toml");
    fs::write(&outside, PROFILES[0].1).unwrap();
    let profile = p.root.join("work.config.toml");
    symlink(&outside, &profile).unwrap();
    assert_eq!(view.read(&profile).unwrap_err().code, "out_of_scope");
    let targets = instructions(&p);
    assert_eq!(p.plan(&targets).unwrap_err().code, "blocked");
    assert_eq!(fs::read_link(profile).unwrap(), outside);
    assert_eq!(fs::read_to_string(outside).unwrap(), PROFILES[0].1);
}

#[test]
fn paper_connection_uses_the_validated_codex_extension_and_secret_handle() {
    let p = Paper::new();
    let targets = p.targets();
    let work = &targets[1];
    assert_eq!(work.mcp[0].fields["x"], json!({"startup_timeout_sec":30}));
    let r = p.host.render(&p.instance(Some("work")), work).unwrap();
    assert!(r
        .plan
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::SecretDestination));
    let server = r
        .plan
        .ops
        .iter()
        .find_map(|op| match &op.op {
            FileOp::StructKey { pointer, value, .. } if pointer == "/mcp_servers/archive" => {
                value.as_ref()
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(server["startup_timeout_sec"], 30);
    assert_eq!(
        server["http_headers"]["Authorization"],
        "Bearer ${secret:archive-pass}"
    );
    for invalid in [
        json!({"enabled":"false"}),
        json!({"startup_timeout_sec":0}),
        json!({"command":"unexpected"}),
    ] {
        assert!(p
            .host
            .validate_mcp_extension("codex", invalid.as_object().unwrap())
            .is_err());
    }
    assert_eq!(
        fs::read_to_string(p.root.join("config.toml")).unwrap(),
        CONFIG
    );
}

#[test]
fn bearer_only_global_mcp_is_byte_stable_and_native_edits_are_protected() {
    let p = Paper::new();
    let mut targets = instructions(&p);
    let fields = json!({
        "url": "https://catalog.paper.invalid/mcp",
        "headers": {"Authorization": "Bearer ${env:PAPER_ARCHIVE}"},
        "x": {"startup_timeout_sec": 30}
    });
    targets[1].mcp.push(ResolvedMcp {
        id: "archive".into(),
        layer: Layer::Persona,
        transport: "http".into(),
        sha256: sha256_hex(&serde_json::to_vec(&fields).unwrap()),
        fields,
    });
    let plan = p.plan(&targets).unwrap();
    approve(&plan, &targets);
    p.writer.apply(&p.lock, &plan.changeset).unwrap().unwrap();
    let again = p.plan(&targets).unwrap();
    assert!(again.changeset.is_noop());
    assert!(p.writer.apply(&p.lock, &again.changeset).unwrap().is_none());
    let path = p.root.join("config.toml");
    let text = fs::read_to_string(&path).unwrap();
    let edited = text.replace(
        "[mcp_servers.archive]",
        "[mcp_servers.archive]\nbranch = 'east' # local",
    );
    assert_ne!(text, edited);
    fs::write(&path, &edited).unwrap();
    assert_eq!(p.plan(&targets).unwrap_err().code, "external_change");
    assert_eq!(fs::read_to_string(path).unwrap(), edited);
}

#[test]
fn one_note_change_has_exactly_one_codex_destination() {
    let p = Paper::new();
    let targets = instructions(&p);
    let plan = p.plan(&targets).unwrap();
    approve(&plan, &targets);
    p.writer.apply(&p.lock, &plan.changeset).unwrap().unwrap();
    for (id, file) in [
        ("labels", "AGENTS.md"),
        ("catalog", "work.config.toml"),
        ("scrapbook", "personal.config.toml"),
    ] {
        let mut next = targets.clone();
        for note in next
            .iter_mut()
            .flat_map(|t| &mut t.always)
            .filter(|n| n.id == id)
        {
            note.body.push_str("检查日期。");
            note.sha256 = sha256_hex(note.body.as_bytes());
        }
        let update = p.plan(&next).unwrap();
        let paths: Vec<_> = update
            .changeset
            .effective()
            .map(|c| c.path.clone())
            .collect();
        assert_eq!(paths, [p.root.join(file)]);
    }
}

#[test]
fn redirected_shared_skill_is_not_followed_or_replaced() {
    let p = Paper::new();
    let targets = instructions(&p);
    let plan = p.plan(&targets).unwrap();
    approve(&plan, &targets);
    p.writer.apply(&p.lock, &plan.changeset).unwrap().unwrap();
    let link = p.shared.join("folio");
    let foreign = p.home.join("other-skill");
    fs::create_dir(&foreign).unwrap();
    fs::write(foreign.join("SKILL.md"), "foreign").unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&foreign, &link).unwrap();
    assert_eq!(p.plan(&targets).unwrap_err().code, "external_change");
    assert_eq!(fs::read_link(&link).unwrap(), foreign);
    assert_eq!(
        fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign"
    );
}

#[test]
fn codex_mcp_options_do_not_leak_to_other_agents() {
    let p = Paper::new();
    let (lib, approved) = p.library();
    let reviewed = lib.reviewed(&approved).unwrap();
    let mut target = p.binding(Some("work"));
    target.agent = "hermes".into();
    let resolved = compose::resolve(&reviewed, target, None, &BTreeMap::new()).unwrap();
    let archive = &resolved.target.mcp[0];
    assert_eq!(archive.id, "archive");
    assert!(archive.fields.get("x").is_none());
    assert!(!archive.fields.to_string().contains("startup_timeout_sec"));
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

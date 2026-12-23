//! B4 acceptance tests: Claude Code first-party manifest and contract samples.
//!
//! Covers every B4 & B4–B6 acceptance requirement against temporary directories and fictional
//! configurations only (never touches real user agent profiles or 0.7 directories):
//! - Two roots (`~/.claude` and `~/.claude-personal`) with distinct `CLAUDE.md` and persona sets
//! - On-demand notes (common as skill `SKILL.md`, persona as resident index line)
//! - Shared skills via real filesystem symlinks (`~/.claude-personal/skills -> ~/.claude/skills`)
//!   and install-mode conflict blocking (Symlink vs Copy)
//! - Trusted import scope (`targets.x.claude-code.import_roots`) + external `@import` and
//!   dynamic `` !`cmd` `` effect reporting
//! - Partial `/mcpServers` merge in `~/.claude.json` (default root) and `{home}/.claude.json`
//!   (custom root), preserving `oauthAccount`, `projects`, `theme`, sibling servers and unknown
//!   fields while keeping secret values out of adapter input and all outputs
//! - Full adapter contract matrix: round-trip, unknown fields preserved, idempotency (zero
//!   writes), hand-edit blocking, rollback, interruption recovery, missing capability degradation,
//!   unknown-version read-only pause, out-of-scope refusal
//! - Coordinator-required `PathGuard` counterexamples: `~/.claude.json` read/write succeeds with
//!   sibling `~/.continuo` present, while sibling files under home and `~/.continuo` paths remain
//!   strictly refused.
use continuo_core::v2::{
    adapter::{
        self, first_party,
        host::{AdapterHost, HostView},
        manifest,
        planner::{self, PhysicalPaths, PlanConflict, TargetPlan},
        transforms,
    },
    contract::{
        authorize, owner::testing::approve, sha256_hex, Caller, Confirm, ConfirmationBinding,
        ConfirmationRequest, Decision, EffectKind, EntryKind, ImportClass, ImportContent, Instance,
        Layer, LegacyDirs, LocalConfirmer, LocalPaths, MemoryView, PathGuard, Policy, ReadOnlyView,
        Recovery, ResolvedMcp, ResolvedNote, ResolvedOnDemand, ResolvedSkill, ResolvedTarget,
        ScopedView, SkillFile, SkillInstall, Support, Tier, TxLock,
    },
    service::{Service, ServiceEnv},
    writer::Writer,
};
use serde_json::{json, Map, Value};
use std::{fs, path::Path};

struct Approve;
impl LocalConfirmer for Approve {
    fn confirm(&self, request: &ConfirmationRequest) -> Decision {
        approve(request)
    }
}

const SAMPLES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/v2/adapter/first_party/claude-code/samples"
);

fn sample(rel: &str) -> String {
    fs::read_to_string(Path::new(SAMPLES).join(rel)).unwrap()
}

fn note(id: &str, layer: Layer, body: &str) -> ResolvedNote {
    ResolvedNote {
        id: id.into(),
        layer,
        title: id.into(),
        body: body.into(),
        sha256: sha256_hex(body.as_bytes()),
    }
}

fn target(id: &str, home: &Path) -> ResolvedTarget {
    ResolvedTarget {
        layout: "mini-daily".into(),
        id: id.into(),
        agent: "claude-code".into(),
        home: home.to_path_buf(),
        native_profile: None,
        persona: None,
        install: SkillInstall::Symlink,
        always: vec![],
        on_demand: vec![],
        manual: vec![],
        skills: vec![],
        mcp: vec![],
        extension: Map::new(),
    }
}

fn instance(home: &Path, version: Option<&str>) -> Instance {
    Instance {
        agent: "claude-code".into(),
        home: home.to_path_buf(),
        native_profile: None,
        version: version.map(str::to_string),
        read_only: false,
    }
}

fn writer_setup(home: &Path) -> (LocalPaths, PathGuard, Writer) {
    let paths = LocalPaths::for_home(home);
    let guard = PathGuard::new(home.to_path_buf(), LegacyDirs::new(home, None)).unwrap();
    let writer = Writer::new(&paths);
    (paths, guard, writer)
}

// ---------------------------------------------------------------------------------------------
// 1. Two roots (`CLAUDE.md`), shared skills via real filesystem symlink, on-demand modes,
//    and install-mode conflict blocking

#[test]
fn two_roots_claude_md_shared_symlink_skills_and_on_demand_notes() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let work_root = home.join(".claude");
    let personal_root = home.join(".claude-personal");
    let repo_skill = home.join("repo/skills/folio");
    let repo_palette = home.join("repo/notes/palette.md");
    let repo_captions = home.join("repo/notes/captions.md");

    fs::create_dir_all(work_root.join("skills")).unwrap();
    fs::create_dir_all(&personal_root).unwrap();
    fs::create_dir_all(&repo_skill).unwrap();
    fs::create_dir_all(repo_palette.parent().unwrap()).unwrap();

    // Real filesystem symlink: ~/.claude-personal/skills -> ~/.claude/skills
    #[cfg(unix)]
    std::os::unix::fs::symlink(work_root.join("skills"), personal_root.join("skills")).unwrap();

    let folio_md = sample("skills/folio/SKILL.md");
    fs::write(repo_skill.join("SKILL.md"), &folio_md).unwrap();
    fs::write(work_root.join("CLAUDE.md"), sample("native.work.CLAUDE.md")).unwrap();
    fs::write(
        personal_root.join("CLAUDE.md"),
        sample("native.personal.CLAUDE.md"),
    )
    .unwrap();
    fs::write(&repo_palette, "Color palette notes.\n").unwrap();
    fs::write(&repo_captions, "Exhibition caption rules.\n").unwrap();

    let host = AdapterHost::new(&home);
    let inst_work = instance(&work_root, Some("2.1.341"));
    let inst_personal = instance(&personal_root, Some("2.1.341"));

    let common_labels = note("labels", Layer::Common, "Keep labels short.\n");
    let work_catalog = note("catalog", Layer::Persona, "Catalog work conventions.\n");
    let personal_scrap = note("scrapbook", Layer::Persona, "Personal sketch tone.\n");

    let folio_skill = |install| ResolvedSkill {
        id: "folio".into(),
        layer: Layer::Common,
        root: "skills/folio".into(),
        install,
        sha256: sha256_hex(folio_md.as_bytes()),
        source: repo_skill.clone(),
        files: vec![SkillFile {
            path: "SKILL.md".into(),
            sha256: sha256_hex(folio_md.as_bytes()),
            executable: false,
            len: folio_md.len() as u64,
        }],
    };
    let palette_od = ResolvedOnDemand {
        id: "palette".into(),
        layer: Layer::Common,
        path: repo_palette.clone(),
        when: "When picking paper colors".into(),
        title: "Palette".into(),
        body: "Use archival ink tones.\n".into(),
        sha256: sha256_hex(b"Use archival ink tones.\n"),
        paths: Vec::new(),
    };
    let captions_od = ResolvedOnDemand {
        id: "captions".into(),
        layer: Layer::Persona,
        path: repo_captions.clone(),
        when: "When writing exhibit captions".into(),
        title: "Captions".into(),
        body: "Keep captions under 20 words.\n".into(),
        sha256: sha256_hex(b"Keep captions under 20 words.\n"),
        paths: Vec::new(),
    };

    let mut t_work = target("claude-work", &work_root);
    t_work.persona = Some("work".into());
    t_work.always = vec![common_labels.clone(), work_catalog];
    t_work.on_demand = vec![palette_od.clone(), captions_od];
    t_work.skills = vec![folio_skill(SkillInstall::Symlink)];
    t_work
        .extension
        .insert("import_roots".into(), json!(["~/paper-refs"]));

    let mut t_personal = target("claude-personal", &personal_root);
    t_personal.persona = Some("personal".into());
    t_personal.always = vec![common_labels, personal_scrap];
    t_personal.on_demand = vec![palette_od];
    t_personal.skills = vec![folio_skill(SkillInstall::Symlink)];

    let r_work = host.render(&inst_work, &t_work).unwrap();
    let r_personal = host.render(&inst_personal, &t_personal).unwrap();
    assert!(!r_work.plan.blocked());
    assert!(!r_personal.plan.blocked());

    let targets = vec![
        TargetPlan {
            target_id: "claude-work".into(),
            plan: r_work.plan.clone(),
            write_scope: r_work.scope.write.clone(),
            read_paths: vec![work_root.join("CLAUDE.md"), work_root.join("skills")],
            skills: t_work.skills.clone(),
        },
        TargetPlan {
            target_id: "claude-personal".into(),
            plan: r_personal.plan.clone(),
            write_scope: r_personal.scope.write.clone(),
            read_paths: vec![
                personal_root.join("CLAUDE.md"),
                personal_root.join("skills"),
            ],
            skills: t_personal.skills.clone(),
        },
    ];

    let resolver = PhysicalPaths::from_fs();
    let mut read_scopes = r_work.scope.write.clone();
    read_scopes.extend(r_personal.scope.write.clone());
    let view = HostView::open(&read_scopes, &[]).unwrap();
    let (paths, guard, writer) = writer_setup(&home);
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let owned = writer.ownership().unwrap();

    let merged = planner::plan(&targets, &[], &resolver, &view, None, &owned).unwrap();
    // Apply through A3 Writer onto real temporary disk!
    let receipt = writer
        .apply(&lock, &merged.changeset)
        .unwrap()
        .expect("first apply must write");
    assert!(receipt.writes >= 4);

    // 1. Both CLAUDE.md files keep outside text and have distinct persona blocks!
    let work_md = fs::read_to_string(work_root.join("CLAUDE.md")).unwrap();
    let personal_md = fs::read_to_string(personal_root.join("CLAUDE.md")).unwrap();
    assert!(work_md.contains("# Work desk notes"));
    assert!(work_md.contains("Keep labels short."));
    assert!(work_md.contains("Catalog work conventions."));
    assert!(work_md.contains("Captions: When writing exhibit captions"));
    assert!(!work_md.contains("Personal sketch tone."));

    assert!(personal_md.contains("# Trip notebook"));
    assert!(personal_md.contains("Keep labels short."));
    assert!(personal_md.contains("Personal sketch tone."));
    assert!(!personal_md.contains("Catalog work conventions."));
    assert!(!personal_md.contains("Captions:"));

    // 2. Shared physical skill symlink written ONCE and readable through BOTH roots!
    let link_work = work_root.join("skills/folio");
    let link_personal = personal_root.join("skills/folio");
    assert!(fs::symlink_metadata(&link_work)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_link(&link_work).unwrap(), repo_skill);
    assert_eq!(
        fs::read_to_string(link_personal.join("SKILL.md")).unwrap(),
        folio_md
    );

    // 3. Common on-demand `palette` rendered as shared skill SKILL.md!
    let palette_skill = fs::read_to_string(work_root.join("skills/palette/SKILL.md")).unwrap();
    assert!(palette_skill.contains("name: palette"));
    assert!(palette_skill.contains("When picking paper colors"));
    assert!(palette_skill.contains("Use archival ink tones."));

    // 4. Idempotency: re-planning & re-applying produces ZERO writes (Ok(None))!
    let view2 = HostView::open(&read_scopes, &[]).unwrap();
    let owned2 = writer.ownership().unwrap();
    let merged2 = planner::plan(&targets, &[], &resolver, &view2, None, &owned2).unwrap();
    assert!(merged2.changeset.is_noop());
    assert!(writer.apply(&lock, &merged2.changeset).unwrap().is_none());

    // 5. Install-mode conflict (work = Symlink, personal = Copy on shared symlinked skills dir) -> BLOCKED!
    let swatches_skill = |install| ResolvedSkill {
        id: "swatches".into(),
        layer: Layer::Common,
        root: "skills/swatches".into(),
        install,
        sha256: sha256_hex(folio_md.as_bytes()),
        source: repo_skill.clone(),
        files: vec![SkillFile {
            path: "SKILL.md".into(),
            sha256: sha256_hex(folio_md.as_bytes()),
            executable: false,
            len: folio_md.len() as u64,
        }],
    };
    let mut t_work_sw = target("claude-work", &work_root);
    t_work_sw.skills = vec![swatches_skill(SkillInstall::Symlink)];
    let mut t_personal_sw = target("claude-personal", &personal_root);
    t_personal_sw.skills = vec![swatches_skill(SkillInstall::Copy)];
    let r_work_sw = host.render(&inst_work, &t_work_sw).unwrap();
    let r_personal_sw = host.render(&inst_personal, &t_personal_sw).unwrap();
    let conflict_targets = vec![
        TargetPlan {
            target_id: "claude-work".into(),
            plan: r_work_sw.plan,
            write_scope: r_work_sw.scope.write,
            read_paths: vec![work_root.join("skills")],
            skills: t_work_sw.skills,
        },
        TargetPlan {
            target_id: "claude-personal".into(),
            plan: r_personal_sw.plan,
            write_scope: r_personal_sw.scope.write,
            read_paths: vec![personal_root.join("skills")],
            skills: t_personal_sw.skills,
        },
    ];
    let src_view = MemoryView::new().file(repo_skill.join("SKILL.md"), folio_md.into_bytes());
    let outcome = planner::inspect(
        &conflict_targets,
        &[],
        &resolver,
        &view2,
        Some(&src_view),
        &owned2,
    )
    .unwrap();
    assert!(outcome
        .conflicts
        .iter()
        .any(|c| matches!(c, PlanConflict::InstallMode { .. })));
}

/// Host-internal raw read view used only by `transforms::changeset` during tests when the
/// existing native file (`~/.claude.json`) legitimately contains unrelated credentials (e.g.
/// `oauthAccount` or an unmanaged server's `Bearer` header) that must be preserved untouched.
/// Never passed to any adapter.
struct RawMaterializeView;

impl ReadOnlyView for RawMaterializeView {
    fn read(&self, path: &Path) -> continuo_core::Result<Option<Vec<u8>>> {
        match fs::read(path) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn stat(
        &self,
        path: &Path,
    ) -> continuo_core::Result<Option<continuo_core::v2::contract::Stat>> {
        use std::os::unix::fs::PermissionsExt;
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let ft = meta.file_type();
        let (kind, link) = if ft.is_symlink() {
            (
                continuo_core::v2::contract::NodeKind::Symlink,
                Some(fs::read_link(path)?),
            )
        } else if ft.is_dir() {
            (continuo_core::v2::contract::NodeKind::Dir, None)
        } else {
            (continuo_core::v2::contract::NodeKind::File, None)
        };
        let mode = if kind == continuo_core::v2::contract::NodeKind::Symlink {
            0
        } else {
            meta.permissions().mode() & 0o7777
        };
        Ok(Some(continuo_core::v2::contract::Stat {
            kind,
            len: if kind == continuo_core::v2::contract::NodeKind::File {
                meta.len()
            } else {
                0
            },
            mode,
            executable: kind == continuo_core::v2::contract::NodeKind::File && mode & 0o111 != 0,
            link,
        }))
    }

    fn list(&self, _dir: &Path) -> continuo_core::Result<Vec<String>> {
        Ok(vec![])
    }
}

// ---------------------------------------------------------------------------------------------
// 2. Partial `/mcpServers` merge, preserving `oauthAccount`/`projects`/unknown fields,
//    custom root `{home}/.claude.json`, zero secret leakage on import & render, rollback &
//    hand-edit blocking

#[test]
fn mcp_partial_merge_preserves_account_and_unknown_subtrees_blocks_hand_edits_and_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let default_root = home.join(".claude");
    let custom_root = home.join(".claude-personal");
    fs::create_dir_all(&default_root).unwrap();
    fs::create_dir_all(&custom_root).unwrap();

    // Place the contract sample `native.claude.json` at `~/.claude.json`.
    let claude_json = home.join(".claude.json");
    let original_json = sample("native.claude.json");
    fs::write(&claude_json, &original_json).unwrap();
    fs::write(default_root.join("CLAUDE.md"), sample("native.CLAUDE.md")).unwrap();

    let host = AdapterHost::new(&home);
    let inst_default = instance(&default_root, Some("2.1.341"));
    let inst_custom = instance(&custom_root, Some("2.1.341"));

    // Default root `~/.claude` maps MCP to `~/.claude.json`; custom root maps to `{home}/.claude.json`.
    let scope_default = host.scope(&inst_default).unwrap();
    let scope_custom = host.scope(&inst_custom).unwrap();
    assert!(scope_default
        .fields
        .iter()
        .any(|f| f.path == home.join(".claude.json")));
    assert!(scope_custom
        .fields
        .iter()
        .any(|f| f.path == custom_root.join(".claude.json")));

    // Import through HostView: verify secrets & account subtrees NEVER reach adapter or outputs.
    // Also test credential-shaped dynamic tokens (`ghp_...`, `sk-ant-...`, `xoxb-...`).
    let dyn_oauth = format!("ghp_{}", "A1b2C3d4".repeat(5));
    let dyn_bearer = format!("sk-ant-{}", "X9y8Z7w6".repeat(4));
    let dyn_env = format!("xoxb-{}", "5555666677".repeat(2));
    let with_real_shapes = original_json
        .replace("fictional-oauth-access-value-not-real-0001", &dyn_oauth)
        .replace("fictional-bearer-value-not-real-0001", &dyn_bearer)
        .replace("fictional-env-secret-value-not-real-0001", &dyn_env);
    fs::write(&claude_json, &with_real_shapes).unwrap();

    let import_view = host.open_read_view(&inst_default).unwrap();
    let seen_by_adapter =
        String::from_utf8(import_view.read(&claude_json).unwrap().unwrap()).unwrap();
    assert!(!seen_by_adapter.contains("oauthAccount"));
    assert!(!seen_by_adapter.contains("projects"));
    assert!(!seen_by_adapter.contains("theme"));
    assert!(!seen_by_adapter.contains("headersHelper"));
    for secret in [
        &dyn_oauth,
        &dyn_bearer,
        &dyn_env,
        "fictional-query-key-998877",
    ] {
        assert!(!seen_by_adapter.contains(secret));
    }

    let imported = host.import(&inst_default, &import_view).unwrap();
    let import_json = serde_json::to_string(&imported.import).unwrap();
    let debug_ledger = format!("{:?}", imported.secrets);
    for secret in [
        &dyn_oauth,
        &dyn_bearer,
        &dyn_env,
        "fictional-query-key-998877",
    ] {
        assert!(
            !import_json.contains(secret),
            "secret leaked into ImportSet"
        );
        assert!(!debug_ledger.contains(secret), "secret leaked into Debug");
    }
    let archive_import = imported
        .import
        .items
        .iter()
        .find(|i| i.id == "archive")
        .expect("archive imported");
    assert_eq!(archive_import.kind, EntryKind::Mcp);
    assert!(archive_import.secrets.len() >= 2);
    assert!(archive_import
        .untranslatable
        .contains(&"headersHelper".to_string()));
    assert!(archive_import
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::McpConnection));
    assert!(archive_import
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::SecretDestination));

    // Restore exact contract sample `native.claude.json` and render `samples/mcp.json` into it.
    fs::write(&claude_json, &original_json).unwrap();
    let mcp_sample: Value = serde_json::from_str(&sample("mcp.json")).unwrap();
    let mut tgt = target("claude-work", &default_root);
    tgt.always.push(note("tone", Layer::Common, "Be clear.\n"));
    tgt.mcp.push(ResolvedMcp {
        id: mcp_sample["id"].as_str().unwrap().into(),
        layer: Layer::Common,
        transport: mcp_sample["transport"].as_str().unwrap().into(),
        fields: mcp_sample["fields"].clone(),
        sha256: sha256_hex(sample("mcp.json").as_bytes()),
    });

    let rendered = host.render(&inst_default, &tgt).unwrap();
    assert!(!rendered.plan.blocked());
    assert!(rendered
        .plan
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::McpConnection && e.entry.as_deref() == Some("archive")));
    assert_eq!(rendered.plan.effects.tier(), Tier::Confirm);

    // Apply via A3 Writer using host-internal raw materialization view (never given to adapter)
    // so unrelated subtrees (`oauthAccount`, `projects`, unmanaged servers) are preserved verbatim.
    let (paths, guard, writer) = writer_setup(&home);
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let cs =
        transforms::changeset(&rendered.plan, &rendered.scope.write, &RawMaterializeView).unwrap();
    let receipt = writer.apply(&lock, &cs).unwrap().expect("writes files");
    assert_eq!(receipt.writes, 2);

    // Written `~/.claude.json` matches `samples/rendered.claude.json` exactly!
    let actual_json: Value =
        serde_json::from_str(&fs::read_to_string(&claude_json).unwrap()).unwrap();
    let expected_json: Value = serde_json::from_str(&sample("rendered.claude.json")).unwrap();
    assert_eq!(actual_json, expected_json);

    // Re-apply is idempotent (zero writes).
    let cs2 =
        transforms::changeset(&rendered.plan, &rendered.scope.write, &RawMaterializeView).unwrap();
    assert!(cs2.is_noop());
    assert!(writer.apply(&lock, &cs2).unwrap().is_none());

    // Hand-edit `/mcpServers/archive` -> blocked (`external_change`), never overwritten!
    let mut hand_edited = actual_json.clone();
    hand_edited["mcpServers"]["archive"]["url"] = json!("https://hand-edited.paper.invalid/mcp");
    fs::write(
        &claude_json,
        serde_json::to_string_pretty(&hand_edited).unwrap() + "\n",
    )
    .unwrap();
    let cs3 =
        transforms::changeset(&rendered.plan, &rendered.scope.write, &RawMaterializeView).unwrap();
    assert_eq!(
        transforms::check_owned(&rendered.plan, &cs3, &writer.ownership().unwrap())
            .unwrap_err()
            .code,
        "external_change"
    );

    // Restore post-apply bytes and test rollback restores exact original `native.claude.json` & `CLAUDE.md`!
    fs::write(
        &claude_json,
        serde_json::to_string_pretty(&actual_json).unwrap() + "\n",
    )
    .unwrap();
    let rb_plan = writer.rollback_plan(&receipt.id).unwrap();
    let rb_receipt = writer.apply(&lock, &rb_plan).unwrap().unwrap();
    assert_eq!(rb_receipt.reverts.as_deref(), Some(receipt.id.as_str()));
    assert_eq!(fs::read_to_string(&claude_json).unwrap(), original_json);
    assert_eq!(
        fs::read_to_string(default_root.join("CLAUDE.md")).unwrap(),
        sample("native.CLAUDE.md")
    );
}

// ---------------------------------------------------------------------------------------------
// 3. External `@import` and dynamic `` !`cmd` `` effects, trusted import_roots validation,
//    missing capability degradation, unknown-version read-only pause, and interruption recovery

#[test]
fn effects_extensions_degradation_unknown_version_and_interruption_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let root = home.join(".claude");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("CLAUDE.md"), sample("native.work.CLAUDE.md")).unwrap();

    let host = AdapterHost::new(&home);
    let inst = instance(&root, Some("2.1.341"));

    // 1. Import detects both ExternalReference (@import) and DynamicCommand (!`cmd`) -> Attention.
    let view = host.open_read_view(&inst).unwrap();
    let imported = host.import(&inst, &view).unwrap();
    let item = imported
        .import
        .items
        .iter()
        .find(|i| i.class == ImportClass::External)
        .expect("external note");
    assert!(item
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::ExternalReference));
    assert!(item
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::DynamicCommand));
    assert!(item
        .effects
        .0
        .iter()
        .all(|e| !e.detail.contains("git status")));

    // Rendering the same text reports both effects and requires local confirmation (`Tier::Confirm`).
    let ImportContent::Note { markdown } = &item.content else {
        panic!("note content expected");
    };
    let mut risky_tgt = target("claude-work", &root);
    risky_tgt
        .always
        .push(note("work-rules", Layer::Persona, markdown));
    let risky_render = host.render(&inst, &risky_tgt).unwrap();
    assert_eq!(risky_render.plan.effects.tier(), Tier::Confirm);
    let binding =
        ConfirmationBinding::new("local.apply", vec!["claude-work".into()], "b", "v", "o");
    assert_eq!(
        authorize(
            Confirm::IfHighRisk,
            &Caller::mcp(Policy::FULL),
            &binding,
            &risky_render.plan.effects,
            &["apply CLAUDE.md".into()],
        )
        .unwrap_err()
        .code,
        "needs_local_confirmation"
    );

    // 2. `targets.x.claude-code` (`import_roots`, `mcp_config`) validates portable paths and
    //    rejects absolute local paths & secrets (counterexample: local path never enters commit).
    let mut good_ext = Map::new();
    good_ext.insert(
        "import_roots".into(),
        json!(["~/paper-refs", "${var:studio}/refs"]),
    );
    good_ext.insert("mcp_config".into(), json!("home"));
    let validated = host
        .validate_target_extension("claude-code", &good_ext)
        .unwrap();
    assert_eq!(validated["mcp_config"], json!("home"));

    for bad in [
        json!(["/Users/fictional/paper-refs"]),
        json!(["/home/fictional/refs"]),
        json!(["${secret:some-key}"]),
    ] {
        let mut ext = Map::new();
        ext.insert("import_roots".into(), bad);
        assert_eq!(
            host.validate_target_extension("claude-code", &ext)
                .unwrap_err()
                .code,
            "blocked"
        );
    }

    // 3. Missing capability degradation: `native_profile` and stdio MCP `cwd` are blocked.
    let mut bad_caps = target("claude-work", &root);
    bad_caps.native_profile = Some("work".into());
    bad_caps.mcp.push(ResolvedMcp {
        id: "runner".into(),
        layer: Layer::Common,
        transport: "stdio".into(),
        fields: json!({
            "transport": "stdio",
            "command": "runner-mcp",
            "args": [],
            "cwd": "~/studio"
        }),
        sha256: "f".repeat(64),
    });
    let degraded = host.render(&inst, &bad_caps).unwrap();
    assert!(degraded.plan.blocked());
    assert!(degraded
        .plan
        .degradations
        .iter()
        .any(|d| d.item == "claude-work" && d.support == Support::Blocked));
    assert!(degraded
        .plan
        .degradations
        .iter()
        .any(|d| d.item == "runner" && d.support == Support::Blocked));

    // 4. Unknown / unverified versions (`3.0.0`, `0.9.0`, `unknown`) pause writes (read-only),
    //    while `import` still works.
    for ver in ["3.0.0", "0.9.0", "unknown-build"] {
        let ro_inst = instance(&root, Some(ver));
        assert!(host.prepare_instance(&ro_inst).read_only, "{ver}");
        assert!(host.scope(&ro_inst).unwrap().write.is_empty(), "{ver}");
        let ro_view = host.open_read_view(&ro_inst).unwrap();
        assert!(!host
            .import(&ro_inst, &ro_view)
            .unwrap()
            .import
            .items
            .is_empty());
        let mut plain = target("claude-work", &root);
        plain.always.push(note("tone", Layer::Common, "Brief.\n"));
        let ro_plan = host.render(&ro_inst, &plain).unwrap();
        assert!(ro_plan.plan.blocked(), "{ver}");
        assert_eq!(ro_plan.plan.effects.tier(), Tier::Pause, "{ver}");
    }

    // 5. Interruption recovery via A3 Writer fault injection (`apply`/`readback` -> `recover` completes).
    let mut clean_tgt = target("claude-work", &root);
    clean_tgt
        .always
        .push(note("tone", Layer::Common, "Recoverable rule.\n"));
    let clean_render = host.render(&inst, &clean_tgt).unwrap();
    let (paths, guard, writer) = writer_setup(&home);
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let write_view = HostView::open(&clean_render.scope.write, &[]).unwrap();
    let cs =
        transforms::changeset(&clean_render.plan, &clean_render.scope.write, &write_view).unwrap();

    let faulty = writer
        .clone()
        .with_fault(|phase, step| phase == "apply" && step == "readback");
    assert!(faulty.apply(&lock, &cs).is_err());

    // Subsequent apply without recovery is refused (`journal_pending`).
    assert_eq!(
        writer.apply(&lock, &cs).unwrap_err().code,
        "journal_pending"
    );

    // Recovery finishes the interrupted write cleanly and records the receipt.
    let report = writer.recover(&lock).unwrap();
    assert!(matches!(report.action, Recovery::Completed { .. }));
    assert!(fs::read_to_string(root.join("CLAUDE.md"))
        .unwrap()
        .contains("Recoverable rule."));
}

// ---------------------------------------------------------------------------------------------
// 4. Coordinator-mandated PathGuard counterexamples:
//    (A) `~/.claude.json` can be read/written via Service / HostView / Writer even when sibling
//        `~/.continuo` exists in the temporary HOME;
//    (B) Sibling files under HOME (`~/.zshrc`, `~/.secret`) and ANY path under `~/.continuo`
//        (and tree scopes over HOME itself) remain strictly refused (`out_of_scope` /
//        `legacy_path_refused`), and Claude runtime excludes (`projects/`, `.credentials.json`)
//        are refused.

#[test]
fn path_guard_allows_only_declared_claude_json_and_refuses_home_siblings_and_legacy_dir() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("fake-home");
    let claude_dir = home.join(".claude");
    let legacy_dir = home.join(".continuo");
    fs::create_dir_all(claude_dir.join("projects/p1")).unwrap();
    // What npm leaves: the version without starting a program.
    let package = home.join(".local/lib/node_modules/@anthropic-ai/claude-code");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"@anthropic-ai/claude-code","version":"2.1.143"}"#,
    )
    .unwrap();
    fs::create_dir_all(&legacy_dir).unwrap();

    fs::write(claude_dir.join("CLAUDE.md"), "# Paper desk rules\n").unwrap();
    fs::write(claude_dir.join(".credentials.json"), "{\"oauth\":\"nope\"}").unwrap();
    fs::write(claude_dir.join("projects/p1/session.jsonl"), "{}\n").unwrap();
    fs::write(home.join(".zshrc"), "export SECRET_STUFF=1\n").unwrap();
    fs::write(legacy_dir.join("vault.sqlite"), b"0.7 sentinel").unwrap();

    // (A) Through Service::call: `repo.init` + `local.scan` + `import.preview` + `import.commit`
    //     + `local.plan` + `local.apply` SUCCEED on `~/.claude` even though `scope` includes
    //     `PathScope { root: home, files: [".claude.json"], trees: [] }` AND `~/.continuo` sits
    //     as a sibling!
    let legacy = LegacyDirs::new(&home, None);
    let env = ServiceEnv::new(home.clone(), legacy.clone()).unwrap();
    let service = Service::new(env);
    let caller = Caller::cli_batch(Policy::FULL);

    let repo_dir = home.join("continuo-home");
    service
        .call(
            &caller,
            "repo.init",
            json!({"repo": repo_dir.to_str().unwrap(), "device": "mini"}),
        )
        .unwrap();
    let scan = service.call(&caller, "local.scan", json!({})).unwrap();
    assert_eq!(scan["instances"][0]["agent"], "claude-code");
    let preview = service
        .call(
            &caller,
            "import.preview",
            json!({"agent": "claude-code", "root": "~/.claude"}),
        )
        .unwrap();
    let digest = preview["digest"].as_str().unwrap().to_string();
    service
        .call(
            &caller,
            "import.commit",
            json!({"agent": "claude-code", "root": "~/.claude", "preview": digest}),
        )
        .unwrap();
    let plan = service.call(&caller, "local.plan", json!({})).unwrap();
    // The first apply of a landing starts the automatic writes there: a person confirms it.
    let person = Caller::cli_interactive(Policy::FULL, Box::new(Approve));
    service
        .call(
            &person,
            "local.apply",
            json!({"plan": plan["binding"].as_str().unwrap()}),
        )
        .unwrap();

    // Now place `~/.claude.json` and verify HostView + Writer can both read and write it while
    // `~/.continuo` sits next door.
    fs::write(home.join(".claude.json"), sample("native.claude.json")).unwrap();
    let host = AdapterHost::new(&home);
    let inst = instance(&claude_dir, Some("2.1.341"));
    let scope = host.scope(&inst).unwrap();
    let hv = host.open_read_view(&inst).unwrap();
    assert!(hv.read(&home.join(".claude.json")).unwrap().is_some());

    let (paths, guard, writer) = writer_setup(&home);
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let mut tgt = target("claude-work", &claude_dir);
    let mcp_sample: Value = serde_json::from_str(&sample("mcp.json")).unwrap();
    tgt.mcp.push(ResolvedMcp {
        id: "archive".into(),
        layer: Layer::Common,
        transport: "http".into(),
        fields: mcp_sample["fields"].clone(),
        sha256: "1".repeat(64),
    });
    let rendered = host.render(&inst, &tgt).unwrap();
    let cs =
        transforms::changeset(&rendered.plan, &rendered.scope.write, &RawMaterializeView).unwrap();
    assert!(writer.apply(&lock, &cs).unwrap().is_some());
    assert!(fs::read_to_string(home.join(".claude.json"))
        .unwrap()
        .contains("${ARCHIVE_PASS}"));

    // (B) Counterexamples:
    // 1. Sibling files in home (`~/.zshrc`) and excluded Claude runtime paths are REFUSED (`out_of_scope`).
    assert_eq!(
        hv.read(&home.join(".zshrc")).unwrap_err().code,
        "out_of_scope"
    );
    assert_eq!(hv.list(&home).unwrap_err().code, "out_of_scope");
    assert_eq!(
        hv.read(&claude_dir.join(".credentials.json"))
            .unwrap_err()
            .code,
        "out_of_scope"
    );
    assert_eq!(
        hv.read(&claude_dir.join("projects/p1/session.jsonl"))
            .unwrap_err()
            .code,
        "out_of_scope"
    );
    // ScopedView on the same scope also refuses `~/.zshrc` and listing `home`.
    let sv = ScopedView::new(&scope.read).unwrap();
    assert_eq!(
        sv.read(&home.join(".zshrc")).unwrap_err().code,
        "out_of_scope"
    );
    assert_eq!(sv.list(&home).unwrap_err().code, "out_of_scope");

    // 2. `~/.continuo` and any path inside it (and home itself as a directory/tree) are REFUSED (`legacy_path_refused`)!
    assert_eq!(guard.verify(&home).unwrap_err().code, "legacy_path_refused");
    assert_eq!(
        guard.verify_node(&legacy_dir).unwrap_err().code,
        "legacy_path_refused"
    );
    assert_eq!(
        guard
            .verify_node(&legacy_dir.join("vault.sqlite"))
            .unwrap_err()
            .code,
        "legacy_path_refused"
    );
    // Even through `Service::call`: passing `~` or `~/.continuo` as import root is refused!
    assert_eq!(
        service
            .call(
                &caller,
                "import.preview",
                json!({"agent": "claude-code", "root": home.to_str().unwrap()})
            )
            .unwrap_err()
            .code,
        "legacy_path_refused"
    );
    assert_eq!(
        service
            .call(
                &caller,
                "import.preview",
                json!({"agent": "claude-code", "root": legacy_dir.to_str().unwrap()})
            )
            .unwrap_err()
            .code,
        "legacy_path_refused"
    );
    // A symlink inside `.claude` pointing at `~/.continuo/vault.sqlite` is refused (`out_of_scope` / `legacy_path_refused`)!
    #[cfg(unix)]
    {
        let sneaky = claude_dir.join("skills/leak");
        fs::create_dir_all(claude_dir.join("skills")).unwrap();
        std::os::unix::fs::symlink(legacy_dir.join("vault.sqlite"), &sneaky).unwrap();
        assert_eq!(hv.read(&sneaky).unwrap_err().code, "out_of_scope");
        assert_eq!(guard.verify(&sneaky).unwrap_err().code, "out_of_scope");
    }

    // Legacy 0.7 sentinel file remained completely untouched.
    assert_eq!(
        fs::read(legacy_dir.join("vault.sqlite")).unwrap(),
        b"0.7 sentinel"
    );

    // Confirm the built-in manifest passes independent API validation cleanly.
    let summary = manifest::validate(first_party::manifest("claude-code").unwrap()).unwrap();
    assert_eq!(summary.info.id, "claude-code");
    assert_eq!(summary.info.api, manifest::ADAPTER_API);
    let _ = adapter::builtin("claude-code").unwrap();
}

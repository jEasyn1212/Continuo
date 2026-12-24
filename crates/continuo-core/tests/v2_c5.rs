//! C5 · three-agent atomic takeover & full revert integration & counterexample tests.
//!
//! Runs strictly in isolated temporary HOMEs, fake config roots, fake merge drivers, fake
//! legacy directories/markers, and a temporary bare Git remote. NEVER touches real agent
//! profiles, `~/.continuo`, `~/my-hub`, `~/my-core`, `~/my-skills`, or `~/.task`.
#![cfg(unix)]

mod c5_revert;
mod c5_skills;
use continuo_core::{
    format_v1::{Demand, Set},
    v2::{
        adapter::{host::AdapterHost, planner::KnownReader, transforms::marked},
        contract::{
            sha256_hex, ApprovedBinding, Caller, Code, ConfirmationBinding, FileChange, Instance,
            Layer, LegacyDirs, LocalPaths, NodeState, PathGuard, Policy, RepoBlob, RepoChangeset,
            RepoEntry, RepoFileChange, ResolvedMcp, ResolvedNote, ResolvedOnDemand, ResolvedSkill,
            ResolvedTarget, SkillFile, SkillInstall, TxLock,
        },
        effective::{
            exec::MergeDriver, standing::Standing, status::Status, Ledger, State as EffectiveState,
        },
        effects::{AutoApply, EntryKey, Slot},
        git::{control::Git, publish::Staging, scan::Host as ScanHost},
        library::Library,
        sync::{Engine as SyncEngine, Hooks as SyncHooks},
        takeover::{
            default_manual_entries, BatchStatus, BlockerKind, DriverCheck, Hooks, LandingReadiness,
            LegacyController, LegacyEntry, LegacyEntryKind, LegacyEntryState, ManualOnlyLegacy,
            RecoveryOutcome, Takeover, TakeoverLanding, MY_HUB_END, MY_HUB_START, MY_SKILLS_END,
            MY_SKILLS_START,
        },
        writer::{SwitchOutcome, Writer},
    },
    Result,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};
use tempfile::TempDir;

const NOW: u64 = 1_800_000_000;

const COMMON_NOTE_ID: &str = "labels";
const COMMON_NOTE_MD: &str = "---\ntitle: Labels\n---\nKeep labels short and archival.\n";
const COMMON_NOTE_BODY: &str = "Keep labels short and archival.\n";

const WORK_NOTE_ID: &str = "catalog";
const WORK_NOTE_MD: &str = "---\ntitle: Catalog\n---\nVerify inventory IDs before filing.\n";
const WORK_NOTE_BODY: &str = "Verify inventory IDs before filing.\n";

const PERSONAL_NOTE_ID: &str = "scrapbook";
const PERSONAL_NOTE_MD: &str = "---\ntitle: Scrapbook\n---\nKeep personal notes informal.\n";
const PERSONAL_NOTE_BODY: &str = "Keep personal notes informal.\n";

const ON_DEMAND_COMMON_ID: &str = "palette";
const ON_DEMAND_COMMON_MD: &str =
    "---\ntitle: Palette\ndescription: When choosing archival paper colours\n---\nUse warm ivory.\n";
const ON_DEMAND_COMMON_BODY: &str = "Use warm ivory.\n";

const ON_DEMAND_WORK_ID: &str = "captions";
const ON_DEMAND_WORK_MD: &str =
    "---\ntitle: Captions\ndescription: When writing exhibit captions\n---\nState date and ink.\n";
const ON_DEMAND_WORK_BODY: &str = "State date and ink.\n";

const OWN_SKILL_MD: &str =
    "---\nname: folio\ndescription: Fold sheets evenly\n---\nFold along the grain.\n";
const VENDOR_SKILL_MD: &str =
    "---\nname: swatches\ndescription: Match archival swatches\n---\nCompare under daylight.\n";
const VENDOR_REF_MD: &str = "# Swatch Pairs\nIvory pairs with umber.\n";

/// The merge driver of the task repository of this machine.
const TASK_DRIVER: &[u8] = b"#!/bin/sh\nexit 0\n";

const FAKE_SECRET_SK: &str = "sk-test-secret-value-99887766554433221100";
const FAKE_SECRET_GHP: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

fn git(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(Git::default().run(dir, args, None).unwrap())
        .unwrap()
        .trim()
        .to_owned()
}

fn vendor_snapshot_sha(files: &[(&str, bool, &[u8])]) -> String {
    use sha2::{Digest, Sha256};
    let mut sorted: Vec<_> = files.to_vec();
    sorted.sort_by_key(|(p, _, _)| *p);
    let mut outer = Sha256::new();
    for (path, exec, bytes) in sorted {
        outer.update(path.as_bytes());
        outer.update([0u8]);
        outer.update([if exec { 1u8 } else { 0u8 }]);
        outer.update(Sha256::digest(bytes));
    }
    format!("{:x}", outer.finalize())
}

fn app_confirm(binding: &ConfirmationBinding) -> Caller {
    Caller::app(Policy::FULL, Box::new(approved(binding.digest().unwrap())))
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Option<NodeState>> {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Option<NodeState>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let meta = fs::symlink_metadata(&p).unwrap();
            let ft = meta.file_type();
            if ft.is_symlink() {
                out.insert(
                    p,
                    Some(NodeState::Symlink {
                        target: fs::read_link(&entry.path()).unwrap(),
                    }),
                );
            } else if ft.is_dir() {
                let mode = meta.permissions().mode() & 0o7777;
                out.insert(p.clone(), Some(NodeState::DirMode { mode }));
                walk(&p, out);
            } else if ft.is_file() {
                let mode = meta.permissions().mode() & 0o7777;
                if mode & 0o400 != 0 {
                    out.insert(
                        p,
                        Some(NodeState::file_mode(fs::read(&entry.path()).unwrap(), mode)),
                    );
                } else {
                    out.insert(p, Some(NodeState::file_mode(Vec::new(), mode)));
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

/// Fake controllable legacy controller recording exact call order & optional in-flight write.
struct MockLegacy {
    entries: RefCell<Vec<LegacyEntry>>,
    events: RefCell<Vec<String>>,
    on_wait_idle: RefCell<Option<Box<dyn FnMut() -> Result<()>>>>,
    on_restore: RefCell<Option<Box<dyn FnMut()>>>,
    fail_wait: bool,
}

impl MockLegacy {
    fn with_controllable_auto() -> Self {
        let mut entries = default_manual_entries();
        entries.push(LegacyEntry {
            id: "fake-launchd-sync".into(),
            name: "fake-launchd-sync".into(),
            kind: LegacyEntryKind::ControllableAuto,
            state: LegacyEntryState::Active,
            stop_instructions: "测试可控后台同步任务，接管前由 Continuo 暂停。".into(),
            disabled_by_continuo: false,
            note: "仅测试夹具".into(),
        });
        Self {
            entries: RefCell::new(entries),
            events: RefCell::new(Vec::new()),
            on_wait_idle: RefCell::new(None),
            on_restore: RefCell::new(None),
            fail_wait: false,
        }
    }

    fn with_unverifiable_auto() -> Self {
        let mut entries = default_manual_entries();
        entries.push(LegacyEntry {
            id: "unknown-cron".into(),
            name: "unknown-cron".into(),
            kind: LegacyEntryKind::UnverifiableAuto,
            state: LegacyEntryState::Unknown,
            stop_instructions: "未知定时同步，需人工停用。".into(),
            disabled_by_continuo: false,
            note: "无法核实已停".into(),
        });
        Self {
            entries: RefCell::new(entries),
            events: RefCell::new(Vec::new()),
            on_wait_idle: RefCell::new(None),
            on_restore: RefCell::new(None),
            fail_wait: false,
        }
    }

    fn events(&self) -> Vec<String> {
        self.events.borrow().clone()
    }

    fn auto_state(&self, id: &str) -> Option<LegacyEntryState> {
        self.entries
            .borrow()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.state)
    }
}

impl LegacyController for MockLegacy {
    fn inspect(&self) -> Result<Vec<LegacyEntry>> {
        self.events.borrow_mut().push("inspect".into());
        Ok(self.entries.borrow().clone())
    }

    fn pause_controllable(&self) -> Result<Vec<LegacyEntry>> {
        self.events.borrow_mut().push("pause_controllable".into());
        let mut entries = self.entries.borrow_mut();
        for e in entries.iter_mut() {
            if e.kind == LegacyEntryKind::ControllableAuto {
                e.state = LegacyEntryState::Paused;
                e.disabled_by_continuo = true;
            }
        }
        Ok(entries.clone())
    }

    fn wait_idle(&self) -> Result<()> {
        self.events.borrow_mut().push("wait_idle".into());
        if self.fail_wait {
            return Err(Code::Blocked.err("legacy writer did not stop in time"));
        }
        if let Some(cb) = self.on_wait_idle.borrow_mut().as_mut() {
            cb()?;
        }
        Ok(())
    }

    fn restore_controllable(&self, original: &[LegacyEntry]) -> Result<()> {
        self.events.borrow_mut().push("restore_controllable".into());
        if let Some(cb) = self.on_restore.borrow_mut().as_mut() {
            cb();
        }
        let mut entries = self.entries.borrow_mut();
        for e in entries.iter_mut() {
            if e.kind == LegacyEntryKind::ControllableAuto {
                if let Some(orig) = original.iter().find(|o| o.id == e.id) {
                    e.state = orig.state;
                    e.disabled_by_continuo = false;
                }
            }
        }
        Ok(())
    }
}

/// Complete three-agent isolated test fixture (temporary HOME, fake roots, fake bare remote,
/// fake task repo driver, fake 0.7 sentinel, locked Hermes `memories/USER.md`).
struct ThreeAgentEnv {
    /// `None` when another process made it.
    _temp: Option<TempDir>,
    home: PathBuf,
    paths: LocalPaths,
    guard: PathGuard,
    worktree: PathBuf,
    remote: PathBuf,
    staging: Staging,
    host: AdapterHost,
    repo_id: String,
    commit: String,
    // Fake agent roots inside temporary HOME:
    claude_work: PathBuf,
    claude_personal: PathBuf,
    codex_home: PathBuf,
    shared_skills: PathBuf,
    hermes_home: PathBuf,
    // Fake legacy source dirs & sentinels inside temporary HOME:
    legacy_my_core: PathBuf,
    legacy_my_skills: PathBuf,
    legacy_07_sentinel: PathBuf,
    hermes_memory_file: PathBuf,
    fake_task_driver_cfg: PathBuf,
    fake_task_driver_script: PathBuf,
    fake_task_driver_sha: String,
    orca_skill_file: PathBuf,
}

impl Drop for ThreeAgentEnv {
    fn drop(&mut self) {
        // Restore permissions on `memories/USER.md` so TempDir cleanup always succeeds.
        let _ = fs::set_permissions(&self.hermes_memory_file, fs::Permissions::from_mode(0o644));
        if let Some(parent) = self.hermes_memory_file.parent() {
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o755));
        }
    }
}

impl ThreeAgentEnv {
    /// Where the links of the earlier tools lead: named for the import.
    fn approved(&self) -> Vec<PathBuf> {
        vec![
            self.legacy_my_skills.join(".skills"),
            self.legacy_my_core.join("refs"),
            self.legacy_my_core.join("palette"),
        ]
    }

    /// Where everything is in the temporary directory `root`.
    fn at(root: &Path) -> Self {
        let home = root.join("home");
        let paths = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let shared_skills = home.join(".agents/skills");
        let hermes_home = home.join(".hermes");
        Self {
            _temp: None,
            worktree: home.join("continuo-home"),
            remote: root.join("remote.git"),
            staging: Staging::new(&paths, Git::default()).with_guard(guard.clone()),
            // Codex is a built-in first-party adapter since D1.
            host: AdapterHost::new(&home),
            repo_id: String::new(),
            commit: String::new(),
            claude_work: home.join(".claude"),
            claude_personal: home.join(".claude-personal"),
            codex_home: home.join(".codex"),
            legacy_my_core: home.join("fake-my-core"),
            legacy_my_skills: home.join("fake-my-skills"),
            legacy_07_sentinel: home.join(".continuo").join("sentinel.txt"),
            hermes_memory_file: hermes_home.join("memories/USER.md"),
            fake_task_driver_cfg: home.join("fake-task/.git/config"),
            fake_task_driver_script: home.join("bin/fake-task-merge.sh"),
            fake_task_driver_sha: sha256_hex(TASK_DRIVER),
            orca_skill_file: shared_skills.join("orca-helper/SKILL.md"),
            shared_skills,
            hermes_home,
            paths,
            guard,
            home,
        }
    }

    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        let mut env = Self::at(&root);
        env._temp = Some(temp);
        (env.repo_id, env.commit) = env.furnish();
        env
    }

    /// Creates all of it; returns the ID of the library and its commit.
    fn furnish(&self) -> (String, String) {
        let Self {
            home,
            paths,
            guard,
            worktree,
            remote,
            staging,
            claude_work,
            claude_personal,
            codex_home,
            shared_skills,
            hermes_home,
            legacy_my_core,
            legacy_my_skills,
            legacy_07_sentinel,
            hermes_memory_file,
            fake_task_driver_cfg,
            fake_task_driver_script,
            orca_skill_file,
            ..
        } = self;

        // 0.7 sentinel in temp HOME (must NEVER be touched!).
        fs::create_dir_all(legacy_07_sentinel.parent().unwrap()).unwrap();
        fs::write(legacy_07_sentinel, b"DO-NOT-TOUCH-0.7").unwrap();

        // Fake legacy dirs in temp HOME (old repos must NEVER be modified!).
        fs::create_dir_all(legacy_my_core.join("refs")).unwrap();
        fs::create_dir_all(legacy_my_skills.join(".skills/folio")).unwrap();
        fs::create_dir_all(legacy_my_skills.join(".skills/swatches")).unwrap();
        fs::write(
            legacy_my_core.join("personal.md"),
            b"Legacy personal instructions\n",
        )
        .unwrap();
        fs::write(legacy_my_core.join("refs/palette.md"), ON_DEMAND_COMMON_MD).unwrap();
        fs::write(
            legacy_my_skills.join(".skills/folio/SKILL.md"),
            OWN_SKILL_MD,
        )
        .unwrap();
        fs::write(
            legacy_my_skills.join(".skills/swatches/SKILL.md"),
            VENDOR_SKILL_MD,
        )
        .unwrap();
        fs::create_dir_all(legacy_my_skills.join(".skills/swatches/references")).unwrap();
        fs::write(
            legacy_my_skills.join(".skills/swatches/references/pairs.md"),
            VENDOR_REF_MD,
        )
        .unwrap();

        // Fake task repo merge driver in temp HOME (must stay unchanged across rollback/revert!).
        fs::create_dir_all(fake_task_driver_cfg.parent().unwrap()).unwrap();
        fs::write(
            fake_task_driver_cfg,
            b"[merge \"taskmd\"]\n\tdriver = fake-task-merge %O %A %B %L %P\n",
        )
        .unwrap();
        fs::create_dir_all(fake_task_driver_script.parent().unwrap()).unwrap();
        fs::write(fake_task_driver_script, TASK_DRIVER).unwrap();
        fs::set_permissions(fake_task_driver_script, fs::Permissions::from_mode(0o755)).unwrap();

        // Fake native roots for all three agents.
        let hermes_personal_dir = hermes_home.join("profiles/mambo");

        fs::create_dir_all(claude_work.join("skills/palette")).unwrap();
        fs::create_dir_all(claude_personal.join("skills")).unwrap();
        fs::create_dir_all(codex_home).unwrap();
        fs::create_dir_all(shared_skills.join("orca-helper")).unwrap();
        fs::create_dir_all(hermes_home.join("skills")).unwrap();
        fs::create_dir_all(hermes_home.join("memories")).unwrap();
        fs::create_dir_all(hermes_personal_dir.join("skills")).unwrap();

        // Unmanaged Orca skill in shared `~/.agents/skills`: MUST NEVER be backed up or touched!
        fs::write(
            orca_skill_file,
            b"---\nname: orca-helper\ndescription: keep\n---\nOrca\n",
        )
        .unwrap();

        // Claude Work: has legacy my-hub & my-skills blocks + user text + imported duplicate +
        // legacy skill symlinks + `~/.claude.json` with unmanaged `oauthAccount` (holding fake secret).
        let claude_work_md = format!(
            "Personal note above.\n\n{MY_HUB_START}\nOld my-hub identity\n{MY_HUB_END}\n\n{MY_SKILLS_START}\nOld my-skills rules\n{MY_SKILLS_END}\n\n{COMMON_NOTE_BODY}\nPersonal note below.\n"
        );
        fs::write(claude_work.join("CLAUDE.md"), claude_work_md).unwrap();
        fs::set_permissions(
            claude_work.join("CLAUDE.md"),
            fs::Permissions::from_mode(0o640),
        )
        .unwrap();
        symlink(
            legacy_my_skills.join(".skills/folio"),
            claude_work.join("skills/folio"),
        )
        .unwrap();
        symlink(
            legacy_my_core.join("refs/palette.md"),
            claude_work.join("skills/palette/SKILL.md"),
        )
        .unwrap();
        fs::write(
            home.join(".claude.json"),
            format!(
                "{{\n  \"oauthAccount\": {{\"email\": \"paper@example.invalid\", \"token\": \"{FAKE_SECRET_SK}\"}},\n  \"mcpServers\": {{\n    \"archive\": {{\"type\": \"http\", \"url\": \"https://old.paper.invalid/mcp\"}}\n  }}\n}}\n"
            ),
        )
        .unwrap();

        // Claude Personal: `CLAUDE.md` is a legacy symlink!
        symlink(
            legacy_my_core.join("personal.md"),
            claude_personal.join("CLAUDE.md"),
        )
        .unwrap();

        // Codex: `AGENTS.md` with legacy block + `work.config.toml` + `personal.config.toml` +
        // `config.toml` with unknown keys & comments + shared `~/.agents/skills/swatches` legacy link.
        fs::write(
            codex_home.join("AGENTS.md"),
            format!("Codex header.\n\n{MY_SKILLS_START}\nOld codex rules\n{MY_SKILLS_END}\n"),
        )
        .unwrap();
        fs::write(
            codex_home.join("work.config.toml"),
            "# keep comment\nmodel = \"o3\"\ndeveloper_instructions = \"old work\"\n",
        )
        .unwrap();
        fs::write(
            codex_home.join("personal.config.toml"),
            "model = \"o4-mini\"\ndeveloper_instructions = \"old personal\"\n",
        )
        .unwrap();
        fs::write(
            codex_home.join("config.toml"),
            "# global codex config\napproval_policy = \"on-request\"\n\n[mcp_servers.archive]\nurl = \"https://old.paper.invalid/mcp\"\n",
        )
        .unwrap();
        symlink(
            legacy_my_skills.join(".skills/swatches"),
            shared_skills.join("swatches"),
        )
        .unwrap();

        // Hermes Work & Personal (`mambo`): `SOUL.md` + `config.yaml` with unmanaged keys +
        // `memories/USER.md` locked `0o000` to prove hard zero-read zero-write!
        fs::write(
            hermes_home.join("SOUL.md"),
            format!("Hermes custom header.\n{MY_HUB_START}\nOld hermes soul\n{MY_HUB_END}\n"),
        )
        .unwrap();
        fs::write(
            hermes_home.join("config.yaml"),
            "model: claude-sonnet\ntelemetry: false\nmcp_servers:\n  archive:\n    url: https://old.paper.invalid/mcp\n",
        )
        .unwrap();
        fs::write(
            hermes_personal_dir.join("SOUL.md"),
            format!("{COMMON_NOTE_BODY}\nMambo custom footer.\n"),
        )
        .unwrap();
        fs::write(
            hermes_personal_dir.join("config.yaml"),
            "model: claude-haiku\n",
        )
        .unwrap();
        fs::write(
            hermes_memory_file,
            format!("{MY_SKILLS_START}\nNever read or write this memory\n{MY_SKILLS_END}\n"),
        )
        .unwrap();
        fs::set_permissions(hermes_memory_file, fs::Permissions::from_mode(0o000)).unwrap();

        // Initialize staging repo, commit format-v1 library (with verified third-party snapshot),
        // push to temporary bare remote, and checkout detached active worktree.
        let lock = TxLock::acquire(guard, paths).unwrap();
        staging.init(&lock).unwrap();

        let repo_id = uuid::Uuid::new_v4().to_string();
        let init_cs = Library::init_changeset(&repo_id, "common").unwrap();
        let parent = staging.commit(&lock, &init_cs).unwrap();

        let swatch_sha = vendor_snapshot_sha(&[
            ("SKILL.md", false, VENDOR_SKILL_MD.as_bytes()),
            ("references/pairs.md", false, VENDOR_REF_MD.as_bytes()),
        ]);
        let lock_toml = format!(
            "[[snapshot]]\nid = \"swatches\"\nvariant = \"default\"\nrepo = \"https://paper.invalid/swatches.git\"\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\nsubdir = \".\"\nroot = \"vendor/swatches/default\"\nsha256 = \"{swatch_sha}\"\nlicense = \"MIT\"\n"
        );
        let common_set = Set {
            title: Some("共用".into()),
            always: vec![COMMON_NOTE_ID.into()],
            on_demand: vec![Demand {
                note: ON_DEMAND_COMMON_ID.into(),
                when: None,
            }],
            manual: Vec::new(),
            skills: vec!["folio".into(), "swatches".into()],
            mcp: Vec::new(),
            only: Default::default(),
        }
        .canonical_toml()
        .unwrap();
        let work_set = Set {
            title: Some("工作".into()),
            always: vec![WORK_NOTE_ID.into()],
            on_demand: vec![Demand {
                note: ON_DEMAND_WORK_ID.into(),
                when: Some("When writing exhibit captions".into()),
            }],
            manual: Vec::new(),
            skills: Vec::new(),
            mcp: vec!["archive".into()],
            only: Default::default(),
        }
        .canonical_toml()
        .unwrap();
        let personal_set = Set {
            title: Some("个人".into()),
            always: vec![PERSONAL_NOTE_ID.into()],
            on_demand: Vec::new(),
            manual: vec![ON_DEMAND_WORK_ID.into()],
            skills: Vec::new(),
            mcp: Vec::new(),
            only: Default::default(),
        }
        .canonical_toml()
        .unwrap();
        let mcp_toml = "description = \"Paper Archive\"\ntransport = \"http\"\nurl = \"https://catalog.paper.invalid/mcp\"\n\n[headers]\nAuthorization = \"Bearer ${secret:archive-pass}\"\n";
        let layout_toml = "title = \"Mini Daily\"\n\n[skills]\ninstall = \"symlink\"\n\n[[targets]]\nid = \"claude-work\"\nagent = \"claude-code\"\nhome = \"~/.claude\"\nset = \"work\"\n\n[[targets]]\nid = \"claude-personal\"\nagent = \"claude-code\"\nhome = \"~/.claude-personal\"\nset = \"personal\"\n\n[[targets]]\nid = \"codex\"\nagent = \"codex\"\nhome = \"~/.codex\"\nnative_profiles = { work = \"work\", personal = \"personal\" }\n\n[[targets]]\nid = \"hermes-work\"\nagent = \"hermes\"\nhome = \"~/.hermes\"\nset = \"work\"\ninstall = \"copy\"\n\n[[targets]]\nid = \"hermes-personal\"\nagent = \"hermes\"\nhome = \"~/.hermes\"\nnative_profile = \"mambo\"\nset = \"personal\"\ninstall = \"copy\"\n";

        let put = |path: &str, bytes: &[u8]| RepoFileChange {
            path: path.into(),
            before: None,
            after: Some(RepoBlob {
                content: bytes.to_vec(),
                executable: false,
            }),
        };
        let prev_common = staging.show(&parent, "sets/common.toml").unwrap().unwrap();
        let mut changes = vec![
            RepoFileChange {
                path: "sets/common.toml".into(),
                before: Some(RepoEntry::of(&prev_common, false)),
                after: Some(RepoBlob {
                    content: common_set.into_bytes(),
                    executable: false,
                }),
            },
            put("sets/work.toml", work_set.as_bytes()),
            put("sets/personal.toml", personal_set.as_bytes()),
            put("notes/labels.md", COMMON_NOTE_MD.as_bytes()),
            put("notes/catalog.md", WORK_NOTE_MD.as_bytes()),
            put("notes/scrapbook.md", PERSONAL_NOTE_MD.as_bytes()),
            put("notes/palette.md", ON_DEMAND_COMMON_MD.as_bytes()),
            put("notes/captions.md", ON_DEMAND_WORK_MD.as_bytes()),
            put("skills/folio/SKILL.md", OWN_SKILL_MD.as_bytes()),
            put("vendor/swatches/lock.toml", lock_toml.as_bytes()),
            put(
                "vendor/swatches/default/SKILL.md",
                VENDOR_SKILL_MD.as_bytes(),
            ),
            put(
                "vendor/swatches/default/references/pairs.md",
                VENDOR_REF_MD.as_bytes(),
            ),
            put("mcp/archive.toml", mcp_toml.as_bytes()),
            put("layouts/mini-daily.toml", layout_toml.as_bytes()),
            put(
                "secrets/recipients.toml",
                include_str!("../../../fixtures/format-v1/sample-repo/secrets/recipients.toml")
                    .as_bytes(),
            ),
            put(
                "secrets/recovery-key.age",
                include_str!("../../../fixtures/format-v1/sample-repo/secrets/recovery-key.age")
                    .as_bytes(),
            ),
            put(
                "secrets/manifest.toml",
                b"local_only = [\"archive-pass\"]\n",
            ),
        ];
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        let commit = staging
            .commit(
                &lock,
                &RepoChangeset {
                    message: "import: three-agent fixture".into(),
                    parent: Some(parent),
                    changes,
                },
            )
            .unwrap();

        fs::create_dir_all(remote).unwrap();
        git(
            remote,
            &["init", "--bare", "--template=", "--initial-branch=main"],
        );
        staging.set_remote(&lock, remote.to_str().unwrap()).unwrap();
        let pushed = staging
            .push_checked(&lock, &commit, None, &|_| Ok(()))
            .unwrap();
        assert!(pushed.updated);
        staging.checkout(&lock, worktree, &commit).unwrap();
        (repo_id, commit)
    }

    fn lock(&self) -> TxLock {
        TxLock::acquire(&self.guard, &self.paths).unwrap()
    }

    fn writer(&self) -> Writer {
        Writer::new(&self.paths)
    }

    fn remote_head(&self) -> String {
        git(&self.remote, &["rev-parse", "refs/heads/main"])
    }

    fn resolved_skills(&self, install: SkillInstall) -> Vec<ResolvedSkill> {
        let folio_files = vec![SkillFile {
            path: "SKILL.md".into(),
            sha256: sha256_hex(OWN_SKILL_MD.as_bytes()),
            executable: false,
            len: OWN_SKILL_MD.len() as u64,
        }];
        let swatch_files = vec![
            SkillFile {
                path: "SKILL.md".into(),
                sha256: sha256_hex(VENDOR_SKILL_MD.as_bytes()),
                executable: false,
                len: VENDOR_SKILL_MD.len() as u64,
            },
            SkillFile {
                path: "references/pairs.md".into(),
                sha256: sha256_hex(VENDOR_REF_MD.as_bytes()),
                executable: false,
                len: VENDOR_REF_MD.len() as u64,
            },
        ];
        vec![
            ResolvedSkill {
                id: "folio".into(),
                layer: Layer::Common,
                root: "skills/folio".into(),
                source: self.worktree.join("skills/folio"),
                files: folio_files,
                install,
                sha256: sha256_hex(OWN_SKILL_MD.as_bytes()),
            },
            ResolvedSkill {
                id: "swatches".into(),
                layer: Layer::Common,
                root: "vendor/swatches/default".into(),
                source: self.worktree.join("vendor/swatches/default"),
                files: swatch_files,
                install,
                sha256: vendor_snapshot_sha(&[
                    ("SKILL.md", false, VENDOR_SKILL_MD.as_bytes()),
                    ("references/pairs.md", false, VENDOR_REF_MD.as_bytes()),
                ]),
            },
        ]
    }

    fn archive_mcp(&self) -> ResolvedMcp {
        ResolvedMcp {
            id: "archive".into(),
            layer: Layer::Persona,
            transport: "http".into(),
            fields: serde_json::json!({
                "url": "https://catalog.paper.invalid/mcp",
                "headers": {
                    "Authorization": "Bearer ${secret:archive-pass}"
                }
            }),
            sha256: sha256_hex(b"archive"),
        }
    }

    fn common_always(&self) -> ResolvedNote {
        ResolvedNote {
            id: COMMON_NOTE_ID.into(),
            title: "Labels".into(),
            layer: Layer::Common,
            body: COMMON_NOTE_BODY.into(),
            sha256: sha256_hex(COMMON_NOTE_MD.as_bytes()),
        }
    }

    fn work_always(&self) -> ResolvedNote {
        ResolvedNote {
            id: WORK_NOTE_ID.into(),
            title: "Catalog".into(),
            layer: Layer::Persona,
            body: WORK_NOTE_BODY.into(),
            sha256: sha256_hex(WORK_NOTE_MD.as_bytes()),
        }
    }

    fn personal_always(&self) -> ResolvedNote {
        ResolvedNote {
            id: PERSONAL_NOTE_ID.into(),
            title: "Scrapbook".into(),
            layer: Layer::Persona,
            body: PERSONAL_NOTE_BODY.into(),
            sha256: sha256_hex(PERSONAL_NOTE_MD.as_bytes()),
        }
    }

    fn common_on_demand(&self) -> ResolvedOnDemand {
        ResolvedOnDemand {
            id: ON_DEMAND_COMMON_ID.into(),
            title: "Palette".into(),
            layer: Layer::Common,
            when: "When choosing archival paper colours".into(),
            body: ON_DEMAND_COMMON_BODY.into(),
            path: self.worktree.join("notes/palette.md"),
            sha256: sha256_hex(ON_DEMAND_COMMON_MD.as_bytes()),
            paths: Vec::new(),
        }
    }

    fn work_on_demand(&self) -> ResolvedOnDemand {
        ResolvedOnDemand {
            id: ON_DEMAND_WORK_ID.into(),
            title: "Captions".into(),
            layer: Layer::Persona,
            when: "When writing exhibit captions".into(),
            body: ON_DEMAND_WORK_BODY.into(),
            path: self.worktree.join("notes/captions.md"),
            sha256: sha256_hex(ON_DEMAND_WORK_MD.as_bytes()),
            paths: Vec::new(),
        }
    }

    /// Build all 7 landings across Claude Code (2), Codex (3), and Hermes (2).
    fn seven_landings(&self) -> Vec<TakeoverLanding> {
        let claude_work_inst = Instance {
            agent: "claude-code".into(),
            home: self.claude_work.clone(),
            native_profile: None,
            version: Some("1.5.0".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let claude_work_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "claude-work".into(),
            agent: "claude-code".into(),
            home: self.claude_work.clone(),
            native_profile: None,
            persona: Some("work".into()),
            install: SkillInstall::Symlink,
            always: vec![self.common_always(), self.work_always()],
            on_demand: vec![self.common_on_demand(), self.work_on_demand()],
            manual: Vec::new(),
            skills: self.resolved_skills(SkillInstall::Symlink),
            mcp: vec![self.archive_mcp()],
            extension: Default::default(),
        };

        let claude_personal_inst = Instance {
            agent: "claude-code".into(),
            home: self.claude_personal.clone(),
            native_profile: None,
            version: Some("1.5.0".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let claude_personal_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "claude-personal".into(),
            agent: "claude-code".into(),
            home: self.claude_personal.clone(),
            native_profile: None,
            persona: Some("personal".into()),
            install: SkillInstall::Symlink,
            always: vec![self.common_always(), self.personal_always()],
            on_demand: vec![self.common_on_demand()],
            manual: vec![ON_DEMAND_WORK_ID.into()],
            skills: self.resolved_skills(SkillInstall::Symlink),
            mcp: Vec::new(),
            extension: Default::default(),
        };

        let codex_root_inst = Instance {
            agent: "codex".into(),
            home: self.codex_home.clone(),
            native_profile: None,
            version: Some("0.177.4".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let codex_root_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "codex".into(),
            agent: "codex".into(),
            home: self.codex_home.clone(),
            native_profile: None,
            persona: None,
            install: SkillInstall::Symlink,
            always: vec![self.common_always()],
            on_demand: vec![self.common_on_demand()],
            manual: Vec::new(),
            skills: self.resolved_skills(SkillInstall::Symlink),
            mcp: Vec::new(),
            extension: Default::default(),
        };

        let codex_work_inst = Instance {
            agent: "codex".into(),
            home: self.codex_home.clone(),
            native_profile: Some("work".into()),
            version: Some("0.177.4".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let codex_work_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "codex/work".into(),
            agent: "codex".into(),
            home: self.codex_home.clone(),
            native_profile: Some("work".into()),
            persona: Some("work".into()),
            install: SkillInstall::Symlink,
            always: vec![self.common_always(), self.work_always()],
            on_demand: vec![self.common_on_demand(), self.work_on_demand()],
            manual: Vec::new(),
            skills: self.resolved_skills(SkillInstall::Symlink),
            mcp: vec![self.archive_mcp()],
            extension: Default::default(),
        };

        let codex_personal_inst = Instance {
            agent: "codex".into(),
            home: self.codex_home.clone(),
            native_profile: Some("personal".into()),
            version: Some("0.177.4".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let codex_personal_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "codex/personal".into(),
            agent: "codex".into(),
            home: self.codex_home.clone(),
            native_profile: Some("personal".into()),
            persona: Some("personal".into()),
            install: SkillInstall::Symlink,
            always: vec![self.common_always(), self.personal_always()],
            on_demand: vec![self.common_on_demand()],
            manual: vec![ON_DEMAND_WORK_ID.into()],
            skills: self.resolved_skills(SkillInstall::Symlink),
            mcp: Vec::new(),
            extension: Default::default(),
        };

        let hermes_work_inst = Instance {
            agent: "hermes".into(),
            home: self.hermes_home.clone(),
            native_profile: None,
            version: Some("0.22.5".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let hermes_work_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "hermes-work".into(),
            agent: "hermes".into(),
            home: self.hermes_home.clone(),
            native_profile: None,
            persona: Some("work".into()),
            install: SkillInstall::Copy,
            always: vec![self.common_always(), self.work_always()],
            on_demand: vec![self.common_on_demand(), self.work_on_demand()],
            manual: Vec::new(),
            skills: self.resolved_skills(SkillInstall::Copy),
            mcp: vec![self.archive_mcp()],
            extension: Default::default(),
        };

        let hermes_personal_inst = Instance {
            agent: "hermes".into(),
            home: self.hermes_home.clone(),
            native_profile: Some("mambo".into()),
            version: Some("0.22.5".into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        };
        let hermes_personal_target = ResolvedTarget {
            layout: "mini-daily".into(),
            id: "hermes-personal".into(),
            agent: "hermes".into(),
            home: self.hermes_home.clone(),
            native_profile: Some("mambo".into()),
            persona: Some("personal".into()),
            install: SkillInstall::Copy,
            always: vec![self.common_always(), self.personal_always()],
            on_demand: vec![self.common_on_demand()],
            manual: vec![ON_DEMAND_WORK_ID.into()],
            skills: self.resolved_skills(SkillInstall::Copy),
            mcp: Vec::new(),
            extension: Default::default(),
        };

        vec![
            TakeoverLanding::ready(claude_work_inst, claude_work_target),
            TakeoverLanding::ready(claude_personal_inst, claude_personal_target),
            TakeoverLanding::ready(codex_root_inst, codex_root_target),
            TakeoverLanding::ready(codex_work_inst, codex_work_target),
            TakeoverLanding::ready(codex_personal_inst, codex_personal_target),
            TakeoverLanding::ready(hermes_work_inst, hermes_work_target),
            TakeoverLanding::ready(hermes_personal_inst, hermes_personal_target),
        ]
    }

    fn drivers(&self) -> Vec<MergeDriver> {
        vec![MergeDriver {
            id: "taskmd".into(),
            command: vec![
                self.fake_task_driver_script.to_str().unwrap().into(),
                "%O".into(),
                "%A".into(),
            ],
            sha256: self.fake_task_driver_sha.clone(),
        }]
    }

    fn driver_checks(&self) -> Vec<DriverCheck> {
        vec![DriverCheck {
            id: "task-git-config".into(),
            path: self.fake_task_driver_cfg.clone(),
        }]
    }
}

struct TestHooks<'a> {
    commit: String,
    layout: String,
    landings: Vec<TakeoverLanding>,
    legacy: &'a dyn LegacyController,
    drivers: Vec<MergeDriver>,
    driver_checks: Vec<DriverCheck>,
    /// Folders the person let the import read.
    approved: Vec<PathBuf>,
    /// Links the person chose to have moved away.
    chosen: BTreeSet<PathBuf>,
    /// Changed files the person wants back as they were before the takeover.
    restore: BTreeSet<PathBuf>,
    on_fault: Option<Box<dyn Fn(&str) -> bool + 'a>>,
}

impl<'a> TestHooks<'a> {
    fn new(env: &ThreeAgentEnv, legacy: &'a dyn LegacyController) -> Self {
        Self {
            commit: env.commit.clone(),
            layout: "mini-daily".into(),
            landings: env.seven_landings(),
            legacy,
            drivers: env.drivers(),
            driver_checks: env.driver_checks(),
            approved: env.approved(),
            chosen: BTreeSet::new(),
            restore: BTreeSet::new(),
            on_fault: None,
        }
    }
}

impl Hooks for TestHooks<'_> {
    fn commit(&self) -> Result<String> {
        Ok(self.commit.clone())
    }
    fn layout(&self) -> Result<String> {
        Ok(self.layout.clone())
    }
    fn landings(&self, _commit: &str) -> Result<Vec<TakeoverLanding>> {
        Ok(self.landings.clone())
    }
    fn legacy(&self) -> &dyn LegacyController {
        self.legacy
    }
    fn drivers(&self) -> Result<Vec<MergeDriver>> {
        Ok(self.drivers.clone())
    }
    fn driver_checks(&self) -> Result<Vec<DriverCheck>> {
        Ok(self.driver_checks.clone())
    }
    fn approved_sources(&self, _repo_id: &str) -> Result<Vec<PathBuf>> {
        Ok(self.approved.clone())
    }
    fn replace_links(&self) -> BTreeSet<PathBuf> {
        self.chosen.clone()
    }
    fn restore(&self) -> BTreeSet<PathBuf> {
        self.restore.clone()
    }
    fn fault(&self, step: &str) -> bool {
        self.on_fault.as_ref().is_some_and(|f| f(step))
    }
}

struct StubSyncHooks {
    pairs: Vec<(Instance, ResolvedTarget)>,
}

impl SyncHooks for StubSyncHooks {
    fn standing(&self, _: &Ledger, _: &str, _: &Instance) -> Standing {
        Standing::Open
    }

    fn landings(&self, _commit: &str) -> Result<Vec<(Instance, ResolvedTarget)>> {
        Ok(self.pairs.clone())
    }
    fn granted(&self, _lock: &TxLock, _target: &str, _entry: &str, _secret: &str) -> Result<bool> {
        Ok(true)
    }
    fn known_readers(&self) -> Vec<KnownReader> {
        Vec::new()
    }
}

#[test]
fn full_three_agent_takeover_preview_single_confirm_c4_idempotent_and_zero_memory_touch() {
    let env = ThreeAgentEnv::new();
    let legacy = MockLegacy::with_controllable_auto();
    let hooks = TestHooks::new(&env, &legacy);
    let writer = env.writer();
    let takeover = Takeover {
        paths: &env.paths,
        guard: &env.guard,
        staging: &env.staging,
        writer: &writer,
        host: &env.host,
        worktree: &env.worktree,
        hooks: &hooks,
        now: NOW,
    };

    // Snapshot native dirs and config dir before read-only preview.
    let before_claude = snapshot_tree(&env.claude_work);
    let before_codex = snapshot_tree(&env.codex_home);
    let before_hermes = snapshot_tree(&env.hermes_home);
    let before_legacy_core = snapshot_tree(&env.legacy_my_core);
    let before_legacy_skills = snapshot_tree(&env.legacy_my_skills);
    let before_07 = fs::read(&env.legacy_07_sentinel).unwrap();
    let before_remote = env.remote_head();

    // 1. Single-page read-only preview covers all 7 landings, links, legacy entries, ownership, drivers.
    let preview = takeover.preview().unwrap();
    assert!(preview.ready, "blockers: {:?}", preview.blockers);
    assert_eq!(preview.targets.len(), 7);
    assert!(preview
        .legacy_entries
        .iter()
        .any(|e| e.name == "me sync" && !e.disabled_by_continuo));
    assert!(preview
        .legacy_entries
        .iter()
        .any(|e| e.name == "my-hub 同步按钮" && !e.disabled_by_continuo));
    assert!(preview
        .legacy_entries
        .iter()
        .any(|e| e.name == "link-skills" && !e.disabled_by_continuo));
    assert!(preview
        .legacy_entries
        .iter()
        .any(|e| e.name == "link-rules" && !e.disabled_by_continuo));
    assert!(preview
        .legacy_entries
        .iter()
        .any(|e| e.name == "sync-all" && !e.disabled_by_continuo));
    assert!(preview.links.iter().any(|l| {
        l.path == env.claude_personal.join("CLAUDE.md")
            && l.original_target.as_ref() == Some(&env.legacy_my_core.join("personal.md"))
    }));
    assert!(preview.links.iter().any(|l| {
        l.path == env.shared_skills.join("swatches")
            && l.original_target.as_ref() == Some(&env.legacy_my_skills.join(".skills/swatches"))
            && l.new_target.as_ref() == Some(&env.worktree.join("vendor/swatches/default"))
    }));
    assert!(!preview.ownership.is_empty());
    assert_eq!(preview.drivers.len(), 2);
    assert!(!preview.unverified_native_capabilities.is_empty());
    assert_eq!(preview.reload_required.len(), 7);
    // Codex global config.toml receives persona MCP `archive` -> VisibilityExpansion + McpConnection!
    assert!(preview
        .effects
        .0
        .iter()
        .any(|e| e.kind == continuo_core::v2::contract::EffectKind::VisibilityExpansion));
    assert!(preview
        .effects
        .0
        .iter()
        .any(|e| e.kind == continuo_core::v2::contract::EffectKind::McpConnection));

    // Preview is strictly read-only: zero disk writes anywhere!
    assert_eq!(snapshot_tree(&env.claude_work), before_claude);
    assert_eq!(snapshot_tree(&env.codex_home), before_codex);
    assert_eq!(snapshot_tree(&env.hermes_home), before_hermes);
    assert!(!env.paths.state().join("takeover").exists());

    // Counterexample check: raw secret from `.claude.json` NEVER appears in preview!
    let preview_json = serde_json::to_string(&preview).unwrap();
    assert!(!preview_json.contains(FAKE_SECRET_SK));

    // Non-interactive callers MUST get `needs_local_confirmation`.
    for non_interactive in [
        Caller::mcp(Policy::FULL),
        Caller::background(Policy::FULL),
        Caller::web(Policy::FULL),
        Caller::cli_batch(Policy::FULL),
    ] {
        let err = takeover
            .authorize_takeover(&non_interactive, &preview)
            .unwrap_err();
        assert!(Code::NeedsLocalConfirmation.is(&err));
    }

    // 2. ONE local interactive confirmation covers the entire 3-agent takeover!
    let caller = app_confirm(preview.binding.as_ref().unwrap());
    let proof = takeover.authorize_takeover(&caller, &preview).unwrap();
    let lock = env.lock();
    let report = takeover.execute(&lock, &preview.plan, &proof).unwrap();
    assert!(report.writer_switched);
    assert_eq!(report.targets.len(), 7);
    assert!(report.backup_path.is_file());

    // Verify order: pause_controllable -> wait_idle happened, and controllable auto entry stays paused.
    let evs = legacy.events();
    let pause_pos = evs.iter().position(|e| e == "pause_controllable").unwrap();
    let wait_pos = evs.iter().position(|e| e == "wait_idle").unwrap();
    assert!(pause_pos < wait_pos);
    assert_eq!(
        legacy.auto_state("fake-launchd-sync"),
        Some(LegacyEntryState::Paused)
    );

    // Verify Claude Work: legacy blocks & duplicate text replaced by managed block; user text kept; mode 0640 kept!
    let cw_text = fs::read_to_string(env.claude_work.join("CLAUDE.md")).unwrap();
    assert!(cw_text.contains("Personal note above."));
    assert!(cw_text.contains("Personal note below."));
    assert!(cw_text.contains(marked::START));
    assert!(!cw_text.contains("my-hub:identity"));
    assert!(!cw_text.contains("my-skills:rules"));
    assert_eq!(cw_text.matches(COMMON_NOTE_BODY.trim()).count(), 1);
    assert_eq!(
        fs::symlink_metadata(env.claude_work.join("CLAUDE.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o640
    );

    // Verify `.claude.json` preserved unmanaged `oauthAccount` while updating `/mcpServers/archive`.
    let claude_json = fs::read_to_string(env.home.join(".claude.json")).unwrap();
    assert!(claude_json.contains("oauthAccount"));
    assert!(claude_json.contains("https://catalog.paper.invalid/mcp"));

    // Verify Claude Personal: legacy symlink replaced by regular managed file.
    assert!(fs::symlink_metadata(env.claude_personal.join("CLAUDE.md"))
        .unwrap()
        .is_file());

    // Verify Codex: global AGENTS.md has ONLY common (no persona!), profile TOML keeps comments/unknown keys!
    let codex_agents = fs::read_to_string(env.codex_home.join("AGENTS.md")).unwrap();
    assert!(codex_agents.contains(COMMON_NOTE_BODY.trim()));
    assert!(!codex_agents.contains(WORK_NOTE_BODY.trim()));
    assert!(!codex_agents.contains(PERSONAL_NOTE_BODY.trim()));
    let codex_work_toml = fs::read_to_string(env.codex_home.join("work.config.toml")).unwrap();
    assert!(codex_work_toml.contains("# keep comment"));
    assert!(codex_work_toml.contains("model = \"o3\""));
    assert!(codex_work_toml.contains(WORK_NOTE_BODY.trim()));

    // Verify shared skills: `swatches` symlinked to verified vendor snapshot; Orca's skill untouched!
    assert_eq!(
        fs::read_link(env.shared_skills.join("swatches")).unwrap(),
        env.worktree.join("vendor/swatches/default")
    );
    assert_eq!(
        fs::read(&env.orca_skill_file).unwrap(),
        b"---\nname: orca-helper\ndescription: keep\n---\nOrca\n"
    );

    // Verify Hermes: SOUL.md & config.yaml updated, unknown YAML keys kept, Copy skills installed.
    let hermes_yaml = fs::read_to_string(env.hermes_home.join("config.yaml")).unwrap();
    assert!(hermes_yaml.contains("telemetry: false"));
    assert!(hermes_yaml.contains("https://catalog.paper.invalid/mcp"));
    assert!(env.hermes_home.join("skills/swatches/SKILL.md").is_file());
    assert!(env
        .hermes_home
        .join("skills/swatches/references/pairs.md")
        .is_file());

    // Permanent backup backs up ONLY touched nodes (NOT Orca skill, NOT Hermes memories!).
    let meta = takeover.backup_meta(&report.batch_id).unwrap().unwrap();
    assert!(meta.permanent);
    assert!(!meta.backed_paths.iter().any(|p| p == &env.orca_skill_file));
    assert!(!meta
        .backed_paths
        .iter()
        .any(|p| p == &env.hermes_memory_file));
    let meta_json = serde_json::to_string(&meta).unwrap();
    assert!(!meta_json.contains(FAKE_SECRET_SK));

    // Old legacy repos, 0.7 sentinel, and bare remote commit are completely untouched.
    assert_eq!(snapshot_tree(&env.legacy_my_core), before_legacy_core);
    assert_eq!(snapshot_tree(&env.legacy_my_skills), before_legacy_skills);
    assert_eq!(fs::read(&env.legacy_07_sentinel).unwrap(), before_07);
    assert_eq!(env.remote_head(), before_remote);

    // C4 effective ledger is live and trusts all 7 landings; re-running C4 round produces ZERO writes!
    let loaded = Ledger::load(&env.paths, &writer).unwrap();
    assert_eq!(loaded.ledger.landings.len(), 7);
    assert_eq!(
        loaded
            .ledger
            .state(&EntryKey::new("claude-work", Slot::Always, COMMON_NOTE_ID)),
        EffectiveState::Effective
    );
    let receipts_before = writer.receipts().unwrap().len();
    let sync_hooks = StubSyncHooks {
        pairs: env
            .seven_landings()
            .into_iter()
            .map(|l| (l.instance, l.target))
            .collect(),
    };
    let engine = SyncEngine {
        lock: &lock,
        staging: &env.staging,
        writer: &writer,
        host: &env.host,
        worktree: &env.worktree,
        mode: AutoApply::Text,
        hooks: &sync_hooks,
        now: NOW + 10,
    };
    let sync_report = engine.round(&env.commit, None).unwrap();
    assert!(sync_report.applied.is_empty());
    assert_eq!(writer.receipts().unwrap().len(), receipts_before);
}

#[test]
fn blockers_stop_entire_batch_in_preview_no_partial_takeover() {
    // 1. Missing required agent (missing Hermes)
    {
        let env = ThreeAgentEnv::new();
        let legacy = ManualOnlyLegacy;
        let mut hooks = TestHooks::new(&env, &legacy);
        hooks.landings.retain(|l| l.instance.agent != "hermes");
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::MissingRequiredResource));
    }

    // 2. Incomplete third-party snapshot (B7 incomplete record)
    {
        let env = ThreeAgentEnv::new();
        let legacy = ManualOnlyLegacy;
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let lock = env.lock();
        let inc_path = env
            .paths
            .config_dir()
            .join(format!("import-incomplete-{}.json", env.repo_id));
        writer
            .apply(
                &lock,
                &continuo_core::v2::contract::Changeset {
                    changes: vec![FileChange {
                        path: inc_path,
                        before: None,
                        after: Some(NodeState::file_mode(b"[\"swatches\"]".to_vec(), 0o600)),
                        fragments: vec![],
                    }],
                    reverts: None,
                    links: Vec::new(),
                },
            )
            .unwrap();
        drop(lock);
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::IncompleteSnapshot));
    }

    // 3. Third-party skill downgraded to source-only (empty snapshot files) -> blocked!
    {
        let env = ThreeAgentEnv::new();
        let legacy = ManualOnlyLegacy;
        let mut hooks = TestHooks::new(&env, &legacy);
        for l in &mut hooks.landings {
            for s in &mut l.target.skills {
                if s.id == "swatches" {
                    s.files.clear();
                }
            }
        }
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::IncompleteSnapshot));
    }

    // 4. Unverifiable legacy automatic writer -> blocked!
    {
        let env = ThreeAgentEnv::new();
        let legacy = MockLegacy::with_unverifiable_auto();
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::LegacyWriterUnverified));
    }

    // 5. Missing variable on one landing OR unsupported adapter version -> blocked!
    {
        let env = ThreeAgentEnv::new();
        let legacy = ManualOnlyLegacy;
        let mut hooks = TestHooks::new(&env, &legacy);
        hooks.landings[0].readiness = LandingReadiness::PendingVariable {
            missing: vec!["studio".into()],
        };
        hooks.landings[2].instance.version = Some("0.99.0".into()); // unsupported Codex version
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::MissingRequiredResource));
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::AdapterReadOnly));
    }
}

#[test]
fn in_flight_legacy_write_during_wait_idle_invalidates_confirmation_under_lock() {
    let env = ThreeAgentEnv::new();
    let legacy = MockLegacy::with_controllable_auto();
    let target_file = env.claude_work.join("CLAUDE.md");
    *legacy.on_wait_idle.borrow_mut() = Some(Box::new(move || {
        fs::write(&target_file, b"Changed by in-flight legacy write!\n")?;
        Ok(())
    }));
    let hooks = TestHooks::new(&env, &legacy);
    let writer = env.writer();
    let takeover = Takeover {
        paths: &env.paths,
        guard: &env.guard,
        staging: &env.staging,
        writer: &writer,
        host: &env.host,
        worktree: &env.worktree,
        hooks: &hooks,
        now: NOW,
    };
    let preview = takeover.preview().unwrap();
    assert!(preview.ready);
    let proof = takeover
        .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
        .unwrap();
    let lock = env.lock();
    let err = takeover.execute(&lock, &preview.plan, &proof).unwrap_err();
    assert!(Code::ConfirmationStale.is(&err));
    // Controllable legacy entry restored, writer NOT switched, modified bytes NOT overwritten!
    assert_eq!(
        legacy.auto_state("fake-launchd-sync"),
        Some(LegacyEntryState::Active)
    );
    assert!(!takeover.state().unwrap().writer_switched);
    assert_eq!(
        fs::read_to_string(env.claude_work.join("CLAUDE.md")).unwrap(),
        "Changed by in-flight legacy write!\n"
    );
}

/// Helper: run a three-agent takeover where write fails specifically on `agent_to_fail`
/// (`"claude-code"`, `"codex"`, or `"hermes"`), asserting complete rollback, byte/mode/link/
/// ownership/driver verification BEFORE restoring legacy entries, and untouched remote commit.
fn assert_per_agent_write_failure_rolls_back_all(agent_to_fail: &str) {
    let env = ThreeAgentEnv::new();
    let legacy = MockLegacy::with_controllable_auto();
    let hooks = TestHooks::new(&env, &legacy);
    let base_writer = env.writer();
    let takeover_preview = Takeover {
        paths: &env.paths,
        guard: &env.guard,
        staging: &env.staging,
        writer: &base_writer,
        host: &env.host,
        worktree: &env.worktree,
        hooks: &hooks,
        now: NOW,
    };

    let preview = takeover_preview.preview().unwrap();
    assert!(preview.ready);
    // Find the 1-based write index for a file belonging to `agent_to_fail` (non-Dir nodes).
    let target_prefix = match agent_to_fail {
        "claude-code" => env.claude_work.clone(),
        "codex" => env.codex_home.clone(),
        "hermes" => env.hermes_home.clone(),
        _ => panic!("unknown agent"),
    };
    let fail_idx = preview
        .resources
        .iter()
        .filter(|r| r.before_sha256 != r.after_sha256)
        .position(|r| r.path.starts_with(&target_prefix))
        .expect("agent has at least one written resource");

    // Snapshot pre-takeover state across ALL three agents, links, drivers, ownership, remote.
    let before_cw = snapshot_tree(&env.claude_work);
    let before_cp = snapshot_tree(&env.claude_personal);
    let before_cx = snapshot_tree(&env.codex_home);
    let before_ss = snapshot_tree(&env.shared_skills);
    let before_hm = snapshot_tree(&env.hermes_home);
    let before_claude_json = fs::read(env.home.join(".claude.json")).unwrap();
    let before_driver_cfg = fs::read(&env.fake_task_driver_cfg).unwrap();
    let before_driver_script = fs::read(&env.fake_task_driver_script).unwrap();
    let before_owned = base_writer.ownership().unwrap();
    let before_remote = env.remote_head();
    let before_main = env.staging.head().unwrap();

    // Assert ordering: AT THE EXACT MOMENT `restore_controllable` is called, all native files
    // and the switch journal must ALREADY be rolled back and verified!
    let check_cw_dir = env.claude_work.clone();
    let check_cw_snap = before_cw.clone();
    let check_paths = env.paths.clone();
    *legacy.on_restore.borrow_mut() = Some(Box::new(move || {
        assert_eq!(snapshot_tree(&check_cw_dir), check_cw_snap);
        assert!(Writer::new(&check_paths)
            .switch_pending()
            .unwrap()
            .is_none());
    }));

    static HIT_COUNT: AtomicUsize = AtomicUsize::new(0);
    static FAIL_AT: AtomicUsize = AtomicUsize::new(0);
    HIT_COUNT.store(0, Ordering::SeqCst);
    // Fail at `node/rename` on the targeted agent's write!
    FAIL_AT.store(fail_idx + 1, Ordering::SeqCst);
    let faulty_writer = Writer::new(&env.paths).with_fault(|phase, step| {
        if phase == "node" && step == "rename" {
            let n = HIT_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
            return n == FAIL_AT.load(Ordering::SeqCst);
        }
        false
    });

    let takeover = Takeover {
        paths: &env.paths,
        guard: &env.guard,
        staging: &env.staging,
        writer: &faulty_writer,
        host: &env.host,
        worktree: &env.worktree,
        hooks: &hooks,
        now: NOW,
    };
    let proof = takeover
        .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
        .unwrap();
    let lock = env.lock();
    let err = takeover.execute(&lock, &preview.plan, &proof).unwrap_err();
    assert!(Code::Io.is(&err), "unexpected error: {err:?}");
    assert_eq!(err.details.as_ref().unwrap()["rolled_back"], true);
    assert_eq!(err.details.as_ref().unwrap()["legacy_restored"], true);

    // Every agent's bytes, modes, and symlinks match pre-takeover state!
    assert_eq!(snapshot_tree(&env.claude_work), before_cw);
    assert_eq!(snapshot_tree(&env.claude_personal), before_cp);
    assert_eq!(snapshot_tree(&env.codex_home), before_cx);
    assert_eq!(snapshot_tree(&env.shared_skills), before_ss);
    assert_eq!(snapshot_tree(&env.hermes_home), before_hm);
    assert_eq!(
        fs::read(env.home.join(".claude.json")).unwrap(),
        before_claude_json
    );

    // Ownership, merge drivers, remote commit, and staging main are untouched!
    assert_eq!(faulty_writer.ownership().unwrap(), before_owned);
    assert_eq!(
        fs::read(&env.fake_task_driver_cfg).unwrap(),
        before_driver_cfg
    );
    assert_eq!(
        fs::read(&env.fake_task_driver_script).unwrap(),
        before_driver_script
    );
    assert_eq!(env.remote_head(), before_remote);
    assert_eq!(env.staging.head().unwrap(), before_main);

    // Switch journal closed as RolledBack; controllable legacy restored; writer NOT switched.
    assert!(faulty_writer.switch_pending().unwrap().is_none());
    assert_eq!(
        faulty_writer
            .switch_receipts()
            .unwrap()
            .last()
            .unwrap()
            .outcome,
        SwitchOutcome::RolledBack
    );
    assert_eq!(
        legacy.auto_state("fake-launchd-sync"),
        Some(LegacyEntryState::Active)
    );
    let state = takeover.state().unwrap();
    assert!(!state.writer_switched);
    assert!(!state.background_paused);
    assert!(!state.legacy_paused);
    assert!(state.revert_incomplete.is_none());

    // Retrying takeover with a healthy writer right after rollback succeeds cleanly (proves no
    // stale held dirs, switch journals, or leftover state remain).
    let healthy_takeover = Takeover {
        paths: &env.paths,
        guard: &env.guard,
        staging: &env.staging,
        writer: &base_writer,
        host: &env.host,
        worktree: &env.worktree,
        hooks: &hooks,
        now: NOW + 5,
    };
    let retry_preview = healthy_takeover.preview().unwrap();
    assert!(
        retry_preview.ready,
        "retry blockers: {:?}",
        retry_preview.blockers
    );
    let retry_proof = healthy_takeover
        .authorize_takeover(
            &app_confirm(retry_preview.binding.as_ref().unwrap()),
            &retry_preview,
        )
        .unwrap();
    let retry_report = healthy_takeover
        .execute(&lock, &retry_preview.plan, &retry_proof)
        .unwrap();
    assert!(retry_report.writer_switched);
}

#[test]
fn injected_write_failures_in_claude_codex_and_hermes_each_roll_back_entire_batch() {
    assert_per_agent_write_failure_rolls_back_all("claude-code");
    assert_per_agent_write_failure_rolls_back_all("codex");
    assert_per_agent_write_failure_rolls_back_all("hermes");
}

#[test]
fn explicit_revert_restores_all_and_external_edit_marks_revert_incomplete_keeping_both_paused() {
    // Part A: Clean explicit revert after takeover
    {
        let env = ThreeAgentEnv::new();
        let legacy = MockLegacy::with_controllable_auto();
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let before_cw = snapshot_tree(&env.claude_work);
        let before_cp = snapshot_tree(&env.claude_personal);
        let before_cx = snapshot_tree(&env.codex_home);
        let before_ss = snapshot_tree(&env.shared_skills);
        let before_hm = snapshot_tree(&env.hermes_home);
        let before_owned = writer.ownership().unwrap();
        let before_remote = env.remote_head();

        let preview = takeover.preview().unwrap();
        let proof = takeover
            .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
            .unwrap();
        let lock = env.lock();
        let report = takeover.execute(&lock, &preview.plan, &proof).unwrap();

        let rev_preview = takeover.preview_revert(&report.batch_id, &[]).unwrap();
        assert!(rev_preview.ready);
        // What the takeover paused starts again; what only a person runs is listed apart.
        let [paused] = rev_preview.legacy_entries_to_restore.as_slice() else {
            panic!("{:?}", rev_preview.legacy_entries_to_restore);
        };
        assert_eq!(paused.id, "fake-launchd-sync");
        assert!(paused.disabled_by_continuo);
        let manual = &rev_preview.legacy_entries_manual;
        assert_eq!(manual.len(), default_manual_entries().len());
        assert!(manual.iter().all(|e| e.kind == LegacyEntryKind::Manual));
        // Non-interactive caller cannot revert.
        assert!(Code::NeedsLocalConfirmation.is(&takeover
            .authorize_revert(&Caller::mcp(Policy::FULL), &rev_preview)
            .unwrap_err()));
        let rev_proof = takeover
            .authorize_revert(
                &app_confirm(rev_preview.binding.as_ref().unwrap()),
                &rev_preview,
            )
            .unwrap();
        let rev_report = takeover
            .revert(&lock, &report.batch_id, &[], &rev_proof)
            .unwrap();
        assert!(rev_report.legacy_restored);
        assert!(rev_report.backup_preserved.is_file());
        assert_eq!(snapshot_tree(&env.claude_work), before_cw);
        assert_eq!(snapshot_tree(&env.claude_personal), before_cp);
        assert_eq!(snapshot_tree(&env.codex_home), before_cx);
        assert_eq!(snapshot_tree(&env.shared_skills), before_ss);
        assert_eq!(snapshot_tree(&env.hermes_home), before_hm);
        let active_owned = |o: continuo_core::v2::contract::Ownership| {
            o.into_iter()
                .filter(|(_, frags)| !frags.is_empty())
                .collect::<continuo_core::v2::contract::Ownership>()
        };
        assert_eq!(
            active_owned(writer.ownership().unwrap()),
            active_owned(before_owned)
        );
        assert_eq!(env.remote_head(), before_remote);
        assert_eq!(
            legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Active)
        );
        let st = takeover.state().unwrap();
        assert!(!st.writer_switched);
        assert_eq!(
            st.batch(&report.batch_id).unwrap().status,
            BatchStatus::Reverted
        );
    }

    // Part B: External edit before revert execution -> scene preserved, marked "退回未完成",
    // BOTH Continuo background writes AND controllable legacy entries stay PAUSED!
    {
        let env = ThreeAgentEnv::new();
        let legacy = MockLegacy::with_controllable_auto();
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        let proof = takeover
            .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
            .unwrap();
        let lock = env.lock();
        let report = takeover.execute(&lock, &preview.plan, &proof).unwrap();

        let rev_preview = takeover.preview_revert(&report.batch_id, &[]).unwrap();
        let rev_proof = takeover
            .authorize_revert(
                &app_confirm(rev_preview.binding.as_ref().unwrap()),
                &rev_preview,
            )
            .unwrap();

        // Simulate external hand edit right after confirming revert!
        let edited_path = env.claude_work.join("CLAUDE.md");
        fs::write(&edited_path, b"Hand edit made after takeover!\n").unwrap();

        let err = takeover
            .revert(&lock, &report.batch_id, &[], &rev_proof)
            .unwrap_err();
        assert!(Code::ExternalChange.is(&err));
        assert_eq!(err.details.as_ref().unwrap()["status"], "退回未完成");
        assert_eq!(err.details.as_ref().unwrap()["background_paused"], true);
        assert_eq!(err.details.as_ref().unwrap()["legacy_paused"], true);
        // External edit is preserved untouched!
        assert_eq!(
            fs::read_to_string(&edited_path).unwrap(),
            "Hand edit made after takeover!\n"
        );
        // Controllable legacy stays PAUSED, Continuo background stays PAUSED, Status.paused set!
        assert_eq!(
            legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Paused)
        );
        let st = takeover.state().unwrap();
        assert!(st.background_paused);
        assert!(st.legacy_paused);
        let inc = st.revert_incomplete.as_ref().unwrap();
        assert_eq!(inc.label, "退回未完成");
        assert!(inc.paths.contains(&edited_path));
        assert!(Status::load(&env.paths).unwrap().paused.is_some());
    }

    // Part C: Rollback after write failure encounters external modification -> MUST NOT claim
    // success, MUST preserve external edit, MUST mark "退回未完成" and pause BOTH writers!
    {
        let env = ThreeAgentEnv::new();
        let legacy = MockLegacy::with_controllable_auto();
        let edited_path = env.claude_work.join("CLAUDE.md");
        let mut hooks = TestHooks::new(&env, &legacy);
        let edited_clone = edited_path.clone();
        hooks.on_fault = Some(Box::new(move |step| {
            if step == "after_checkout" {
                return true; // trigger rollback after native apply succeeded!
            }
            if step == "before_recovery" {
                // External process modifies Claude Work right before rollback runs!
                let _ = fs::write(&edited_clone, b"External edit during rollback!\n");
            }
            false
        }));
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        let proof = takeover
            .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
            .unwrap();
        let lock = env.lock();
        let err = takeover.execute(&lock, &preview.plan, &proof).unwrap_err();
        assert!(Code::ExternalChange.is(&err));
        assert_eq!(err.details.as_ref().unwrap()["status"], "退回未完成");
        assert_eq!(
            fs::read_to_string(&edited_path).unwrap(),
            "External edit during rollback!\n"
        );
        assert_eq!(
            legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Paused)
        );
        let st = takeover.state().unwrap();
        assert!(st.background_paused);
        assert!(st.legacy_paused);
        assert!(!st.writer_switched);
        assert_eq!(st.revert_incomplete.as_ref().unwrap().label, "退回未完成");
    }
}

#[test]
fn post_takeover_legacy_writeback_alerts_and_pauses_affected_landings() {
    let env = ThreeAgentEnv::new();
    let legacy = ManualOnlyLegacy;
    let hooks = TestHooks::new(&env, &legacy);
    let writer = env.writer();
    let takeover = Takeover {
        paths: &env.paths,
        guard: &env.guard,
        staging: &env.staging,
        writer: &writer,
        host: &env.host,
        worktree: &env.worktree,
        hooks: &hooks,
        now: NOW,
    };
    let preview = takeover.preview().unwrap();
    let proof = takeover
        .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
        .unwrap();
    let lock = env.lock();
    takeover.execute(&lock, &preview.plan, &proof).unwrap();

    // Clean check right after takeover -> zero alerts.
    let clean = takeover.detect_writeback(&lock).unwrap();
    assert!(clean.alerts.is_empty());
    assert!(clean.paused_targets.is_empty());

    // Simulate manual `link-rules` writing old markers back into Claude Work + `link-skills`
    // re-pointing shared `swatches` symlink back to fake-my-skills + `.my-hub-generated` marker.
    let cw_path = env.claude_work.join("CLAUDE.md");
    let mut cw = fs::read_to_string(&cw_path).unwrap();
    cw.push_str(&format!(
        "\n{MY_SKILLS_START}\nInjected by link-rules\n{MY_SKILLS_END}\n"
    ));
    fs::write(&cw_path, &cw).unwrap();

    let swatches_link = env.shared_skills.join("swatches");
    fs::remove_file(&swatches_link).unwrap();
    symlink(
        env.legacy_my_skills.join(".skills/swatches"),
        &swatches_link,
    )
    .unwrap();
    fs::write(env.shared_skills.join(".my-hub-generated"), b"marker").unwrap();

    let report = takeover.detect_writeback(&lock).unwrap();
    assert!(!report.alerts.is_empty());
    assert!(report
        .alerts
        .iter()
        .any(|a| a.path == cw_path && a.marker == MY_SKILLS_START));
    assert!(report
        .alerts
        .iter()
        .any(|a| a.path == swatches_link && a.marker.starts_with("legacy-symlink-restored:")));
    assert!(report
        .alerts
        .iter()
        .any(|a| a.marker == ".my-hub-generated"));
    assert!(report.paused_targets.contains(&"claude-work".to_owned()));
    assert!(report.paused_targets.contains(&"codex".to_owned()));
    // Original writeback content is preserved (not overwritten), and Status.paused is set!
    assert_eq!(fs::read_to_string(&cw_path).unwrap(), cw);
    assert!(Status::load(&env.paths).unwrap().paused.is_some());
}

#[test]
fn counterexamples_unreviewed_hand_edit_secret_redaction_local_path_commit_and_crash_recovery() {
    // Counterexample 1: Unreviewed worktree change NEVER reaches native files.
    {
        let env = ThreeAgentEnv::new();
        fs::write(
            env.worktree.join("notes/labels.md"),
            "---\ntitle: Labels\n---\nUnreviewed tampering!\n",
        )
        .unwrap();
        let legacy = ManualOnlyLegacy;
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::UnreviewedWorktree));
    }

    // Counterexample 2: Hand-edited Continuo-owned managed block is NEVER overwritten.
    {
        let env = ThreeAgentEnv::new();
        let legacy = ManualOnlyLegacy;
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        let proof = takeover
            .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
            .unwrap();
        let lock = env.lock();
        takeover.execute(&lock, &preview.plan, &proof).unwrap();

        // Hand-edit inside `<!-- continuo:start -->` block in Claude Work.
        let cw_path = env.claude_work.join("CLAUDE.md");
        let hand_edited = format!(
            "{}\nHand-edited managed line!\n{}\n",
            marked::START,
            marked::END
        );
        fs::write(&cw_path, &hand_edited).unwrap();

        // Another takeover preview MUST block with HandEdit and preserve the hand edit.
        let p2 = takeover.preview().unwrap();
        assert!(!p2.ready);
        assert!(p2.blockers.iter().any(|b| b.kind == BlockerKind::HandEdit));
        assert_eq!(fs::read_to_string(&cw_path).unwrap(), hand_edited);
    }

    // Counterexample 3: Raw secret in a note body is refused before rendering & NEVER appears in output!
    {
        let env = ThreeAgentEnv::new();
        let legacy = ManualOnlyLegacy;
        let mut hooks = TestHooks::new(&env, &legacy);
        hooks.landings[0].target.always[0].body =
            format!("Never leak {FAKE_SECRET_GHP} in output\n");
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        assert!(!preview.ready);
        assert!(preview
            .blockers
            .iter()
            .any(|b| b.kind == BlockerKind::RenderFailed));
        let dump = serde_json::to_string(&preview).unwrap();
        assert!(!dump.contains(FAKE_SECRET_GHP));
        assert!(!dump.contains(FAKE_SECRET_SK));
    }

    // Counterexample 4: Local absolute path is rejected from entering any Git commit (A5 scan),
    // and takeover itself creates ZERO Git commits.
    {
        let env = ThreeAgentEnv::new();
        let lock = env.lock();
        let host_scan = ScanHost::with_roots(
            &[&env.home, env.paths.config_dir(), &env.worktree],
            Some(&env.repo_id),
        );
        let staging_scanned = Staging::new(&env.paths, Git::default())
            .with_guard(env.guard.clone())
            .with_host(host_scan);
        let bad_note = format!(
            "---\ntitle: Bad\n---\nLook at {}/secret.txt\n",
            env.home.display()
        );
        let err = staging_scanned
            .commit(
                &lock,
                &RepoChangeset {
                    message: "edit: local path".into(),
                    parent: Some(env.commit.clone()),
                    changes: vec![RepoFileChange {
                        path: "notes/bad-local.md".into(),
                        before: None,
                        after: Some(RepoBlob {
                            content: bad_note.into_bytes(),
                            executable: false,
                        }),
                    }],
                },
            )
            .unwrap_err();
        assert!(Code::ScanRejected.is(&err));
    }

    // Crash recovery: simulated crash after `begin_switch` (before `Writer::apply`) -> restart
    // calls `recover(lock)` which rolls back cleanly and restores controllable legacy entries.
    {
        let env = ThreeAgentEnv::new();
        let legacy = MockLegacy::with_controllable_auto();
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let preview = takeover.preview().unwrap();
        let lock = env.lock();
        // Manually simulate a crash right after journal + pause (before native apply).
        let mut st = takeover.state().unwrap();
        legacy.pause_controllable().unwrap();
        st.background_paused = true;
        st.legacy_paused = true;
        st.pending = Some(continuo_core::v2::takeover::TakeoverJournal {
            batch_id: "t1800000000-crash".into(),
            kind: continuo_core::v2::takeover::JournalKind::Takeover,
            binding: preview.plan.clone(),
            commit: env.commit.clone(),
            started_at: NOW,
            pre_background_paused: false,
            pre_legacy_entries: MockLegacy::with_controllable_auto().inspect().unwrap(),
            backup_ready: false,
            switch_id: None,
            keep: vec![],
            given_back: vec![],
            left: vec![],
        });
        continuo_core::v2::takeover::store::save_state(&lock, &st).unwrap();

        let rec = takeover.recover(&lock).unwrap().unwrap();
        assert_eq!(
            rec,
            RecoveryOutcome::RolledBack {
                batch_id: "t1800000000-crash".into(),
                kind: continuo_core::v2::takeover::JournalKind::Takeover,
                legacy_restored: true,
            }
        );
        assert_eq!(
            legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Active)
        );
        assert!(!takeover.state().unwrap().writer_switched);
    }

    // Wait-idle failure: old automatic writer refuses to drain -> aborts with zero native writes
    // and restores controllable legacy entries.
    {
        let env = ThreeAgentEnv::new();
        let mut legacy = MockLegacy::with_controllable_auto();
        legacy.fail_wait = true;
        let hooks = TestHooks::new(&env, &legacy);
        let writer = env.writer();
        let takeover = Takeover {
            paths: &env.paths,
            guard: &env.guard,
            staging: &env.staging,
            writer: &writer,
            host: &env.host,
            worktree: &env.worktree,
            hooks: &hooks,
            now: NOW,
        };
        let before_cw = snapshot_tree(&env.claude_work);
        let preview = takeover.preview().unwrap();
        let proof = takeover
            .authorize_takeover(&app_confirm(preview.binding.as_ref().unwrap()), &preview)
            .unwrap();
        let lock = env.lock();
        let err = takeover.execute(&lock, &preview.plan, &proof).unwrap_err();
        assert!(Code::Blocked.is(&err));
        assert_eq!(snapshot_tree(&env.claude_work), before_cw);
        assert_eq!(
            legacy.auto_state("fake-launchd-sync"),
            Some(LegacyEntryState::Active)
        );
        assert!(!takeover.state().unwrap().writer_switched);
    }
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

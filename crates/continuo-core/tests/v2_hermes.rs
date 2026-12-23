//! B6 acceptance: the Hermes first-party manifest. Round trip, unknown fields kept, idempotence,
//! hand-edit blocking, rollback, interruption, degradation without a confirmed version, scope
//! refusal and real symbolic links, all on temporary homes with fictional configuration.
#![cfg(unix)]
use continuo_core::v2::{
    adapter::{
        host::{AdapterHost, HostRenderResult, HostView},
        manifest,
        planner::{self, MergedPlan, PhysicalPaths, TargetPlan},
        transforms,
    },
    contract::{
        sha256_hex, Adapter, Column, EffectKind, Effects, EntryKind, FileOp, HostEnv, ImportClass,
        ImportContent, ImportItem, Instance, Layer, LegacyDirs, LocalPaths, NodeKind, PathGuard,
        PathScope, Plan, PlanOp, ReadOnlyView, Receipt, Recovery, ResolvedMcp, ResolvedNote,
        ResolvedOnDemand, ResolvedSkill, ResolvedTarget, Resource, SkillFile, SkillInstall,
        SkipReason, Stat, Support, Tier, TxLock,
    },
    writer::Writer,
};
use serde_json::{json, Map, Value};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};

const MANIFEST: &str = include_str!("../src/v2/adapter/first_party/hermes/manifest.toml");
const SAMPLES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/v2/adapter/first_party/hermes/samples"
);
const VERSION: &str = "0.22.5";

fn sample(name: &str) -> String {
    fs::read_to_string(Path::new(SAMPLES).join(name)).unwrap()
}

fn sample_json(name: &str) -> Vec<Value> {
    serde_json::from_str(&sample(name)).unwrap()
}

/// Copy a directory tree, keeping file modes.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        let meta = fs::symlink_metadata(entry.path()).unwrap();
        assert!(!meta.file_type().is_symlink(), "samples hold no links");
        if meta.is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), &dest).unwrap();
            fs::set_permissions(&dest, fs::Permissions::from_mode(meta.permissions().mode()))
                .unwrap();
        }
    }
}

/// Everything under `root` except the local state directory: kind, mode, bytes or link target.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(dir: &Path, skip: &Path, out: &mut BTreeMap<PathBuf, String>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            if path == skip {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            let mode = meta.permissions().mode() & 0o7777;
            if meta.file_type().is_symlink() {
                out.insert(
                    path.clone(),
                    format!("L {:?}", fs::read_link(&path).unwrap()),
                );
            } else if meta.is_dir() {
                out.insert(path.clone(), "D".into());
                walk(&path, skip, out);
            } else {
                out.insert(
                    path.clone(),
                    format!("F {mode:o} {}", sha256_hex(&fs::read(&path).unwrap())),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &root.join(".config"), &mut out);
    out
}

struct Env {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    hm: PathBuf,
    lock: TxLock,
    writer: Writer,
    host: AdapterHost,
}

impl Env {
    /// A temporary HOME with an empty `.hermes` and the writer's local state.
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap().join("home");
        let hm = home.join(".hermes");
        fs::create_dir_all(&hm).unwrap();
        let paths = LocalPaths::for_home(&home);
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        let writer = Writer::new(&paths);
        let host = AdapterHost::new(&home);
        Env {
            _tmp: tmp,
            home,
            hm,
            lock,
            writer,
            host,
        }
    }

    fn adapter(&self) -> impl Adapter {
        manifest::load(MANIFEST)
            .unwrap()
            .with_user_home(self.home.clone())
    }

    fn instance(&self, profile: Option<&str>) -> Instance {
        Instance {
            agent: "hermes".into(),
            home: self.hm.clone(),
            native_profile: profile.map(str::to_string),
            version: Some(VERSION.into()),
            read_only: false,
            skills_home: None,
            skills_with: Vec::new(),
        }
    }

    /// The directory Hermes reads for `profile`.
    fn root(&self, profile: Option<&str>) -> PathBuf {
        match profile {
            Some(p) => self.hm.join("profiles").join(p),
            None => self.hm.clone(),
        }
    }

    fn target(&self, profile: Option<&str>, persona: Option<&str>) -> ResolvedTarget {
        ResolvedTarget {
            layout: "mini-daily".into(),
            id: match profile {
                Some(p) => format!("hermes/{p}"),
                None => "hermes".into(),
            },
            agent: "hermes".into(),
            home: self.hm.clone(),
            native_profile: profile.map(str::to_string),
            persona: persona.map(str::to_string),
            install: SkillInstall::Copy,
            always: vec![],
            on_demand: vec![],
            manual: vec![],
            skills: vec![],
            mcp: vec![],
            extension: Map::new(),
        }
    }

    fn render(&self, inst: &Instance, target: &ResolvedTarget) -> HostRenderResult {
        self.host.render(inst, target).unwrap()
    }

    /// Render, merge through the planner and return what the writer would be handed.
    fn merge(
        &self,
        inst: &Instance,
        target: &ResolvedTarget,
        sources: Option<&dyn ReadOnlyView>,
    ) -> continuo_core::Result<(HostRenderResult, MergedPlan)> {
        let rendered = self.host.render(inst, target)?;
        let tp = TargetPlan {
            target_id: target.id.clone(),
            plan: rendered.plan.clone(),
            write_scope: rendered.scope.write.clone(),
            read_paths: vec![],
            skills: target.skills.clone(),
        };
        let view = HostView::open(&rendered.scope.write, &rendered.scope.fields)?;
        let merged = planner::plan(
            &[tp],
            &[],
            &PhysicalPaths::from_fs(),
            view.materializer(),
            sources,
            &self.writer.ownership()?,
        )?;
        Ok((rendered, merged))
    }

    fn apply(&self, merged: &MergedPlan) -> continuo_core::Result<Option<Receipt>> {
        self.writer.apply(&self.lock, &merged.changeset)
    }

    /// The A6 path: render, merge, apply.
    fn run(
        &self,
        inst: &Instance,
        target: &ResolvedTarget,
        sources: Option<&dyn ReadOnlyView>,
    ) -> continuo_core::Result<Option<Receipt>> {
        let (_, merged) = self.merge(inst, target, sources)?;
        self.apply(&merged)
    }

    fn read_owned(
        &self,
        inst: &Instance,
        receipt: &Receipt,
    ) -> Vec<continuo_core::v2::contract::OwnedRegion> {
        let scope = self.adapter().scope(inst).unwrap();
        let view = HostView::open(&scope.read, &scope.fields).unwrap();
        self.adapter()
            .read_owned(inst, &view, receipt)
            .unwrap()
            .regions
    }

    fn import(&self, inst: &Instance) -> continuo_core::v2::contract::ImportSet {
        let view = self.host.open_read_view(inst).unwrap();
        self.host.import(inst, &view).unwrap().import
    }

    /// All bytes under the temporary HOME, state directory included.
    fn contains_anywhere(&self, needle: &str) -> bool {
        fn walk(dir: &Path, needle: &[u8]) -> bool {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    if walk(&path, needle) {
                        return true;
                    }
                } else if meta.is_file() {
                    let bytes = fs::read(&path).unwrap();
                    if bytes.windows(needle.len()).any(|w| w == needle) {
                        return true;
                    }
                }
            }
            false
        }
        walk(&self.home, needle.as_bytes())
    }
}

fn note(id: &str, layer: Layer, title: &str, body: &str) -> ResolvedNote {
    ResolvedNote {
        id: id.into(),
        layer,
        title: title.into(),
        body: body.into(),
        sha256: sha256_hex(body.as_bytes()),
    }
}

fn sample_notes() -> Vec<ResolvedNote> {
    sample_json("notes.json")
        .iter()
        .map(|n| {
            let layer = match n["layer"].as_str().unwrap() {
                "common" => Layer::Common,
                _ => Layer::Persona,
            };
            note(
                n["id"].as_str().unwrap(),
                layer,
                n["title"].as_str().unwrap(),
                n["body"].as_str().unwrap(),
            )
        })
        .collect()
}

fn mcp(entry: &Value) -> ResolvedMcp {
    ResolvedMcp {
        id: entry["id"].as_str().unwrap().into(),
        layer: Layer::Common,
        transport: entry["transport"].as_str().unwrap().into(),
        fields: entry["fields"].clone(),
        sha256: sha256_hex(entry.to_string().as_bytes()),
    }
}

/// A skill package on disk (the approved source) and the `ResolvedSkill` that describes it.
fn skill_package(
    root: &Path,
    id: &str,
    install: SkillInstall,
    files: &[(&str, &[u8], bool)],
) -> ResolvedSkill {
    let source = root.join(id);
    let mut listed = Vec::new();
    for (rel, bytes, executable) in files {
        let path = rel.split('/').fold(source.clone(), |p, s| p.join(s));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(
            &path,
            fs::Permissions::from_mode(if *executable { 0o755 } else { 0o644 }),
        )
        .unwrap();
        listed.push(SkillFile {
            path: (*rel).into(),
            sha256: sha256_hex(bytes),
            executable: *executable,
            len: bytes.len() as u64,
        });
    }
    ResolvedSkill {
        id: id.into(),
        layer: Layer::Common,
        root: format!("skills/{id}"),
        install,
        sha256: sha256_hex(id.as_bytes()),
        source,
        files: listed,
    }
}

fn source_view(root: &Path) -> HostView {
    HostView::open(&[PathScope::new(root).tree("")], &[]).unwrap()
}

fn items<'a>(
    set: &'a continuo_core::v2::contract::ImportSet,
    kind: EntryKind,
) -> Vec<&'a ImportItem> {
    set.items.iter().filter(|i| i.kind == kind).collect()
}

fn markdown(item: &ImportItem) -> &str {
    match &item.content {
        ImportContent::Note { markdown } => markdown,
        other => panic!("expected a note, got {other:?}"),
    }
}

/// Records every path an adapter asks about, then forwards to the real view.
struct Recording<'a> {
    inner: &'a dyn ReadOnlyView,
    seen: RefCell<Vec<PathBuf>>,
}

impl<'a> Recording<'a> {
    fn new(inner: &'a dyn ReadOnlyView) -> Self {
        Self {
            inner,
            seen: RefCell::new(Vec::new()),
        }
    }
    fn touched(&self, needle: &str) -> bool {
        self.seen
            .borrow()
            .iter()
            .any(|p| p.to_string_lossy().contains(needle))
    }
}

impl ReadOnlyView for Recording<'_> {
    fn read(&self, path: &Path) -> continuo_core::Result<Option<Vec<u8>>> {
        self.seen.borrow_mut().push(path.to_path_buf());
        self.inner.read(path)
    }
    fn stat(&self, path: &Path) -> continuo_core::Result<Option<Stat>> {
        self.seen.borrow_mut().push(path.to_path_buf());
        self.inner.stat(path)
    }
    fn list(&self, dir: &Path) -> continuo_core::Result<Vec<String>> {
        self.seen.borrow_mut().push(dir.to_path_buf());
        self.inner.list(dir)
    }
}

// ---------------------------------------------------------------------------------------------
// Manifest

#[test]
fn the_manifest_declares_exactly_what_hermes_needs() {
    let summary = manifest::validate(MANIFEST).unwrap();
    assert_eq!(summary.info.id, "hermes");
    assert_eq!(summary.info.api, 1);
    assert_eq!(
        summary.supported_versions.as_deref(),
        Some(">=0.22.5, <0.23.0")
    );
    assert!(summary.target_extensions.is_empty());
    assert_eq!(
        summary.mcp_extensions.field_names(),
        [
            "connect_timeout",
            "enabled",
            "idle_timeout_seconds",
            "lazy",
            "timeout"
        ]
    );

    let raw: toml::Table = toml::from_str(MANIFEST).unwrap();
    // Automatic memory, sessions and credentials are excluded by name.
    let exclude: Vec<&str> = raw["exclude"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for name in ["memories", "sessions", "auth.json", ".env"] {
        assert!(exclude.contains(&name), "{name} must be excluded");
    }
    // An unconfirmed version pauses writes.
    assert_eq!(raw["require_version"].as_bool(), Some(true));
    // Copy is the preferred skill install, link stays available.
    let modes: Vec<&str> = raw["skills"]["install_modes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(modes, ["copy", "symlink"]);
    // The built-in list and curator state are other tools' names.
    let ignore: Vec<&str> = raw["skills"]["ignore"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for name in [".curator_*", ".bundled_manifest", ".hub", ".archive"] {
        assert!(ignore.contains(&name));
    }
    // Nothing in a manifest names a program, the network or a local absolute path.
    for forbidden in [
        "/Users/", "/home/", "http://", "https://", "binary", "home_env",
    ] {
        assert!(
            !MANIFEST.contains(forbidden),
            "manifest mentions {forbidden}"
        );
    }
    assert!(!raw.contains_key("portable"));
}

#[test]
fn the_manifest_validates_target_and_mcp_extensions() {
    let adapter = manifest::load(MANIFEST).unwrap();
    // Portable per-server options pass, unknown, nested and security-relevant ones do not.
    let ok = json!({"timeout": 30, "connect_timeout": 5, "lazy": true})
        .as_object()
        .unwrap()
        .clone();
    let kept = adapter.validate_mcp_extension(&ok).unwrap();
    for key in ["timeout", "connect_timeout", "lazy"] {
        assert!(kept.contains_key(key), "{key}");
    }
    for bad in [
        json!({"tools": {"include": ["a"]}}),
        json!({"timeout": 0}),
        json!({"timeout": "soon"}),
        json!({"command": "sh"}),
        json!({"auth": "oauth"}),
    ] {
        assert!(
            adapter
                .validate_mcp_extension(bad.as_object().unwrap())
                .is_err(),
            "{bad} must be refused"
        );
    }
    // `targets.x.hermes` declares nothing, so any option stops the target.
    let any = json!({"skills_mode": "external_dirs"})
        .as_object()
        .unwrap()
        .clone();
    assert!(adapter.validate_target_extension(&any).is_err());
    assert!(adapter
        .validate_target_extension(&Map::new())
        .unwrap()
        .is_empty());
}

// ---------------------------------------------------------------------------------------------
// Detection, scope, memory

#[test]
fn detect_finds_default_and_named_profiles_on_a_real_tree_and_ignores_links_and_noise() {
    let env = Env::new();
    fs::write(env.hm.join("SOUL.md"), "# default\n").unwrap();
    fs::create_dir_all(env.hm.join("profiles/postcards")).unwrap();
    fs::write(env.hm.join("profiles/postcards/SOUL.md"), "# postcards\n").unwrap();
    fs::create_dir_all(env.hm.join("profiles/Not An Id")).unwrap();
    fs::write(env.hm.join("profiles/stray-file"), "x").unwrap();
    // A profile directory that is a link is never followed.
    let elsewhere = env.home.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("SOUL.md"), "# elsewhere\n").unwrap();
    symlink(&elsewhere, env.hm.join("profiles/linked")).unwrap();

    let adapter = env.adapter();
    let host = HostEnv {
        home: env.home.clone(),
        env: BTreeMap::new(),
        roots: vec![],
    };
    let scopes = adapter.detect_scope(&host).unwrap();
    let view = HostView::open(&scopes, &[]).unwrap();
    let mut found: Vec<Option<String>> = adapter
        .detect(&host, &view)
        .unwrap()
        .into_iter()
        .map(|i| {
            assert_eq!(i.home, env.hm);
            assert_eq!(i.agent, "hermes");
            // The host fills the version; detection never runs the program.
            assert_eq!(i.version, None);
            i.native_profile
        })
        .collect();
    found.sort();
    assert_eq!(found, [None, Some("postcards".to_string())]);
}

#[test]
fn scopes_reach_soul_config_and_skills_but_never_memory_sessions_or_credentials() {
    let env = Env::new();
    let adapter = env.adapter();
    let default = adapter.scope(&env.instance(None)).unwrap();
    let named = adapter.scope(&env.instance(Some("postcards"))).unwrap();

    let allowed =
        |scopes: &[PathScope], rel: &str| scopes.iter().any(|s| s.allows(&env.hm.join(rel)));
    for rel in ["SOUL.md", "config.yaml", "skills/x/SKILL.md"] {
        assert!(
            allowed(&default.read, rel) && allowed(&default.write, rel),
            "{rel}"
        );
    }
    for rel in [
        "profiles/postcards/SOUL.md",
        "profiles/postcards/config.yaml",
        "profiles/postcards/skills/x/SKILL.md",
    ] {
        assert!(
            allowed(&named.read, rel) && allowed(&named.write, rel),
            "{rel}"
        );
        assert!(
            !allowed(&default.read, rel),
            "{rel} is not the default home's"
        );
    }
    // The default home never reaches into a profile and the profile never into the default home.
    assert!(!allowed(&named.read, "SOUL.md"));
    // Automatic memory, sessions, credentials and everything else stay out, for both.
    for rel in [
        "memories/USER.md",
        "memories/MEMORY.md",
        "sessions/s1.json",
        "auth.json",
        ".env",
        "state.db",
        "cron/jobs.json",
        "logs/errors.log",
        "profiles/postcards/memories/USER.md",
        "profiles/postcards/sessions/s1.json",
        "profiles/postcards/auth.json",
        "profiles/postcards/.env",
    ] {
        for scope in [&default, &named] {
            assert!(!allowed(&scope.read, rel), "{rel} is readable");
            assert!(!allowed(&scope.write, rel), "{rel} is writable");
        }
    }
    // Structured access to `config.yaml` goes through the host's field rule: only the server
    // table's managed keys are portable, and secret-bearing fields are marked.
    assert_eq!(default.fields.len(), 1);
    let rule = &default.fields[0];
    assert_eq!(rule.path, env.hm.join("config.yaml"));
    assert!(rule.portable.contains(&"/mcp_servers/*/url".to_string()));
    assert!(rule
        .portable
        .contains(&"/mcp_servers/*/timeout".to_string()));
    assert!(!rule.portable.iter().any(|p| p.contains("tools")));
    assert!(rule
        .secret
        .contains(&"/mcp_servers/*/headers/*".to_string()));
    assert!(rule.secret.contains(&"/mcp_servers/*/env/*".to_string()));
    assert_eq!(
        named.fields[0].path,
        env.hm.join("profiles/postcards/config.yaml")
    );
}

#[test]
fn automatic_memory_is_never_read_written_or_listed() {
    let env = Env::new();
    let canaries = [
        ("memories/USER.md", "automatic memory, default home\n"),
        ("memories/MEMORY.md", "more memory\n"),
        ("sessions/s1.json", "{\"transcript\":true}\n"),
        ("auth.json", "{\"token\":\"not-a-real-token\"}\n"),
        (".env", "FAKE_VAR=1\n"),
        (
            "profiles/postcards/memories/USER.md",
            "automatic memory, profile\n",
        ),
        ("profiles/postcards/.env", "FAKE_PROFILE_VAR=1\n"),
        ("SOUL.md", "# default\n"),
        ("profiles/postcards/SOUL.md", "# postcards\n"),
        ("config.yaml", "model: demo\n"),
    ];
    for (rel, bytes) in canaries {
        let path = env.hm.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let adapter = env.adapter();
    let mut touched = false;

    for profile in [None, Some("postcards")] {
        let inst = env.instance(profile);
        let scope = adapter.scope(&inst).unwrap();
        let read = HostView::open(&scope.read, &scope.fields).unwrap();
        let spy = Recording::new(&read);
        adapter.import(&inst, &spy).unwrap();
        touched |= ["memories", "sessions", "auth.json", ".env"]
            .iter()
            .any(|n| spy.touched(n));

        // Render, apply, read back ownership and roll back: the whole cycle.
        let mut target = env.target(profile, Some("work"));
        target.always = sample_notes();
        target.mcp = vec![mcp(&sample_json("mcp.json")[1])];
        let (rendered, merged) = env.merge(&inst, &target, None).unwrap();
        for op in &rendered.plan.ops {
            let p = op.op.path().to_string_lossy().into_owned();
            assert!(
                !["memories", "sessions", "auth.json", ".env"]
                    .iter()
                    .any(|n| p.contains(n)),
                "{p}"
            );
        }
        let receipt = env.apply(&merged).unwrap().unwrap();
        let spy = Recording::new(&read);
        adapter.read_owned(&inst, &spy, &receipt).unwrap();
        touched |= ["memories", "sessions", "auth.json", ".env"]
            .iter()
            .any(|n| spy.touched(n));
        let rollback = env.writer.rollback_plan(&receipt.id).unwrap();
        env.writer.apply(&env.lock, &rollback).unwrap();
    }
    assert!(
        !touched,
        "the adapter asked about automatic memory or credentials"
    );

    // The host's own view refuses them even when asked directly.
    let scope = adapter.scope(&env.instance(None)).unwrap();
    let view = HostView::open(&scope.read, &scope.fields).unwrap();
    for rel in ["memories/USER.md", "auth.json", ".env", "sessions/s1.json"] {
        assert_eq!(
            view.read(&env.hm.join(rel)).unwrap_err().code,
            "out_of_scope"
        );
    }
    // Every canary is byte-for-byte what it was (the rendered files were rolled back).
    for (rel, bytes) in canaries {
        assert_eq!(
            fs::read_to_string(env.hm.join(rel)).unwrap(),
            bytes,
            "{rel}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// SOUL.md

fn write_soul(env: &Env, profile: Option<&str>, text: &str) -> PathBuf {
    let path = env.root(profile).join("SOUL.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn soul_import_and_render_round_trip_keep_the_text_outside_the_block() {
    let env = Env::new();
    let soul = write_soul(&env, None, &sample("native.SOUL.md"));
    let inst = env.instance(None);

    // Import: the person's text is a candidate, the old block is Managed and not imported.
    let imported = env.import(&inst);
    let expected = sample_json("import.json");
    assert_eq!(imported.items.len(), expected.len());
    for (item, want) in imported.items.iter().zip(&expected) {
        assert_eq!(item.kind, EntryKind::Note);
        assert_eq!(item.id, want["id"].as_str().unwrap());
        assert_eq!(
            item.class,
            if want["class"] == "managed" {
                ImportClass::Managed
            } else {
                ImportClass::External
            }
        );
        assert_eq!(item.column, Column::Common);
        assert_eq!(item.source.locator.as_deref(), want["locator"].as_str());
        assert_eq!(item.source.path, soul);
        assert_eq!(
            item.source.sha256,
            sha256_hex(sample("native.SOUL.md").as_bytes())
        );
        assert_eq!(markdown(item), want["markdown"].as_str().unwrap());
        // Hermes runs nothing from SOUL.md: plain text carries no effect.
        assert!(item.effects.is_empty());
    }

    // Render onto a file with no block yet: the person's bytes stay, one block is added.
    fs::write(&soul, sample("native.plain.SOUL.md")).unwrap();
    let mut target = env.target(None, Some("work"));
    target.always = sample_notes();
    let rendered = env.render(&inst, &target);
    assert!(rendered.plan.degradations.is_empty());
    assert!(rendered.plan.effects.is_empty());
    assert_eq!(rendered.plan.ops.len(), 1);
    assert!(matches!(&rendered.plan.ops[0].op, FileOp::MarkedBlock { path, .. } if *path == soul));
    assert!(rendered.plan.budget.resident_chars > 0);
    let receipt = env.run(&inst, &target, None).unwrap().unwrap();
    assert_eq!(receipt.writes, 1);
    assert_eq!(
        fs::read_to_string(&soul).unwrap(),
        sample("rendered.SOUL.md")
    );
    // The writer keeps the person's file mode.
    assert_eq!(
        fs::metadata(&soul).unwrap().permissions().mode() & 0o777,
        0o644
    );

    // Importing the result again: the person's text is unchanged, the block is Managed and holds
    // both notes with their boundary lines.
    let again = env.import(&inst);
    assert_eq!(
        markdown(&again.items[0]).trim_end(),
        sample("native.plain.SOUL.md").trim_end()
    );
    let managed = again
        .items
        .iter()
        .find(|i| i.class == ImportClass::Managed)
        .unwrap();
    assert!(markdown(managed).contains("<!-- continuo:note labels -->"));
    assert!(markdown(managed).contains("<!-- continuo:note catalog -->"));
    // No local path of this machine leaks into anything meant for the library.
    for item in &again.items {
        assert!(!markdown(item).contains(env.home.to_str().unwrap()));
    }
}

#[test]
fn a_named_profile_writes_its_own_soul_and_never_the_default_one() {
    let env = Env::new();
    let default_soul = write_soul(&env, None, "# default home\n");
    let profile_soul = write_soul(&env, Some("postcards"), "# postcards profile\n");
    let before_default = fs::read(&default_soul).unwrap();

    let inst = env.instance(Some("postcards"));
    let mut target = env.target(Some("postcards"), Some("personal"));
    target.always = vec![
        note("labels", Layer::Common, "Labels", "Label every exhibit.\n"),
        note(
            "scrapbook",
            Layer::Persona,
            "Scrapbook",
            "Personal scrapbook rules.\n",
        ),
    ];
    env.run(&inst, &target, None).unwrap().unwrap();
    let text = fs::read_to_string(&profile_soul).unwrap();
    assert!(text.starts_with("# postcards profile\n"));
    assert!(text.contains("Label every exhibit.") && text.contains("Personal scrapbook rules."));
    assert_eq!(fs::read(&default_soul).unwrap(), before_default);

    // The default home gets the common note and its own persona only.
    let inst = env.instance(None);
    let mut target = env.target(None, Some("work"));
    target.always = vec![
        note("labels", Layer::Common, "Labels", "Label every exhibit.\n"),
        note(
            "catalog",
            Layer::Persona,
            "Catalog",
            "Catalog desk rules.\n",
        ),
    ];
    env.run(&inst, &target, None).unwrap().unwrap();
    let default_text = fs::read_to_string(&default_soul).unwrap();
    assert!(default_text.contains("Catalog desk rules."));
    assert!(!default_text.contains("Personal scrapbook rules."));
    assert!(!fs::read_to_string(&profile_soul)
        .unwrap()
        .contains("Catalog desk rules."));
}

#[test]
fn applying_the_same_plan_twice_writes_nothing() {
    let env = Env::new();
    write_soul(&env, None, &sample("native.plain.SOUL.md"));
    fs::write(env.hm.join("config.yaml"), sample("native.config.yaml")).unwrap();
    let repo = env.home.join("repo");
    let skill = skill_package(
        &repo,
        "folio",
        SkillInstall::Copy,
        &[(
            "SKILL.md",
            b"---\nname: folio\ndescription: Fold paper\n---\n# Folio\n",
            false,
        )],
    );
    let inst = env.instance(None);
    let mut target = env.target(None, Some("work"));
    target.always = sample_notes();
    target.mcp = vec![mcp(&sample_json("mcp.json")[0])];
    target.skills = vec![skill];
    let sources = source_view(&repo);

    let first = env.run(&inst, &target, Some(&sources)).unwrap().unwrap();
    assert!(first.writes >= 3);
    let state = snapshot(&env.home);
    let receipts = env.writer.receipts().unwrap().len();

    let (_, merged) = env.merge(&inst, &target, Some(&sources)).unwrap();
    assert!(merged.changeset.is_noop());
    assert!(env.apply(&merged).unwrap().is_none());
    assert_eq!(env.writer.receipts().unwrap().len(), receipts);
    assert_eq!(snapshot(&env.home), state);
    // The same holds for an unrelated re-render with no input change at all.
    assert!(env.run(&inst, &target, Some(&sources)).unwrap().is_none());
}

#[test]
fn a_hand_edit_inside_the_block_blocks_and_one_outside_is_kept() {
    let env = Env::new();
    let soul = write_soul(&env, None, &sample("native.plain.SOUL.md"));
    let inst = env.instance(None);
    let mut target = env.target(None, Some("work"));
    target.always = sample_notes();
    let receipt = env.run(&inst, &target, None).unwrap().unwrap();
    let managed = fs::read_to_string(&soul).unwrap();

    // read_owned: recorded and current agree until someone edits.
    let region = env.read_owned(&inst, &receipt).remove(0);
    assert_eq!(region.recorded, region.current);

    // An edit outside the block is not drift; the next apply keeps it.
    let outside = managed.replace("Never invent exhibits.", "Never invent exhibits. Ever.");
    fs::write(&soul, &outside).unwrap();
    assert_eq!(
        env.read_owned(&inst, &receipt)[0].recorded,
        env.read_owned(&inst, &receipt)[0].current
    );
    target.always[0].body = "Label every exhibit, twice.\n".into();
    target.always[0].sha256 = sha256_hex(target.always[0].body.as_bytes());
    env.run(&inst, &target, None).unwrap().unwrap();
    let after = fs::read_to_string(&soul).unwrap();
    assert!(after.contains("Never invent exhibits. Ever."));
    assert!(after.contains("Label every exhibit, twice."));

    // An edit inside the block blocks every later apply and nothing is overwritten.
    let edited = after.replace("Catalog rules", "Catalog RULES");
    fs::write(&soul, &edited).unwrap();
    let region = env.read_owned(&inst, &receipt).remove(0);
    assert_ne!(region.recorded, region.current);
    target.always[0].body = "Label every exhibit, thrice.\n".into();
    target.always[0].sha256 = sha256_hex(target.always[0].body.as_bytes());
    let state = snapshot(&env.home);
    assert_eq!(
        env.merge(&inst, &target, None).unwrap_err().code,
        "external_change"
    );
    assert_eq!(snapshot(&env.home), state);
    assert_eq!(fs::read_to_string(&soul).unwrap(), edited);

    // Deleting the block by hand is a hand edit too.
    let without = edited
        .lines()
        .filter(|l| !l.contains("continuo:start") && !l.contains("continuo:end"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&soul, &without).unwrap();
    assert_eq!(
        env.merge(&inst, &target, None).unwrap_err().code,
        "external_change"
    );
}

#[test]
fn an_old_block_this_machine_has_no_record_of_is_not_taken_over() {
    let env = Env::new();
    let soul = write_soul(&env, None, &sample("native.SOUL.md"));
    let inst = env.instance(None);
    let mut target = env.target(None, None);
    target.always = vec![note("labels", Layer::Common, "Labels", "Label.\n")];
    // `native.SOUL.md` already holds a block written by something else; taking it over is C5's.
    assert_eq!(env.merge(&inst, &target, None).unwrap_err().code, "blocked");
    assert_eq!(fs::read_to_string(&soul).unwrap(), sample("native.SOUL.md"));
}

// ---------------------------------------------------------------------------------------------
// Rollback and interruption

fn full_target(env: &Env, repo: &Path) -> (ResolvedTarget, Box<HostView>) {
    let skill = skill_package(
        repo,
        "folio",
        SkillInstall::Copy,
        &[
            (
                "SKILL.md",
                b"---\nname: folio\ndescription: Fold paper\n---\n# Folio\n",
                false,
            ),
            ("scripts/fold.sh", b"#!/bin/sh\necho fold\n", true),
        ],
    );
    let mut target = env.target(None, Some("work"));
    target.always = sample_notes();
    target.mcp = vec![mcp(&sample_json("mcp.json")[0])];
    target.skills = vec![skill];
    (target, Box::new(source_view(repo)))
}

fn seed(env: &Env) {
    write_soul(env, None, &sample("native.plain.SOUL.md"));
    fs::write(env.hm.join("config.yaml"), sample("native.config.yaml")).unwrap();
    copy_tree(&Path::new(SAMPLES).join("skills"), &env.hm.join("skills"));
}

#[test]
fn rollback_restores_every_file_and_refuses_after_a_later_outside_change() {
    let env = Env::new();
    seed(&env);
    let repo = env.home.join("repo");
    let (target, sources) = full_target(&env, &repo);
    let inst = env.instance(None);
    let before = snapshot(&env.home);

    let receipt = env.run(&inst, &target, Some(&*sources)).unwrap().unwrap();
    assert_ne!(snapshot(&env.home), before);
    let plan = env.writer.rollback_plan(&receipt.id).unwrap();
    env.writer.apply(&env.lock, &plan).unwrap().unwrap();
    assert_eq!(
        snapshot(&env.home),
        before,
        "bytes, modes and directories are back"
    );
    assert!(env
        .writer
        .ownership()
        .unwrap()
        .values()
        .all(|f| f.iter().all(|f| f.sha256.is_none())));

    // After a later change to a file the receipt wrote, rolling back would lose it: refused.
    let receipt = env.run(&inst, &target, Some(&*sources)).unwrap().unwrap();
    let soul = env.hm.join("SOUL.md");
    let mut text = fs::read_to_string(&soul).unwrap();
    text.push_str("\nAdded by hand later.\n");
    fs::write(&soul, &text).unwrap();
    assert_eq!(
        env.writer.rollback_plan(&receipt.id).unwrap_err().code,
        "external_change"
    );
    assert_eq!(fs::read_to_string(&soul).unwrap(), text);
}

thread_local! {
    static FAIL: Cell<(&'static str, &'static str, usize)> = const { Cell::new(("", "", 0)) };
}

fn interrupt(env: &Env, phase: &'static str, step: &'static str, hit: usize) -> Writer {
    FAIL.set((phase, step, hit));
    env.writer.clone().with_fault(|p, s| {
        let (phase, step, hit) = FAIL.get();
        if p == phase && s == step && hit > 0 {
            FAIL.set((phase, step, hit - 1));
            return hit == 1;
        }
        false
    })
}

#[test]
fn an_interrupted_apply_recovers_to_a_known_state() {
    let env = Env::new();
    seed(&env);
    let repo = env.home.join("repo");
    let (target, sources) = full_target(&env, &repo);
    let inst = env.instance(None);
    let before = snapshot(&env.home);
    let (_, merged) = env.merge(&inst, &target, Some(&*sources)).unwrap();

    // Stopped between two files: the journal stays, nothing else applies, recovery rolls back.
    let flaky = interrupt(&env, "node", "rename", 2);
    assert!(flaky.apply(&env.lock, &merged.changeset).is_err());
    assert_ne!(snapshot(&env.home), before, "one file was already replaced");
    assert_eq!(
        env.writer
            .apply(&env.lock, &merged.changeset)
            .unwrap_err()
            .code,
        "journal_pending"
    );
    let report = env.writer.recover(&env.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(snapshot(&env.home), before);
    assert!(env.writer.receipts().unwrap().is_empty());

    // Stopped after everything was written and read back: recovery completes the receipt.
    let flaky = interrupt(&env, "apply", "readback", 1);
    assert!(flaky.apply(&env.lock, &merged.changeset).is_err());
    let finished = snapshot(&env.home);
    let report = env.writer.recover(&env.lock).unwrap();
    assert!(matches!(report.action, Recovery::Completed { .. }));
    assert_eq!(snapshot(&env.home), finished);
    // ... and the completed state is the converged one: planning again writes nothing.
    let (_, again) = env.merge(&inst, &target, Some(&*sources)).unwrap();
    assert!(again.changeset.is_noop());

    // A third kind of bytes in the middle of an unfinished journal is preserved, not guessed at.
    let rollback = env
        .writer
        .rollback_plan(&env.writer.receipts().unwrap()[0].id)
        .unwrap();
    let flaky = interrupt(&env, "node", "rename", 2);
    assert!(flaky.apply(&env.lock, &rollback).is_err());
    let config = env.hm.join("config.yaml");
    let soul = env.hm.join("SOUL.md");
    fs::write(&soul, "someone else wrote this\n").unwrap();
    fs::write(&config, "someone else wrote this too\n").unwrap();
    let report = env.writer.recover(&env.lock).unwrap();
    assert!(matches!(report.action, Recovery::Blocked { .. }));
    assert_eq!(
        fs::read_to_string(&soul).unwrap(),
        "someone else wrote this\n"
    );
}

// ---------------------------------------------------------------------------------------------
// Missing or unconfirmed version and capability

#[test]
fn an_unconfirmed_or_unsupported_version_pauses_writes_but_not_reading() {
    let env = Env::new();
    write_soul(&env, None, &sample("native.SOUL.md"));
    let mut target = env.target(None, Some("work"));
    target.always = sample_notes();
    let before = snapshot(&env.home);

    for version in [
        None,
        Some("0.21.9"),
        Some("0.23.0"),
        Some("1.0.0"),
        Some("garbage"),
    ] {
        let mut inst = env.instance(None);
        inst.version = version.map(str::to_string);
        // The write scope is empty and the plan is paused.
        let scope = env.host.scope(&inst).unwrap();
        assert!(scope.write.is_empty(), "{version:?}");
        assert!(!scope.read.is_empty(), "{version:?}");
        let rendered = env.render(&inst, &target);
        assert!(rendered.plan.ops.is_empty() || rendered.plan.blocked());
        assert!(rendered.plan.blocked(), "{version:?}");
        assert_eq!(rendered.plan.effects.tier(), Tier::Pause, "{version:?}");
        assert!(rendered
            .plan
            .degradations
            .iter()
            .all(|d| d.support == Support::Blocked));
        assert!(env.merge(&inst, &target, None).is_err());
        assert!(transforms::changeset(
            &rendered.plan,
            &scope.write,
            &HostView::open(&scope.read, &[]).unwrap()
        )
        .is_err());
        // Reading still works: the person's text is offered as before.
        assert_eq!(env.import(&inst).items.len(), 2, "{version:?}");
    }
    // A flagged read-only instance is the same.
    let mut inst = env.instance(None);
    inst.read_only = true;
    assert!(env.host.scope(&inst).unwrap().write.is_empty());
    assert!(env.render(&inst, &target).plan.blocked());
    assert_eq!(snapshot(&env.home), before, "nothing was written");

    // The confirmed version is writable.
    let inst = env.instance(None);
    assert!(!env.host.scope(&inst).unwrap().write.is_empty());
    assert!(!env.render(&inst, &target).plan.blocked());
    for version in ["0.22.5", "0.22.9"] {
        let mut inst = env.instance(None);
        inst.version = Some(version.into());
        assert!(!env.render(&inst, &target).plan.blocked(), "{version}");
    }
}

#[test]
fn capabilities_name_what_hermes_can_do_and_options_it_lacks_are_refused() {
    let env = Env::new();
    let adapter = env.adapter();
    let inst = env.instance(None);
    let caps = adapter.capabilities(&inst);
    for (scope, resource) in [
        ("profile", Resource::Instructions),
        ("profile", Resource::Skills),
        ("profile", Resource::Mcp),
    ] {
        let cap = caps.get(scope, resource).unwrap();
        assert!(cap.read && cap.write && cap.reclaim);
    }
    // Persona is part of SOUL.md; there is no separate persona file.
    assert!(caps.of(Resource::Persona).next().is_none());
    // On a paused version every capability is read-only.
    let mut paused = inst.clone();
    paused.version = None;
    let caps = adapter.capabilities(&paused);
    assert!(!caps.0.is_empty());
    assert!(caps.0.iter().all(|c| c.read && !c.write));

    // `targets.x.hermes` options stop the target; undeclared `mcp.x.hermes` ones are dropped by the host.
    let mut target = env.target(None, None);
    target.extension = json!({"skills_mode": "external_dirs"})
        .as_object()
        .unwrap()
        .clone();
    assert!(env.host.render(&inst, &target).is_err());
    let mut target = env.target(None, None);
    let mut server = mcp(&sample_json("mcp.json")[0]);
    server.fields["x"] = json!({"tools": {"include": ["marker-xyz"]}});
    target.mcp = vec![server];
    // The host drops what the manifest does not declare portable before the adapter runs.
    let rendered = env.host.render(&inst, &target).unwrap();
    assert!(!serde_json::to_string(&rendered.plan)
        .unwrap()
        .contains("marker-xyz"));
    // A transport Hermes does not have is refused, not guessed.
    let mut target = env.target(None, None);
    let mut server = mcp(&sample_json("mcp.json")[0]);
    server.transport = "websocket".into();
    target.mcp = vec![server];
    assert!(env.host.render(&inst, &target).is_err());
    // A persona note for a target without a profile name still lands in the default SOUL.md;
    // a named profile for another agent's target does not.
    let mut target = env.target(None, None);
    target.agent = "codex".into();
    assert!(adapter.render(&inst, &target).is_err());
}

// ---------------------------------------------------------------------------------------------
// Out-of-scope refusal and real links

#[test]
fn operations_outside_the_instance_scope_are_refused_and_nothing_is_written() {
    let env = Env::new();
    write_soul(&env, None, "# default\n");
    write_soul(&env, Some("other"), "# other\n");
    let outside = env.home.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("note.txt"), "keep\n").unwrap();
    let inst = env.instance(None);
    let scope = env.host.scope(&inst).unwrap();
    let view = HostView::open(&scope.write, &[]).unwrap();
    let before = snapshot(&env.home);

    let bad_paths = [
        env.hm.join("memories/USER.md"),
        env.hm.join(".env"),
        env.hm.join("profiles/other/SOUL.md"),
        env.hm.join("auth.json"),
        outside.join("note.txt"),
        env.home.join(".claude/CLAUDE.md"),
    ];
    for path in bad_paths {
        let plan = Plan {
            target: "hermes".into(),
            agent: "hermes".into(),
            ops: vec![PlanOp::from(FileOp::WholeFile {
                path: path.clone(),
                content: b"pwned\n".to_vec(),
                executable: false,
                private: false,
            })],
            effects: Effects::none(),
            degradations: vec![],
            budget: Default::default(),
            manual_steps: vec![],
        };
        assert_eq!(
            transforms::changeset(&plan, &scope.write, &view)
                .unwrap_err()
                .code,
            "out_of_scope",
            "{path:?}"
        );
        let tp = TargetPlan {
            target_id: "hermes".into(),
            plan,
            write_scope: scope.write.clone(),
            read_paths: vec![],
            skills: vec![],
        };
        assert_eq!(
            planner::plan(
                &[tp],
                &[],
                &PhysicalPaths::from_fs(),
                &view,
                None,
                &Default::default()
            )
            .unwrap_err()
            .code,
            "out_of_scope",
            "{path:?}"
        );
    }
    assert_eq!(snapshot(&env.home), before);

    // The adapter itself refuses a name that is not a profile ID or a target for another root.
    let adapter = env.adapter();
    let mut bad = env.instance(Some("../escape"));
    bad.native_profile = Some("../escape".into());
    assert!(adapter.scope(&bad).is_err());
    let mut target = env.target(None, None);
    target.home = env.home.join("elsewhere");
    assert!(adapter.render(&inst, &target).is_err());
}

#[test]
fn a_soul_md_that_is_a_link_is_neither_read_through_nor_replaced() {
    let env = Env::new();
    let real = env.home.join("dotfiles/SOUL.md");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    fs::write(&real, "# kept in my dotfiles\n").unwrap();
    symlink(&real, env.hm.join("SOUL.md")).unwrap();
    let inst = env.instance(None);

    // Import reports it as left out instead of reading across the scope boundary.
    let imported = env.import(&inst);
    assert!(imported.items.is_empty());
    assert!(imported
        .skipped
        .iter()
        .any(|s| s.path == env.hm.join("SOUL.md") && s.reason == SkipReason::OutOfScope));

    // Render cannot turn the link into a file: it is refused and the real file is untouched.
    let mut target = env.target(None, None);
    target.always = vec![note("labels", Layer::Common, "Labels", "Label.\n")];
    let before = snapshot(&env.home);
    assert!(env.run(&inst, &target, None).is_err());
    assert_eq!(snapshot(&env.home), before);
    assert_eq!(
        fs::read_to_string(&real).unwrap(),
        "# kept in my dotfiles\n"
    );
}

#[test]
fn a_skills_directory_that_is_a_link_is_never_written_through() {
    let env = Env::new();
    let shared = env.home.join("shared-skills");
    fs::create_dir_all(&shared).unwrap();
    symlink(&shared, env.hm.join("skills")).unwrap();
    let repo = env.home.join("repo");
    let skill = skill_package(
        &repo,
        "folio",
        SkillInstall::Copy,
        &[(
            "SKILL.md",
            b"---\nname: folio\ndescription: Fold paper\n---\n",
            false,
        )],
    );
    let mut target = env.target(None, None);
    target.skills = vec![skill];
    let before = snapshot(&env.home);
    let result = env.run(&env.instance(None), &target, Some(&source_view(&repo)));
    assert!(
        result.is_err(),
        "writing through a linked skills root must stop"
    );
    assert!(
        fs::read_dir(&shared).unwrap().next().is_none(),
        "the link target stayed empty"
    );
    assert_eq!(snapshot(&env.home), before);
}

#[test]
fn a_symlink_install_is_a_real_link_that_drift_detection_can_see() {
    let env = Env::new();
    seed(&env);
    let repo = env.home.join("repo");
    let skill = skill_package(
        &repo,
        "folio",
        SkillInstall::Symlink,
        &[(
            "SKILL.md",
            b"---\nname: folio\ndescription: Fold paper\n---\n# Folio\n",
            false,
        )],
    );
    let inst = env.instance(None);
    let mut target = env.target(None, None);
    target.install = SkillInstall::Symlink;
    target.skills = vec![skill.clone()];

    let (_, merged) = env.merge(&inst, &target, None).unwrap();
    // A link is an external reference and needs the person's confirmation.
    assert!(merged
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::ExternalReference));
    assert_eq!(merged.effects.tier(), Tier::Confirm);
    let receipt = env.apply(&merged).unwrap().unwrap();
    let link = env.hm.join("skills/folio");
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read_link(&link).unwrap(), skill.source);
    // Hermes's own view of the skills tree refuses to read across the link: the target is not
    // in scope, so the host never exposes the library checkout through the agent's directory.
    let scope = env.adapter().scope(&inst).unwrap();
    let view = HostView::open(&scope.read, &[]).unwrap();
    assert_eq!(
        view.read(&link.join("SKILL.md")).unwrap_err().code,
        "out_of_scope"
    );
    assert_eq!(view.stat(&link).unwrap().unwrap().kind, NodeKind::Symlink);

    // Unchanged and a second plan writes nothing.
    let regions = env.read_owned(&inst, &receipt);
    let region = regions.iter().find(|r| r.path == link).unwrap();
    assert_eq!(region.recorded, region.current);
    assert!(env
        .merge(&inst, &target, None)
        .unwrap()
        .1
        .changeset
        .is_noop());

    // Pointing the link elsewhere by hand is drift and blocks the next plan.
    let other = env.home.join("other-checkout");
    fs::create_dir_all(&other).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&other, &link).unwrap();
    let region = env
        .read_owned(&inst, &receipt)
        .into_iter()
        .find(|r| r.path == link)
        .unwrap();
    assert_ne!(region.recorded, region.current);

    // Put it back; rollback removes the link and leaves the neighbouring skills alone.
    fs::remove_file(&link).unwrap();
    symlink(&skill.source, &link).unwrap();
    let plan = env.writer.rollback_plan(&receipt.id).unwrap();
    env.writer.apply(&env.lock, &plan).unwrap();
    assert!(fs::symlink_metadata(&link).is_err());
    assert!(env.hm.join("skills/own-guide/SKILL.md").exists());
}

// ---------------------------------------------------------------------------------------------
// Skills

fn skill_ids(set: &continuo_core::v2::contract::ImportSet) -> Vec<String> {
    let mut ids: Vec<String> = items(set, EntryKind::Skill)
        .iter()
        .map(|i| i.id.clone())
        .collect();
    ids.sort();
    ids
}

#[test]
fn import_walks_categories_skips_other_tools_and_reports_new_skills_as_candidates() {
    let env = Env::new();
    copy_tree(&Path::new(SAMPLES).join("skills"), &env.hm.join("skills"));
    fs::write(
        env.hm.join("skills/.bundled_manifest"),
        sample("bundled_manifest.v1"),
    )
    .unwrap();
    let imported = env.import(&env.instance(None));

    // The person's own skills and the ones the curator wrote are candidates, one level of
    // category deep. Nothing is Managed: Continuo has written nothing here.
    assert_eq!(
        skill_ids(&imported),
        ["field-notes", "own-guide", "palette"]
    );
    for item in items(&imported, EntryKind::Skill) {
        assert_eq!(item.class, ImportClass::External);
        assert_eq!(item.column, Column::Common);
        assert!(
            matches!(&item.content, ImportContent::Skill { root } if root.starts_with(env.hm.join("skills")))
        );
        assert!(item.effects.is_empty());
    }
    let palette = imported.items.iter().find(|i| i.id == "palette").unwrap();
    assert!(
        matches!(&palette.content, ImportContent::Skill { root } if root.ends_with("skills/museum/palette"))
    );
    // Built-ins, curator state, hub state, the archive and the list itself belong to Hermes.
    let skipped: Vec<String> = imported
        .skipped
        .iter()
        .inspect(|s| assert_eq!(s.reason, SkipReason::OtherTool))
        .map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    for name in [
        "builtin-tour",
        "builtin-quiz",
        ".curator_state",
        ".hub",
        ".archive",
        ".bundled_manifest",
    ] {
        assert!(
            skipped.contains(&name.to_string()),
            "{name} should be skipped: {skipped:?}"
        );
    }
    // Reading never changed a byte.
    let skills = env.hm.join("skills");
    let copy = env.home.join("copy");
    copy_tree(&skills, &copy);
    assert_eq!(snapshot(&copy).len(), snapshot(&skills).len());
}

#[test]
fn skills_hermes_did_not_get_from_continuo_are_never_adopted_overwritten_or_removed() {
    let env = Env::new();
    copy_tree(&Path::new(SAMPLES).join("skills"), &env.hm.join("skills"));
    fs::write(
        env.hm.join("skills/.bundled_manifest"),
        sample("bundled_manifest.v1"),
    )
    .unwrap();
    let repo = env.home.join("repo");
    let skill = skill_package(
        &repo,
        "folio",
        SkillInstall::Copy,
        &[(
            "SKILL.md",
            b"---\nname: folio\ndescription: Fold paper\n---\n",
            false,
        )],
    );
    let inst = env.instance(None);
    let mut target = env.target(None, None);
    target.skills = vec![skill];
    let sources = source_view(&repo);
    let skills = env.hm.join("skills");
    let neighbours = snapshot(&skills);

    let receipt = env.run(&inst, &target, Some(&sources)).unwrap().unwrap();
    // Only the new skill's own files appear; every neighbour is byte-identical.
    let after = snapshot(&skills);
    for (path, state) in &neighbours {
        assert_eq!(after.get(path), Some(state), "{path:?} changed");
    }
    // (An empty resident set still writes an empty block into SOUL.md; that is not a skill.)
    let in_skills = |p: &Path| p.starts_with(&skills);
    assert!(receipt
        .entries
        .iter()
        .filter(|e| in_skills(&e.path))
        .all(|e| e.path.starts_with(skills.join("folio"))));
    let owned = env.writer.ownership().unwrap();
    assert!(owned
        .keys()
        .filter(|p| in_skills(p))
        .all(|p| p.starts_with(skills.join("folio"))));

    // A skill the curator creates afterwards is a candidate again, and re-applying neither
    // adopts nor deletes it.
    fs::create_dir_all(skills.join("notes/fresh")).unwrap();
    fs::write(
        skills.join("notes/fresh/SKILL.md"),
        "---\nname: fresh\ndescription: New idea\n---\n",
    )
    .unwrap();
    let fresh = snapshot(&skills);
    assert!(env.run(&inst, &target, Some(&sources)).unwrap().is_none());
    assert_eq!(snapshot(&skills), fresh);
    let imported = env.import(&inst);
    let ids = skill_ids(&imported);
    assert!(ids.contains(&"fresh".to_string()));
    assert!(imported
        .items
        .iter()
        .filter(|i| i.kind == EntryKind::Skill)
        .all(|i| i.class == ImportClass::External));
    // The one Continuo installed is listed too, as a candidate of this machine's own making;
    // it is the host's job (B7) to match it against ownership, not the adapter's.
    assert!(ids.contains(&"folio".to_string()));
    // No region of `read_owned` belongs to a skill Continuo did not install.
    let regions = env.read_owned(&inst, &receipt);
    assert!(regions
        .iter()
        .filter(|r| in_skills(&r.path))
        .all(|r| r.path.starts_with(skills.join("folio"))));

    // Rolling back removes only what was installed.
    let plan = env.writer.rollback_plan(&receipt.id).unwrap();
    env.writer.apply(&env.lock, &plan).unwrap();
    assert!(!skills.join("folio").exists());
    assert!(skills.join("notes/fresh/SKILL.md").exists());
    assert!(skills.join("own-guide/SKILL.md").exists());
}

#[test]
fn a_copy_install_is_verified_keeps_modes_and_reports_executable_effects() {
    let env = Env::new();
    let repo = env.home.join("repo");
    let md: &[u8] =
        b"---\nname: folio\ndescription: Fold paper\nallowed-tools: Bash\n---\n# Folio\n";
    let skill = skill_package(
        &repo,
        "folio",
        SkillInstall::Copy,
        &[
            ("SKILL.md", md, false),
            ("scripts/fold.sh", b"#!/bin/sh\necho fold\n", true),
        ],
    );
    let inst = env.instance(Some("postcards"));
    fs::create_dir_all(env.root(Some("postcards"))).unwrap();
    let mut target = env.target(Some("postcards"), None);
    target.skills = vec![skill.clone()];

    let (_, merged) = env
        .merge(&inst, &target, Some(&source_view(&repo)))
        .unwrap();
    let kinds: Vec<EffectKind> = merged.effects.0.iter().map(|e| e.kind).collect();
    // What its text brings is judged from what is there now, by the service
    // (`codex_landings/doors.rs`).
    for kind in [EffectKind::ExecutableBit, EffectKind::ExecutableContent] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
    assert_eq!(merged.effects.tier(), Tier::Confirm);
    env.apply(&merged).unwrap().unwrap();
    let dest = env.root(Some("postcards")).join("skills/folio");
    assert_eq!(fs::read(dest.join("SKILL.md")).unwrap(), md);
    assert_eq!(
        fs::metadata(dest.join("scripts/fold.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(
        fs::metadata(dest.join("SKILL.md"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    // Not in the default home.
    assert!(!env.hm.join("skills/folio").exists());

    // A source file that is no longer the approved bytes is refused before any write.
    fs::write(
        skill.source.join("scripts/fold.sh"),
        "#!/bin/sh\necho tampered\n",
    )
    .unwrap();
    let state = snapshot(&env.home);
    let err = env
        .merge(&inst, &target, Some(&source_view(&repo)))
        .err()
        .unwrap();
    assert_eq!(err.code, "external_change");
    assert_eq!(snapshot(&env.home), state);
}

#[test]
fn on_demand_notes_become_skills_for_everyone_and_a_one_line_index_for_a_persona() {
    let env = Env::new();
    write_soul(&env, None, "# default\n");
    let inst = env.instance(None);
    let mut target = env.target(None, Some("work"));
    target.on_demand = vec![
        ResolvedOnDemand {
            id: "palette".into(),
            layer: Layer::Common,
            path: env.home.join("library/palette.md"),
            when: "Choosing paper colours".into(),
            title: "Palette".into(),
            body: "Pick colours from the shelf.\n".into(),
            sha256: sha256_hex(b"palette"),
            paths: Vec::new(),
        },
        ResolvedOnDemand {
            id: "captions".into(),
            layer: Layer::Persona,
            path: env.home.join("library/captions.md"),
            when: "Writing captions".into(),
            title: "Captions".into(),
            body: "Short captions only.\n".into(),
            sha256: sha256_hex(b"captions"),
            paths: Vec::new(),
        },
    ];
    env.run(&inst, &target, None).unwrap().unwrap();
    let skill = fs::read_to_string(env.hm.join("skills/palette/SKILL.md")).unwrap();
    assert!(skill.starts_with("---\nname: palette\ndescription: \"Choosing paper colours\"\n---\n"));
    let soul = fs::read_to_string(env.hm.join("SOUL.md")).unwrap();
    assert!(soul.contains("- Captions: Writing captions"));
    // The persona's text itself is not copied into a skill other profiles could read.
    assert!(!env.hm.join("skills/captions").exists());
    assert!(!soul.contains("Short captions only."));
}

// ---------------------------------------------------------------------------------------------
// MCP in config.yaml

fn top_level_blocks(text: &str) -> BTreeMap<String, String> {
    let mut blocks: BTreeMap<String, String> = BTreeMap::new();
    let mut key = String::new();
    for line in text.split_inclusive('\n') {
        if !line.starts_with([' ', '#', '\t', '\n']) {
            key = line.split(':').next().unwrap().to_string();
        }
        blocks.entry(key.clone()).or_default().push_str(line);
    }
    blocks
}

#[test]
fn mcp_merge_changes_only_the_server_block_and_keeps_every_other_key_and_server() {
    let env = Env::new();
    let native = sample("native.config.yaml");
    let config = env.hm.join("config.yaml");
    fs::write(&config, &native).unwrap();
    let inst = env.instance(None);
    let mut target = env.target(None, None);
    target.mcp = sample_json("mcp.json").iter().map(mcp).collect();

    let (rendered, merged) = env.merge(&inst, &target, None).unwrap();
    // Connections and secret destinations are reported, so the plan asks for confirmation.
    let kinds: Vec<EffectKind> = rendered.plan.effects.0.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&EffectKind::McpConnection));
    assert!(kinds.contains(&EffectKind::SecretDestination));
    assert_eq!(merged.effects.tier(), Tier::Confirm);
    env.apply(&merged).unwrap().unwrap();

    let after = fs::read_to_string(&config).unwrap();
    // Every other top-level block, comments included, is byte-for-byte the same.
    let old = top_level_blocks(&native);
    let new = top_level_blocks(&after);
    for key in old.keys().filter(|k| *k != "mcp_servers") {
        assert_eq!(old[key], new[key], "{key}");
    }
    let doc: Value = serde_yaml::from_str(&after).unwrap();
    let servers = doc["mcp_servers"].as_object().unwrap();
    // The server this plan did not manage is still there, unchanged.
    let old_doc: Value = serde_yaml::from_str(&native).unwrap();
    assert_eq!(servers["scanner"], old_doc["mcp_servers"]["scanner"]);
    assert_eq!(servers["ledger"], old_doc["mcp_servers"]["ledger"]);
    assert_eq!(
        servers["ledger"]["tools"]["include"],
        json!(["search_catalog"])
    );
    // Managed servers: Hermes's field names, `enabled: true`, portable options, handles only.
    assert_eq!(
        servers["archive"]["url"],
        "https://catalog.paper.invalid/mcp"
    );
    assert_eq!(servers["archive"]["enabled"], true);
    assert_eq!(servers["archive"]["timeout"], 45);
    assert_eq!(
        servers["archive"]["headers"]["Authorization"],
        "Bearer ${secret:archive-token}"
    );
    assert_eq!(servers["loupe"]["command"], "paper-loupe");
    assert_eq!(servers["loupe"]["args"], json!(["--serve"]));
    assert_eq!(servers["loupe"]["cwd"], "/srv/paper-demo");
    assert_eq!(servers["loupe"]["env"]["LOUPE_KEY"], "${secret:loupe-key}");
    assert!(servers["loupe"].get("type").is_none());

    // Idempotent, and drift inside a managed server is detected through its pointer.
    assert!(env
        .merge(&inst, &target, None)
        .unwrap()
        .1
        .changeset
        .is_noop());
    let receipt = env.writer.receipts().unwrap().remove(0);
    let regions = env.read_owned(&inst, &receipt);
    assert!(regions.iter().all(|r| r.recorded == r.current));
    let regions: Vec<_> = regions.into_iter().filter(|r| r.path == config).collect();
    assert_eq!(regions.len(), 2);
    fs::write(
        &config,
        after.replace(
            "https://catalog.paper.invalid/mcp",
            "https://elsewhere.invalid/mcp",
        ),
    )
    .unwrap();
    let regions = env.read_owned(&inst, &receipt);
    let archive = regions
        .iter()
        .find(|r| r.locator.as_deref() == Some("/mcp_servers/archive"))
        .unwrap();
    assert_ne!(archive.recorded, archive.current);
    let loupe = regions
        .iter()
        .find(|r| r.locator.as_deref() == Some("/mcp_servers/loupe"))
        .unwrap();
    assert_eq!(loupe.recorded, loupe.current);
    assert_eq!(
        env.merge(&inst, &target, None).unwrap_err().code,
        "external_change"
    );

    // A profile has its own file.
    let named = env.instance(Some("postcards"));
    fs::create_dir_all(env.root(Some("postcards"))).unwrap();
    let mut target = env.target(Some("postcards"), None);
    target.mcp = vec![mcp(&sample_json("mcp.json")[1])];
    env.run(&named, &target, None).unwrap().unwrap();
    let profile_doc: Value = serde_yaml::from_str(
        &fs::read_to_string(env.root(Some("postcards")).join("config.yaml")).unwrap(),
    )
    .unwrap();
    assert!(profile_doc["mcp_servers"]["loupe"].is_object());
    assert!(!fs::read_to_string(&config).unwrap().contains("postcards"));
}

#[test]
fn mcp_import_hides_secrets_and_reports_what_stays_native() {
    let env = Env::new();
    let raw = format!("sk-live-{}", "Q1w2E3r4".repeat(4));
    fs::write(
        env.hm.join("config.yaml"),
        format!(
            "model: demo\nmemories:\n  enabled: true\nmcp_servers:\n  archive:\n    url: https://catalog.paper.invalid/mcp?token={raw}\n    headers:\n      Authorization: \"Bearer {raw}\"\n      X-Region: north\n    enabled: true\n    timeout: 30\n    tools:\n      include: [search_catalog]\n  loupe:\n    command: paper-loupe\n    args: [--serve]\n    env:\n      LOUPE_KEY: ${{LOUPE_KEY}}\n"
        ),
    )
    .unwrap();
    let inst = env.instance(None);
    let view = env.host.open_read_view(&inst).unwrap();
    let result = env.host.import(&inst, &view).unwrap();
    let json = serde_json::to_string(&result.import).unwrap();
    assert!(
        !json.contains(&raw),
        "the secret reached the adapter or its output"
    );
    assert!(!json.contains("memories") && !json.contains("model"));
    let mcp_items = items(&result.import, EntryKind::Mcp);
    assert_eq!(mcp_items.len(), 2);
    let archive = mcp_items.iter().find(|i| i.id == "archive").unwrap();
    assert!(!archive.secrets.is_empty());
    assert!(matches!(archive.column, Column::Attention { .. }));
    // Portable options come along; the filter, which is not portable, is reported and stays.
    let ImportContent::Mcp { fields } = &archive.content else {
        panic!()
    };
    assert_eq!(fields["x"]["timeout"], 30);
    assert!(archive.untranslatable.contains(&"tools".to_string()));
    assert!(archive
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::McpConnection));
    // A native `${VAR}` reference is kept as an environment reference, not as a secret.
    let loupe = mcp_items.iter().find(|i| i.id == "loupe").unwrap();
    assert!(loupe.secrets.is_empty());
    let ImportContent::Mcp { fields } = &loupe.content else {
        panic!()
    };
    assert_eq!(fields["env"]["LOUPE_KEY"], "${env:LOUPE_KEY}");
}

#[test]
fn secret_values_never_reach_plans_files_receipts_or_notes() {
    let env = Env::new();
    write_soul(&env, None, "# default\n");
    fs::write(env.hm.join("config.yaml"), "model: demo\n").unwrap();
    let raw = format!("sk-live-{}", "Z9y8X7w6".repeat(4));
    let inst = env.instance(None);

    // A raw value inside an MCP header is replaced by a handle before the adapter runs.
    let mut target = env.target(None, None);
    let mut server = mcp(&sample_json("mcp.json")[0]);
    server.fields["headers"]["Authorization"] = Value::String(format!("Bearer {raw}"));
    target.mcp = vec![server];
    let rendered = env.render(&inst, &target);
    assert!(!serde_json::to_string(&rendered.plan)
        .unwrap()
        .contains(&raw));
    env.run(&inst, &target, None).unwrap().unwrap();
    assert!(
        !env.contains_anywhere(&raw),
        "a secret reached a file, journal, backup or receipt"
    );
    assert!(fs::read_to_string(env.hm.join("config.yaml"))
        .unwrap()
        .contains("${secret:"));

    // A resident note that holds a raw credential is refused.
    let mut target = env.target(None, None);
    target.always = vec![note(
        "leak",
        Layer::Common,
        "Leak",
        &format!("token: {raw}\n"),
    )];
    assert!(env.host.render(&inst, &target).is_err());
    assert!(!fs::read_to_string(env.hm.join("SOUL.md"))
        .unwrap()
        .contains("continuo:start"));
    // ... and a native file that holds one is not read.
    fs::write(
        env.hm.join("SOUL.md"),
        format!("# default\nMy key is {raw}\n"),
    )
    .unwrap();
    let imported = env.import(&inst);
    assert!(items(&imported, EntryKind::Note).is_empty());
    assert!(imported
        .skipped
        .iter()
        .any(|s| s.reason == SkipReason::NotRead));
    assert!(!serde_json::to_string(&imported).unwrap().contains(&raw));
}

// ---------------------------------------------------------------------------------------------
// Shared host, planner and transform regressions.

#[test]
fn gap_bundled_manifest_in_hermes_own_format_marks_the_built_ins() {
    let env = Env::new();
    copy_tree(&Path::new(SAMPLES).join("skills"), &env.hm.join("skills"));
    fs::write(
        env.hm.join("skills/.bundled_manifest"),
        sample("bundled_manifest.v2"),
    )
    .unwrap();
    let imported = env.import(&env.instance(None));
    assert_eq!(
        skill_ids(&imported),
        ["field-notes", "own-guide", "palette"]
    );
}

#[test]
fn gap_a_linked_skill_leaving_the_scope_is_reported_not_silently_dropped() {
    let env = Env::new();
    let project = env.home.join("project/.claude/skills/linked");
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join("SKILL.md"),
        "---\nname: linked\ndescription: x\n---\n",
    )
    .unwrap();
    fs::create_dir_all(env.hm.join("skills")).unwrap();
    symlink(&project, env.hm.join("skills/linked")).unwrap();
    let imported = env.import(&env.instance(None));
    assert!(
        skill_ids(&imported).is_empty(),
        "nothing is read across the link"
    );
    assert!(
        imported
            .skipped
            .iter()
            .any(|s| s.path == env.hm.join("skills/linked") && s.reason == SkipReason::OutOfScope),
        "the link must be listed so the person (and B7) can decide about it"
    );
}

#[test]
fn a_skill_with_the_same_name_as_an_unowned_one_stops_instead_of_overwriting() {
    let env = Env::new();
    copy_tree(&Path::new(SAMPLES).join("skills"), &env.hm.join("skills"));
    let repo = env.home.join("repo");
    let skill = skill_package(
        &repo,
        "own-guide",
        SkillInstall::Copy,
        &[(
            "SKILL.md",
            b"---\nname: own-guide\ndescription: Replacement\n---\n",
            false,
        )],
    );
    let mut target = env.target(None, None);
    target.skills = vec![skill];
    let before = fs::read(env.hm.join("skills/own-guide/SKILL.md")).unwrap();
    let result = env.run(&env.instance(None), &target, Some(&source_view(&repo)));
    assert!(result.is_err());
    assert_eq!(
        fs::read(env.hm.join("skills/own-guide/SKILL.md")).unwrap(),
        before
    );
}

#[test]
fn a_server_written_by_hand_is_not_taken_over_and_keeps_its_native_only_keys() {
    let env = Env::new();
    let native = sample("native.config.yaml").replace("  ledger:\n", "  archive:\n");
    fs::write(env.hm.join("config.yaml"), &native).unwrap();
    let mut target = env.target(None, None);
    target.mcp = vec![mcp(&sample_json("mcp.json")[0])];
    let err = env.run(&env.instance(None), &target, None).unwrap_err();
    assert_eq!(err.code, "blocked");
    assert_eq!(
        fs::read_to_string(env.hm.join("config.yaml")).unwrap(),
        native
    );
}

#[test]
fn gap_a_comment_that_follows_the_server_block_is_not_part_of_it() {
    let env = Env::new();
    let native = "mcp_servers:\n  scanner:\n    command: paper-scan\n# logging section\nlogging:\n  level: info\n";
    fs::write(env.hm.join("config.yaml"), native).unwrap();
    let mut target = env.target(None, None);
    target.mcp = vec![mcp(&sample_json("mcp.json")[1])];
    env.run(&env.instance(None), &target, None)
        .unwrap()
        .unwrap();
    assert!(fs::read_to_string(env.hm.join("config.yaml"))
        .unwrap()
        .contains("# logging section\nlogging:\n  level: info\n"));
}

#[test]
fn gap_detection_never_reaches_a_profiles_automatic_memory() {
    let env = Env::new();
    let adapter = env.adapter();
    let host = HostEnv {
        home: env.home.clone(),
        env: BTreeMap::new(),
        roots: vec![],
    };
    let scopes = adapter.detect_scope(&host).unwrap();
    assert!(scopes
        .iter()
        .all(|s| !s.allows(&env.hm.join("profiles/postcards/memories/USER.md"))));
    assert!(scopes
        .iter()
        .all(|s| !s.allows(&env.hm.join("profiles/postcards/.env"))));
}

#[test]
fn host_resolves_the_first_install_mode_only_when_the_layout_omits_it() {
    let env = Env::new();
    let inst = env.instance(None);
    assert_eq!(
        env.host.skill_install(&inst, None).unwrap(),
        SkillInstall::Copy
    );
    assert_eq!(
        env.host
            .skill_install(&inst, Some(SkillInstall::Symlink))
            .unwrap(),
        SkillInstall::Symlink
    );
    let reversed = MANIFEST.replace(r#"["copy", "symlink"]"#, r#"["symlink", "copy"]"#);
    assert_eq!(
        manifest::load(&reversed)
            .unwrap()
            .skill_install(Some(VERSION), None)
            .unwrap(),
        SkillInstall::Symlink
    );
    let copy_only =
        manifest::load(&MANIFEST.replace(r#"["copy", "symlink"]"#, r#"["copy"]"#)).unwrap();
    assert!(copy_only
        .skill_install(Some(VERSION), Some(SkillInstall::Symlink))
        .is_err());
}

#[test]
fn scan_asks_the_program_and_reads_the_installation_only_without_one() {
    use continuo_core::v2::{
        contract::{Caller, Policy},
        service::{Service, ServiceEnv},
    };
    let env = Env::new();
    let service =
        Service::new(ServiceEnv::new(env.home.clone(), LegacyDirs::new(&env.home, None)).unwrap());
    let profile = env.root(Some("paper"));
    fs::create_dir_all(&profile).unwrap();
    fs::write(profile.join("VERSION"), VERSION).unwrap();
    let scan = |version: Option<&str>, read_only: bool| {
        let output = service
            .call(&Caller::cli_batch(Policy::FULL), "local.scan", json!({}))
            .unwrap();
        let instances: Vec<Instance> = serde_json::from_value(output["instances"].clone()).unwrap();
        assert_eq!(instances.len(), 2);
        for instance in instances {
            assert_eq!(instance.agent, "hermes");
            assert_eq!(instance.version.as_deref(), version);
            assert_eq!(instance.read_only, read_only);
            assert_eq!(
                env.host.scope(&instance).unwrap().write.is_empty(),
                read_only
            );
        }
    };
    scan(None, true);
    let cli = env.home.join(".local/bin/hermes");
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    fs::write(&cli, "#!/bin/sh\necho 'Hermes v0.22.6'\n").unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    scan(Some("0.22.6"), false);
    // Installed from its source, the files beside the code may name another version, also one
    // that is not supported. The program that runs counts, and is written for.
    let install = env.hm.join("hermes-agent");
    fs::create_dir_all(install.join("hermes_cli")).unwrap();
    let own = install.join("hermes");
    fs::rename(&cli, &own).unwrap();
    std::os::unix::fs::symlink(&own, &cli).unwrap();
    for other in ["0.22.7", "0.22.4", "0.23.0"] {
        fs::write(install.join("VERSION"), other).unwrap();
        scan(Some("0.22.6"), false);
    }
    // One that does not say its version is not written for, whatever they name.
    fs::write(install.join("VERSION"), "0.22.7").unwrap();
    fs::write(&own, "#!/bin/sh\nexit 1\n").unwrap();
    scan(None, true);
    // Without a program they are what there is.
    for gone in [&cli, &own, &install.join("VERSION")] {
        fs::remove_file(gone).unwrap();
    }
    fs::write(
        install.join("pyproject.toml"),
        "[project]\nname='hermes-agent'\nversion='0.22.7'\n",
    )
    .unwrap();
    scan(Some("0.22.7"), false);
    fs::write(
        install.join("hermes_cli/__init__.py"),
        "__version__ = '0.22.5'\nraise RuntimeError()\n",
    )
    .unwrap();
    scan(Some(VERSION), false);
    fs::write(install.join("VERSION"), "0.22.8\n").unwrap();
    scan(Some("0.22.8"), false);
    fs::write(
        install.join("install-stamp.json"),
        r#"{"baseVersion":"0.23.0"}"#,
    )
    .unwrap();
    scan(Some("0.23.0"), true);
}

#[test]
fn profile_detection_and_skill_links_never_open_automatic_memory() {
    let env = Env::new();
    let profile = env.root(Some("paper"));
    let memories = profile.join("memories");
    fs::create_dir_all(&memories).unwrap();
    fs::write(memories.join("SKILL.md"), "automatic-memory-canary").unwrap();
    fs::create_dir_all(profile.join("skills/category")).unwrap();
    let link = profile.join("skills/category/linked");
    symlink(&memories, &link).unwrap();
    let host = HostEnv {
        home: env.home.clone(),
        ..HostEnv::default()
    };
    let adapter = env.adapter();
    let view = HostView::open(&adapter.detect_scope(&host).unwrap(), &[]).unwrap();
    assert!(adapter
        .detect(&host, &view)
        .unwrap()
        .iter()
        .any(|i| i.native_profile.as_deref() == Some("paper")));
    for rel in [
        "memories",
        "memories/SKILL.md",
        "sessions",
        "auth.json",
        ".env",
    ] {
        let path = profile.join(rel);
        assert_eq!(view.stat(&path).unwrap_err().code, "out_of_scope");
        assert_eq!(view.read(&path).unwrap_err().code, "out_of_scope");
        assert_eq!(view.list(&path).unwrap_err().code, "out_of_scope");
    }
    let inst = env.instance(Some("paper"));
    let imported = env.import(&inst);
    assert!(imported
        .skipped
        .iter()
        .any(|s| s.path == link && s.reason == SkipReason::OutOfScope));
    assert!(skill_ids(&imported).is_empty());
    assert!(!serde_json::to_string(&imported)
        .unwrap()
        .contains("automatic-memory-canary"));
    let scope = adapter.scope(&inst).unwrap();
    for s in scope.read.iter().chain(&scope.write) {
        assert!(s.exclude.contains(&"profiles/paper/memories".to_owned()));
        assert!(!s.allows(&memories.join("SKILL.md")));
    }
}

#[test]
fn empty_resident_set_does_not_create_soul_or_ownership_but_clears_an_owned_block() {
    let env = Env::new();
    let inst = env.instance(None);
    let empty = env.target(None, None);
    let (_, merged) = env.merge(&inst, &empty, None).unwrap();
    assert!(merged.changeset.changes.is_empty());
    assert!(env.apply(&merged).unwrap().is_none());
    assert!(!env.hm.join("SOUL.md").exists());
    let mut target = empty.clone();
    target.always = sample_notes();
    env.run(&inst, &target, None).unwrap().unwrap();
    let (_, clear) = env.merge(&inst, &empty, None).unwrap();
    assert!(clear
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::Deletion));
    env.apply(&clear).unwrap();
    assert!(!fs::read_to_string(env.hm.join("SOUL.md"))
        .unwrap()
        .contains("continuo:start"));
}

#[test]
fn yaml_preserves_inline_and_block_comments_on_unmanaged_servers() {
    let before = r#"mcp_servers: # server settings
  # handwritten
  keep:
    enabled: true  # local
  edit:
    # managed comment
    command: "old # in value" # inline

# logging
logging: {}
"#;
    let changed = transforms::structured::apply(
        continuo_core::v2::contract::StructFormat::Yaml,
        Some(before),
        "/mcp_servers/edit",
        Some(&json!({"command":"new"})),
    )
    .unwrap()
    .unwrap();
    assert!(changed.starts_with(before.split("  edit:").next().unwrap()));
    assert!(changed.contains("# managed comment"));
    assert!(changed.contains("# inline"));
    assert!(!changed.contains("# in value"));
    assert!(changed.contains("command: new"));
    assert!(changed.ends_with("\n\n# logging\nlogging: {}\n"));
}

//! A4 acceptance with the bundled manifest, scoped views and fictional, temporary roots.
#![cfg(unix)]

use continuo_core::v2::{
    adapter,
    contract::{
        sha256_hex, Adapter, Code, Column, EffectKind, HostEnv, Instance, LegacyDirs, LocalPaths,
        PathGuard, ReadOnlyView, ScopedView, SkipReason, TxLock,
    },
    git::{control::Git, publish::Staging},
    import::{commit, preview, ImportRequest},
    layout::single,
    library::{materialize, Library},
};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{symlink, MetadataExt},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

const REPO: &str = "7ead5d71-9742-4010-8006-ea8140576283";
const ID: &str = "claude-code-instructions";
const NOTE: &str = "notes/claude-code-instructions.md";

struct Fixture {
    home: TempDir,
    library: Library,
    adapter: Box<dyn Adapter>,
    instance: Instance,
    view: ScopedView,
}

impl Fixture {
    fn new(text: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("selected/desk");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("CLAUDE.md"), text).unwrap();
        fs::write(root.join("ignored.txt"), "unrelated").unwrap();
        let other = home.path().join("unselected");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("CLAUDE.md"), "different").unwrap();
        let host = HostEnv {
            home: home.path().into(),
            roots: vec![root.clone()],
            ..Default::default()
        };
        let adapter = adapter::builtin("claude-code").unwrap();
        let detection = ScopedView::new(&adapter.detect_scope(&host).unwrap()).unwrap();
        let mut instances = adapter.detect(&host, &detection).unwrap();
        assert_eq!(instances.len(), 1);
        let instance = instances.pop().unwrap();
        assert_eq!(instance.home, root);
        let view = ScopedView::new(&adapter.scope(&instance).unwrap().read).unwrap();
        assert!(Code::OutOfScope.is(&view.read(&root.join("ignored.txt")).unwrap_err()));
        assert!(Code::OutOfScope.is(&view.read(&other.join("CLAUDE.md")).unwrap_err()));

        let repo = home.path().join("library");
        materialize(&repo, &Library::init_changeset(REPO, "shared").unwrap()).unwrap();
        let library = Library::open(&repo).unwrap();
        Self {
            home,
            library,
            adapter,
            instance,
            view,
        }
    }

    fn request(&self) -> ImportRequest<'_> {
        ImportRequest {
            library: &self.library,
            adapter: self.adapter.as_ref(),
            instance: &self.instance,
            view: &self.view,
            parent: None,
            home: self.home.path(),
            layout: "daily",
            select: None,
            layouts: None,
        }
    }

    fn file(&self) -> PathBuf {
        self.instance.home.join("CLAUDE.md")
    }
}

// Include directory membership, bytes, mode, inode and change time to catch even
// a rewrite of identical text. The native fixture is flat.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, u32, u64, i64, i64)> {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let meta = path.symlink_metadata().unwrap();
            assert!(meta.is_file());
            let state = (
                fs::read(&path).unwrap(),
                meta.mode(),
                meta.ino(),
                meta.ctime(),
                meta.ctime_nsec(),
            );
            (path, state)
        })
        .collect()
}

#[test]
fn confirmed_bytes_round_trip_through_staging_without_native_writes() {
    let raw = "外部\r\n<!-- continuo:start -->\nmanaged\n<!-- continuo:end -->\nend";
    let markdown = "外部\r\nend";
    let f = Fixture::new(raw);
    let mut request = f.request();
    let home = request.home;
    let paths = LocalPaths::for_home(home);
    let guard = PathGuard::new(home.to_owned(), LegacyDirs::new(home, None)).unwrap();
    let lock = TxLock::acquire(&guard, &paths).unwrap();
    let staging = Staging::new(&paths, Git::default());
    staging.init(&lock).unwrap();
    let first = staging
        .commit(&lock, &Library::init_changeset(REPO, "shared").unwrap())
        .unwrap();
    request.parent = Some(&first);
    let before = snapshot(&f.instance.home);
    let p = preview(&request).unwrap();
    assert_eq!(snapshot(&f.instance.home), before);
    assert_eq!(p, preview(&request).unwrap());
    assert_eq!(p.agent, "claude-code");
    assert_eq!(p.root, f.instance.home);
    assert_eq!(p.parent.as_deref(), Some(first.as_str()));
    assert!(p.effects.is_empty());
    assert_eq!(p.skipped.len(), 1);
    assert_eq!(p.skipped[0].path, f.file());
    assert_eq!(p.items.len(), 1);
    let row = &p.items[0];
    assert_eq!(row.column, Column::Common);
    assert_eq!(row.id, ID);
    assert_eq!(row.source.path, f.file());
    assert_eq!(row.source.sha256, sha256_hex(raw.as_bytes()));
    assert_eq!(row.sha256, sha256_hex(markdown.as_bytes()));
    assert_eq!(row.target, NOTE);
    assert!(!serde_json::to_string(&p).unwrap().contains("外部"));

    let batch = commit(&request, &p.digest).unwrap();
    assert_eq!(snapshot(&f.instance.home), before);
    assert!(f.library.note(ID).unwrap().is_none());
    assert!(f.library.set("shared").unwrap().unwrap().always.is_empty());
    assert!(!f.library.root().join("layouts").exists());
    assert_eq!(staging.head().unwrap(), p.parent);
    assert_eq!(batch.message, "import: claude-code (1 note)");
    assert_eq!(batch.parent, p.parent);
    assert_eq!(
        batch.paths().collect::<Vec<_>>(),
        [NOTE, "sets/shared.toml", "layouts/daily.toml"]
    );
    assert_eq!(p.changes.len(), batch.changes.len());
    for (summary, file) in p.changes.iter().zip(&batch.changes) {
        assert_eq!(summary.path, file.path);
        assert_eq!(
            summary.before,
            file.before.as_ref().map(|e| e.sha256.clone())
        );
        assert_eq!(
            summary.after,
            file.after.as_ref().map(|b| sha256_hex(&b.content))
        );
    }

    let second = staging.commit(&lock, &batch).unwrap();
    let checkout = home.join("checkout");
    staging.checkout(&lock, &checkout, &second).unwrap();
    let stored = Library::open(&checkout).unwrap();
    stored.validate().unwrap();
    assert_eq!(stored.note(ID).unwrap().as_deref(), Some(markdown));
    let target = single::resolve(&stored, "daily", home, &BTreeMap::new()).unwrap();
    assert_eq!(target.home, f.instance.home);
    assert_eq!(target.id, p.agent);
    assert_eq!(target.agent, p.agent);
    assert_eq!(target.always.len(), 1);
    assert_eq!(target.always[0].body, markdown);
    assert_eq!(snapshot(&f.instance.home), before);
}

#[test]
fn changed_bytes_including_managed_or_empty_regions_invalidate_review() {
    for (old, new) in [
        ("old", "new"),
        ("\n", " "),
        ("old", "@path"),
        (
            "old",
            "outside\n<!-- continuo:start -->\nbody\n<!-- continuo:end -->",
        ),
        (
            "same\n<!-- continuo:start -->\na\n<!-- continuo:end -->",
            "same\n<!-- continuo:start -->\nb\n<!-- continuo:end -->",
        ),
    ] {
        let f = Fixture::new(old);
        let request = f.request();
        let p = preview(&request).unwrap();
        fs::write(f.file(), new).unwrap();
        let edited = snapshot(&f.instance.home);
        assert!(Code::PlanChanged.is(&commit(&request, &p.digest).unwrap_err()));
        assert_eq!(snapshot(&f.instance.home), edited);
        assert!(f.library.note(ID).unwrap().is_none());
    }
}

#[test]
fn selection_parent_layout_and_set_are_bound_even_when_notes_are_unchanged() {
    let f = Fixture::new("same");
    let mut request = f.request();
    let p = preview(&request).unwrap();
    let ids = [ID.to_owned()];
    request.select = Some(&ids);
    assert_eq!(preview(&request).unwrap().changes, p.changes);
    assert!(Code::PlanChanged.is(&commit(&request, &p.digest).unwrap_err()));
    request.select = Some(&[]);
    let none = preview(&request).unwrap();
    assert!(none.items.is_empty());
    assert!(commit(&request, &none.digest).unwrap().changes.is_empty());
    request.select = None;
    request.parent = Some("1111111111111111111111111111111111111111");
    assert!(Code::PlanChanged.is(&commit(&request, &p.digest).unwrap_err()));
    request.parent = None;
    request.layout = "other";
    assert!(Code::PlanChanged.is(&commit(&request, &p.digest).unwrap_err()));
    request.layout = "daily";
    fs::write(f.library.root().join("sets/shared.toml"), "# new bytes\n").unwrap();
    assert!(Code::PlanChanged.is(&commit(&request, &p.digest).unwrap_err()));
}

#[test]
fn untracked_neighbours_cannot_suppress_the_first_layout_or_enter_the_batch() {
    let f = Fixture::new("first");
    let request = f.request();
    let p = preview(&request).unwrap();
    let dir = f.library.root().join("layouts");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(".DS_Store"), "unrelated").unwrap();
    fs::write(f.instance.home.join("ignored.txt"), "changed").unwrap();
    let batch = commit(&request, &p.digest).unwrap();
    assert_eq!(
        batch.paths().collect::<Vec<_>>(),
        [NOTE, "sets/shared.toml", "layouts/daily.toml"]
    );
}

#[test]
fn existing_layout_and_order_survive_duplicates_and_conflicting_ids() {
    let f = Fixture::new("extra");
    let root = f.library.root();
    fs::create_dir(root.join("layouts")).unwrap();
    fs::write(
        root.join("layouts/current.toml"),
        "[[targets]]\nid='desk'\nagent='claude-code'\nhome='~/selected/desk'\n",
    )
    .unwrap();
    fs::create_dir(root.join("notes")).unwrap();
    for name in ["zed", "alpha"] {
        fs::write(root.join(format!("notes/{name}.md")), name).unwrap();
    }
    fs::write(root.join("sets/shared.toml"), "always=['zed','alpha']\n").unwrap();
    let request = f.request();
    let p = preview(&request).unwrap();
    let batch = commit(&request, &p.digest).unwrap();
    assert_eq!(
        batch.paths().collect::<Vec<_>>(),
        [NOTE, "sets/shared.toml"]
    );
    materialize(root, &batch).unwrap();
    f.library.validate().unwrap();
    let again = preview(&request).unwrap();
    assert!(again.items.is_empty());
    assert!(commit(&request, &again.digest).unwrap().changes.is_empty());
    fs::write(f.file(), "different").unwrap();
    let conflict = preview(&request).unwrap();
    assert!(matches!(conflict.items[0].column, Column::Attention { .. }));
    assert!(commit(&request, &conflict.digest)
        .unwrap()
        .changes
        .is_empty());
    assert_eq!(f.library.note(ID).unwrap().unwrap(), "extra");
    assert_eq!(
        f.library.set("shared").unwrap().unwrap().always,
        ["zed", "alpha", ID]
    );
}

#[test]
fn all_effects_are_visible_and_blocked_even_inside_managed_text() {
    let f = Fixture::new("@outside\n<!-- continuo:start -->\n!`example`\n<!-- continuo:end -->");
    let request = f.request();
    let p = preview(&request).unwrap();
    assert!(matches!(p.items[0].column, Column::Attention { .. }));
    assert!(p.changes.is_empty());
    assert!(p
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::DynamicCommand));
    assert!(p
        .effects
        .0
        .iter()
        .any(|e| e.kind == EffectKind::ExternalReference));
    assert!(Code::Blocked.is(&commit(&request, &p.digest).unwrap_err()));
}

#[test]
fn credentials_and_cross_root_links_are_skipped_without_disclosure() {
    let fake = format!("sk-{}", "x".repeat(30));
    let f = Fixture::new(&fake);
    let mut request = f.request();
    let p = preview(&request).unwrap();
    assert_eq!(p.skipped[0].reason, SkipReason::NotRead);
    assert!(!serde_json::to_string(&p).unwrap().contains(&fake));
    assert!(commit(&request, &p.digest).unwrap().changes.is_empty());

    fs::remove_file(f.file()).unwrap();
    symlink(f.home.path().join("unselected/CLAUDE.md"), f.file()).unwrap();
    let linked = preview(&request).unwrap();
    assert_eq!(linked.skipped[0].reason, SkipReason::OutOfScope);
    assert!(linked.changes.is_empty());
    assert!(f.file().is_symlink());
    let other = f.home.path().join("unselected");
    request.home = &other;
    assert!(Code::Blocked.is(&preview(&request).unwrap_err()));
}

/// Review item 17: the source's node kind and mode are bound with its bytes. A chmod after the
/// preview changes the digest (`plan_changed`), and an executable source is an effect that
/// keeps the item out of the batch (any effect is refused at commit).
#[test]
fn an_executable_source_is_an_effect_and_a_chmod_invalidates_the_review() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("# Rules\n\nPlain text.\n");
    fs::set_permissions(f.file(), fs::Permissions::from_mode(0o644)).unwrap();
    let plain = preview(&f.request()).unwrap();
    assert!(plain.effects.is_empty());
    fs::set_permissions(f.file(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Code::PlanChanged.is(&commit(&f.request(), &plain.digest).unwrap_err()));
    let executable = preview(&f.request()).unwrap();
    assert_ne!(executable.digest, plain.digest);
    assert_eq!(executable.effects.0[0].kind, EffectKind::ExecutableBit);
    assert!(matches!(
        executable.items[0].column,
        Column::Attention { .. }
    ));
    assert!(Code::Blocked.is(&commit(&f.request(), &executable.digest).unwrap_err()));
}

/// Review item 12: existing layouts come from the reviewed parent tree the host passes in,
/// never from untracked files in the worktree; the selected layout is generated unless the
/// parent already has that one.
#[test]
fn layouts_are_judged_by_the_parent_tree() {
    let f = Fixture::new("# Rules\n\nPlain text.\n");
    let layouts = f.library.root().join("layouts");
    fs::create_dir_all(&layouts).unwrap();
    fs::write(
        layouts.join("spare.toml"),
        "[[targets]]\nid = \"spare\"\nagent = \"claude-code\"\nhome = \"~/spare\"\n",
    )
    .unwrap();
    let paths = |known: &[String]| -> Vec<String> {
        let request = ImportRequest {
            layouts: Some(known),
            ..f.request()
        };
        preview(&request)
            .unwrap()
            .changes
            .into_iter()
            .map(|c| c.path)
            .collect()
    };
    assert!(paths(&[]).contains(&"layouts/daily.toml".to_owned()));
    assert!(paths(&["spare".into()]).contains(&"layouts/daily.toml".to_owned()));
    assert!(!paths(&["daily".into()]).contains(&"layouts/daily.toml".to_owned()));
}

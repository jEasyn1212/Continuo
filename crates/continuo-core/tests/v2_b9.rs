#![cfg(unix)]
use continuo_core::v2::compose;
use continuo_core::{v2, Result};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use v2::{
    contract::{
        sha256_hex, Code, EntryKind, LegacyDirs, LocalPaths, PathGuard, RepoChangeset, RepoEntry,
        ResolvedTarget, SkillInstall, Tier, TxLock,
    },
    git::{control::Git, scan},
    library::{materialize, Library},
    vendor::{self, Checkout, Import, ImportStatus, Warning, PART_BYTES},
    writer::Writer,
};

const REPO: &str = "https://source.invalid/art/paper.git";
const SKILL: &str = "---\nname: paint\ndescription: mix colors\n---\nnotes\n";
const LOCK: &str = "vendor/paint/lock.toml";
const ROOT: &str = "vendor/paint/default";
fn git(repo: &Path, args: &[&str]) -> String {
    String::from_utf8(Git::default().run(repo, args, None).unwrap())
        .unwrap()
        .trim()
        .into()
}
fn put(base: &Path, name: &str, data: impl AsRef<[u8]>) {
    let path = base.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}
fn inventory(root: &Path) -> BTreeMap<String, RepoEntry> {
    let mut paths = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(dir).unwrap() {
            let item = item.unwrap();
            let path = item.path();
            if item.file_type().unwrap().is_dir() {
                dirs.push(path);
            } else {
                assert!(item.file_type().unwrap().is_file());
                paths.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_string(),
                    RepoEntry::of(
                        &fs::read(&path).unwrap(),
                        item.metadata().unwrap().permissions().mode() & 0o111 != 0,
                    ),
                );
            }
        }
    }
    paths
}
struct Sample {
    _temp: TempDir,
    root: PathBuf,
    up: PathBuf,
    guard: PathGuard,
    local: LocalPaths,
    lib: Library,
}
impl Sample {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join("isolated");
        let up = home.join("upstream");
        fs::create_dir(&up).unwrap();
        git(&up, &["init", "-b", "main"]);
        git(&up, &["remote", "add", "origin", REPO]);
        put(&up, "paper/SKILL.md", SKILL);
        git(&up, &["add", "--", "paper/SKILL.md"]);
        git(&up, &["commit", "-m", "base"]);
        materialize(
            &root,
            &Library::init_changeset(&uuid::Uuid::new_v4().to_string(), "common").unwrap(),
        )
        .unwrap();
        let lib = Library::open(&root).unwrap();
        let guard = PathGuard::new(home.clone(), LegacyDirs::new(&home, None)).unwrap();
        let local = LocalPaths::for_home(&home);
        Self {
            _temp: temp,
            root,
            up,
            guard,
            local,
            lib,
        }
    }
    fn checkout(&self) -> Checkout {
        Checkout {
            checkout: self.up.clone(),
            variant: "default".into(),
            repo: REPO.into(),
            branch: None,
            commit: git(&self.up, &["rev-parse", "HEAD"]),
            subdir: "paper".into(),
            license: "UNKNOWN".into(),
            binary_sha256: BTreeMap::new(),
            declared: false,
        }
    }
    fn commit(&self) {
        git(&self.up, &["add", "--", "paper"]);
        git(&self.up, &["commit", "-m", "revision"]);
    }
    fn import(&self, sources: &[Checkout], capacity: u64) -> Result<Import> {
        let approved = inventory(&self.root);
        vendor::prepare_import(
            &self.guard,
            &self.lib.reviewed(&approved)?,
            "base",
            "paint",
            sources,
            capacity,
        )
    }
    fn stage(&self) {
        let Import::Ready { plan, .. } = self.import(&[self.checkout()], u64::MAX).unwrap() else {
            panic!()
        };
        materialize(&self.root, &plan).unwrap();
    }
    fn binding(&self) -> ResolvedTarget {
        ResolvedTarget {
            layout: "mini".into(),
            id: "work".into(),
            agent: "codex".into(),
            home: self.guard.home().join("fake"),
            native_profile: None,
            persona: None,
            install: SkillInstall::Symlink,
            always: vec![],
            on_demand: vec![],
            manual: vec![],
            skills: vec![],
            mcp: vec![],
            extension: Default::default(),
        }
    }
}

#[test]
fn exact_checkout_two_variants_and_local_aliases_are_portable() {
    let f = Sample::new();
    put(&f.up, "paper/bin/run", "hello\r\n");
    chmod(&f.up.join("paper/bin/run"), 0o755);
    symlink("bin", f.up.join("paper/alias")).unwrap();
    symlink("../SKILL.md", f.up.join("paper/bin/manual")).unwrap();
    put(&f.up, "paper/blue/SKILL.md", SKILL);
    f.commit();
    let blue = Checkout {
        variant: "blue".into(),
        subdir: "paper/blue".into(),
        license: "MIT".into(),
        ..f.checkout()
    };
    let Import::Ready { plan, warnings, .. } = f.import(&[f.checkout(), blue], u64::MAX).unwrap()
    else {
        panic!()
    };
    assert_eq!(warnings, [Warning::UnknownLicense { root: ROOT.into() }]);
    assert!(plan.changes.iter().all(|c| !String::from_utf8_lossy(
        &c.after.as_ref().unwrap().content
    )
    .contains(f.guard.home().to_str().unwrap())));
    scan::precommit_with(
        &plan,
        Some(&f.root),
        &scan::Host::with_roots(&[f.guard.home()], None),
        None,
    )
    .unwrap();
    materialize(&f.root, &plan).unwrap();
    f.lib.validate().unwrap();
    assert_eq!(
        fs::read(f.root.join(ROOT).join("alias/run")).unwrap(),
        b"hello\r\n"
    );
    assert_eq!(
        fs::read_to_string(f.root.join(ROOT).join("bin/manual")).unwrap(),
        SKILL
    );
    assert!(f.root.join("vendor/paint/blue/SKILL.md").is_file());
    assert!(inventory(&f.root)["vendor/paint/default/alias/run"].executable);
    chmod(&f.root.join(ROOT).join("bin/run"), 0o644);
    assert!(f.lib.validate().is_err());
}

#[test]
fn source_commit_subdir_license_and_dirty_checkout_fail_closed() {
    let f = Sample::new();
    for bad in [
        Checkout {
            commit: "main".into(),
            ..f.checkout()
        },
        Checkout {
            commit: "1".repeat(40),
            ..f.checkout()
        },
        Checkout {
            repo: "https://other.invalid/changed.git".into(),
            ..f.checkout()
        },
        Checkout {
            subdir: "../outside".into(),
            ..f.checkout()
        },
        Checkout {
            license: "  ".into(),
            ..f.checkout()
        },
        Checkout {
            variant: "../../candidate".into(),
            ..f.checkout()
        },
    ] {
        assert!(f.import(&[bad], u64::MAX).is_err());
    }
    let original = f.checkout();
    put(&f.up, "paper/SKILL.md", format!("{SKILL}modified"));
    assert!(matches!(f.import(&[original],u64::MAX),Err(e) if e.code=="external_change"));
    put(&f.up, "paper/SKILL.md", SKILL);
    chmod(&f.up.join("paper/SKILL.md"), 0o755);
    assert!(f.import(&[f.checkout()], u64::MAX).is_err());
    chmod(&f.up.join("paper/SKILL.md"), 0o644);
    put(&f.up, "paper/untracked", "extra");
    assert!(f.import(&[f.checkout()], u64::MAX).is_err());
    assert!(!f.root.join(LOCK).exists());
}

#[test]
fn missing_lock_missing_directory_extra_files_and_forged_ownership() {
    let f = Sample::new();
    f.stage();
    let original = fs::read_to_string(f.root.join(LOCK)).unwrap();
    for (from, to) in [
        ("id = \"paint\"", "id = \"other\""),
        (ROOT, "vendor/other/default"),
        ("UNKNOWN", " "),
        ("paper\"", "../escape\""),
    ] {
        let changed = original.replace(from, to);
        assert_ne!(original, changed);
        put(&f.root, LOCK, changed);
        assert!(f.lib.validate().is_err());
    }
    put(&f.root, LOCK, format!("{original}\n{original}"));
    assert!(f.lib.validate().is_err());
    put(&f.root, LOCK, &original);
    put(&f.root, "vendor/paint/other/SKILL.md", SKILL);
    assert!(f.lib.validate().is_err());
    fs::remove_dir_all(f.root.join("vendor/paint/other")).unwrap();
    fs::remove_file(f.root.join(LOCK)).unwrap();
    assert!(f.lib.validate().is_err());
    put(&f.root, LOCK, original);
    fs::remove_dir_all(f.root.join(ROOT)).unwrap();
    assert!(f.lib.validate().is_err());
}

#[test]
fn escaping_cyclic_and_nested_git_sources_never_enter_a_snapshot() {
    let f = Sample::new();
    put(&f.up, "outside", "outside");
    symlink("../outside", f.up.join("paper/link")).unwrap();
    f.commit();
    assert!(f.import(&[f.checkout()], u64::MAX).is_err());
    fs::remove_file(f.up.join("paper/link")).unwrap();
    symlink("other", f.up.join("paper/link")).unwrap();
    symlink("link", f.up.join("paper/other")).unwrap();
    f.commit();
    assert!(f.import(&[f.checkout()], u64::MAX).is_err());
    for name in ["link", "other"] {
        fs::remove_file(f.up.join("paper").join(name)).unwrap();
    }
    f.commit();
    for name in [
        ".GiT",
        ".gitignore",
        ".gitattributes",
        ".GitModules",
        ".lfsconfig",
    ] {
        let path = format!("paper/sub/{name}");
        put(&f.up, &path, "not allowed");
        assert!(f.import(&[f.checkout()], u64::MAX).is_err());
        fs::remove_file(f.up.join(&path)).unwrap();
    }
}

#[test]
fn no_secret_or_machine_path_in_error_or_import() {
    let f = Sample::new();
    let token = format!("ghp_{}", "T".repeat(36));
    let checkout = Checkout {
        repo: format!("https://test:{token}@source.invalid/art"),
        ..f.checkout()
    };
    let err = f.import(&[checkout], u64::MAX).err().unwrap();
    assert!(!format!("{err:?}").contains(&token));
    for content in [&token, f.guard.home().to_str().unwrap()] {
        let body = format!("{} {content}", "a".repeat(65525));
        put(&f.up, "paper/ref", &body);
        f.commit();
        let err = f.import(&[f.checkout()], u64::MAX).err().unwrap();
        assert_eq!(err.code, "scan_rejected");
        assert!(!format!("{err:?}").contains(content));
    }
}

#[test]
fn insufficient_space_or_failed_publication_keeps_the_old_snapshot_and_link() {
    let f = Sample::new();
    f.stage();
    let live = f.guard.home().join("old-link");
    symlink(f.root.join(ROOT), &live).unwrap();
    let before = inventory(&f.root);
    put(&f.up, "paper/SKILL.md", format!("{SKILL}new"));
    f.commit();
    let incoming = f.import(&[f.checkout()], 1).unwrap();
    assert_eq!(
        incoming.store(|_| panic!("cannot publish")).unwrap(),
        ImportStatus::Incomplete { id: "paint".into() }
    );
    let incoming = f.import(&[f.checkout()], u64::MAX).unwrap();
    assert_eq!(
        incoming.store(|_| Err(Code::Io.err("disk full"))).unwrap(),
        ImportStatus::Incomplete { id: "paint".into() }
    );
    assert_eq!(before, inventory(&f.root));
    assert_eq!(fs::read_to_string(live.join("SKILL.md")).unwrap(), SKILL);
    assert_eq!(fs::read_link(live).unwrap(), f.root.join(ROOT));
}

#[test]
fn offline_restore_requires_approved_inventory_and_rechecks_hand_edits() {
    let f = Sample::new();
    f.stage();
    fs::remove_dir_all(&f.up).unwrap();
    let inventory = inventory(&f.root);
    let mut view = f.lib.reviewed(&inventory).unwrap();
    let copy = vendor::copy_plan(&view, &f.guard, &f.local, "paint", "default").unwrap();
    assert_eq!(copy.effects.tier(), Tier::Confirm);
    assert!(!copy.source.exists());
    assert!(vendor::bind_copy(&mut view, &f.guard, &f.local, "paint", "default").is_err());
    let lock = TxLock::acquire(&f.guard, &f.local).unwrap();
    Writer::new(&f.local).apply(&lock, &copy.changes).unwrap();
    vendor::bind_copy(&mut view, &f.guard, &f.local, "paint", "default").unwrap();
    assert!(
        vendor::copy_plan(&view, &f.guard, &f.local, "paint", "default")
            .unwrap()
            .changes
            .is_noop()
    );
    put(&copy.source, "SKILL.md", "manual edit");
    assert!(vendor::copy_plan(&view, &f.guard, &f.local, "paint", "default").is_err());
    assert_eq!(
        fs::read_to_string(copy.source.join("SKILL.md")).unwrap(),
        "manual edit"
    );
    put(&f.root, "vendor/paint/default/SKILL.md", "unreviewed");
    assert!(f.lib.reviewed(&inventory).is_err());
}

#[test]
fn fifty_megabytes_plus_one_is_chunked_reassembled_and_forces_copy() {
    let f = Sample::new();
    let big = f.up.join("paper/image.bin");
    fs::File::create(&big)
        .unwrap()
        .set_len(PART_BYTES + 1)
        .unwrap();
    chmod(&big, 0o755);
    f.commit();
    let mut c = f.checkout();
    c.binary_sha256.insert(
        "image.bin".into(),
        sha256_hex(&vec![0; PART_BYTES as usize + 1]),
    );
    let Import::Ready { plan, warnings, .. } = f.import(&[c], u64::MAX).unwrap() else {
        panic!()
    };
    assert!(warnings.contains(&Warning::CopyRequired { root: ROOT.into() }));
    assert!(warnings
        .iter()
        .any(|w| matches!(w, Warning::LargeSnapshot { .. })));
    assert!(plan.paths().all(|p| !p.ends_with("image.bin")));
    for (n, len) in [(1, PART_BYTES), (2, 1)] {
        let blob = plan
            .changes
            .iter()
            .find(|c| c.path.ends_with(&format!(".part-{n:02}")))
            .unwrap()
            .after
            .as_ref()
            .unwrap();
        assert_eq!(blob.content.len() as u64, len);
        assert!(!blob.executable);
    }
    scan::precommit(&plan, Some(&f.root)).unwrap();
    materialize(&f.root, &plan).unwrap();
    drop(plan);
    put(&f.root, "sets/common.toml", "skills=['paint']");
    fs::remove_dir_all(&f.up).unwrap();
    let entries = inventory(&f.root);
    let mut view = f.lib.reviewed(&entries).unwrap();
    assert!(compose::resolve(&view, f.binding(), None, &BTreeMap::new()).is_err());
    let copy = vendor::copy_plan(&view, &f.guard, &f.local, "paint", "default").unwrap();
    let lock = TxLock::acquire(&f.guard, &f.local).unwrap();
    Writer::new(&f.local).apply(&lock, &copy.changes).unwrap();
    drop(copy.changes);
    vendor::bind_copy(&mut view, &f.guard, &f.local, "paint", "default").unwrap();
    let resolved = compose::resolve(&view, f.binding(), None, &BTreeMap::new()).unwrap();
    let skill = &resolved.target.skills[0];
    assert_eq!(skill.source, copy.source);
    assert_eq!(skill.install, SkillInstall::Copy);
    assert_eq!(
        skill
            .files
            .iter()
            .find(|f| f.path == "image.bin")
            .unwrap()
            .len,
        PART_BYTES + 1
    );
    assert_eq!(resolved.sources(EntryKind::Skill, "paint").count(), 1);
    assert_eq!(resolved.origins[0].set, "common");
    assert!(resolved.origins[0].required_by.is_none());
    assert!(resolved.on_demand_paths.is_empty());
    assert_eq!(resolved.budget.resident_chars, 0);
    let info = copy.source.join("image.bin").metadata().unwrap();
    assert_eq!(info.len(), PART_BYTES + 1);
    assert_eq!(info.permissions().mode() & 0o777, 0o700);
    put(&f.root, "vendor/paint/default/image.bin.part-02", [1]);
    assert!(f.lib.validate().is_err());
}

#[test]
fn scan_rejects_unreviewed_wrong_owner_or_corrupt_binary_part_before_tree_validation() {
    use v2::contract::{RepoBlob, RepoFileChange};
    let f = Sample::new();
    let part = sha256_hex(&[0]);
    let full = "f".repeat(64);
    let lock = format!(
        r#"
[[snapshot]]
id = "paint"
variant = "default"
repo = "{REPO}"
commit = "{}"
subdir = "."
root = "{ROOT}"
sha256 = "{full}"
license = "MIT"
[snapshot.binary_sha256]
"image.bin" = "{full}"
[[snapshot.chunks]]
path = "image.bin"
size = 50000001
executable = false
sha256 = "{full}"
parts = [
  {{path="image.bin.part-01", size=50000000, sha256="{full}"}},
  {{path="image.bin.part-02", size=1, sha256="{part}"}},
]
"#,
        "c".repeat(40)
    );
    for bad in [
        lock.replace(&format!("\"image.bin\" = \"{full}\""), ""),
        lock.replace("id = \"paint\"", "id = \"foreign\""),
        lock.replace(ROOT, "vendor/paint/other"),
        lock.replace(&part, &"e".repeat(64)),
        lock.replace("image.bin.part-01", "image.bin.part-02"),
    ] {
        let plan = RepoChangeset {
            message: "import".into(),
            parent: None,
            changes: vec![
                RepoFileChange {
                    path: LOCK.into(),
                    before: None,
                    after: Some(RepoBlob::text(bad)),
                },
                RepoFileChange {
                    path: format!("{ROOT}/image.bin.part-02"),
                    before: None,
                    after: Some(RepoBlob {
                        content: vec![0],
                        executable: false,
                    }),
                },
            ],
        };
        let error = scan::precommit(&plan, Some(&f.root)).unwrap_err();
        assert_eq!(error.code, "scan_rejected");
        assert!(error
            .details
            .unwrap()
            .to_string()
            .contains("unreviewed_binary"));
    }
}

#[test]
fn exactly_fifty_decimal_mb_remains_whole_and_binary_approval_is_bound_to_the_bytes() {
    let f = Sample::new();
    let big = f.up.join("paper/plain.bin");
    fs::File::create(&big).unwrap().set_len(PART_BYTES).unwrap();
    f.commit();
    let mut c = f.checkout();
    c.binary_sha256.insert(
        "plain.bin".into(),
        sha256_hex(&vec![0; PART_BYTES as usize]),
    );
    let Import::Ready { plan, warnings, .. } = f.import(&[c], u64::MAX).unwrap() else {
        panic!()
    };
    assert!(plan.paths().any(|p| p.ends_with("/plain.bin")));
    assert!(plan.paths().all(|p| !p.contains(".part-")));
    assert!(!warnings
        .iter()
        .any(|w| matches!(w, Warning::CopyRequired { .. })));
    put(&f.up, "paper/plain.bin", [0, 1, 2]);
    f.commit();
    let mut wrong = f.checkout();
    wrong
        .binary_sha256
        .insert("plain.bin".into(), "a".repeat(64));
    assert!(f.import(&[wrong], u64::MAX).is_err());
    assert!(f.import(&[f.checkout()], u64::MAX).is_err());
}

#[test]
fn root_checkout_and_read_only_snapshot_reach_a_temporary_bare_repository() {
    let f = Sample::new();
    put(&f.up, "SKILL.md", SKILL);
    git(&f.up, &["add", "--", "SKILL.md"]);
    git(&f.up, &["commit", "-m", "root"]);
    let source = Checkout {
        subdir: ".".into(),
        ..f.checkout()
    };
    let Import::Ready { plan, .. } = f.import(&[source], u64::MAX).unwrap() else {
        panic!()
    };
    scan::precommit(&plan, Some(&f.root)).unwrap();
    materialize(&f.root, &plan).unwrap();
    let bare = f.guard.home().join("remote.git");
    git(&f.root, &["init", "-b", "main"]);
    git(
        &f.root,
        &["init", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    git(
        &f.root,
        &[
            "add",
            "--",
            "continuo.toml",
            "sets/common.toml",
            ".gitattributes",
            LOCK,
            "vendor/paint/default/SKILL.md",
            "vendor/paint/default/paper/SKILL.md",
        ],
    );
    git(&f.root, &["commit", "-m", "approved"]);
    let head = git(&f.root, &["rev-parse", "HEAD"]);
    scan::outgoing(&Git::default(), &f.root, None, &head).unwrap();
    git(&f.root, &["push", bare.to_str().unwrap(), "main"]);
    assert_eq!(git(&bare, &["rev-parse", "main"]), head);
    assert_eq!(
        git(&bare, &["show", "main:vendor/paint/default/SKILL.md"]),
        SKILL.trim()
    );
}

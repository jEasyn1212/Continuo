//! A3 contract tests. Each fixture owns an isolated HOME and state lock. Native files are
//! created with umask 022, so a plain `NodeState::file` (0644) describes them exactly.
#![cfg(unix)]

use continuo_core::v2::{
    adapter::transforms::changeset,
    contract::{
        node_sha256, sha256_hex, Changeset, FileChange, FileOp, Fragment, LegacyDirs, LocalPaths,
        NodeState, Ownership, PathGuard, PathScope, Plan, Receipt, Recovery, ScopedView, TxLock,
    },
    writer::Writer,
};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    os::unix::{
        fs::{symlink, MetadataExt, PermissionsExt},
        net::UnixListener,
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
use uuid::Uuid;

mod writer_keeping;
mod writer_links;
mod writer_races;
mod writer_retain;
mod writer_swap;

struct Home {
    _home: TempDir,
    root: PathBuf,
    paths: LocalPaths,
    guard: PathGuard,
    writer: Writer,
    lock: TxLock,
}

fn guard(home: &Path) -> PathGuard {
    PathGuard::new(home.to_path_buf(), LegacyDirs::new(home, None)).unwrap()
}

impl Home {
    fn new() -> Self {
        // SAFETY: umask only sets the process file-creation mask.
        unsafe { libc::umask(0o022) };
        let home = tempfile::tempdir().unwrap();
        let paths = LocalPaths::for_home(home.path());
        let root = home.path().join("fake-agent");
        fs::create_dir(&root).unwrap();
        let writer = Writer::new(&paths);
        let guard = guard(home.path());
        let lock = TxLock::acquire(&guard, &paths).unwrap();
        Self {
            _home: home,
            paths,
            root,
            guard,
            writer,
            lock,
        }
    }

    /// Stored receipt of an apply that must write or record something.
    fn apply(&self, changes: &Changeset) -> Receipt {
        self.writer.apply(&self.lock, changes).unwrap().unwrap()
    }

    /// Reviewed rollback: the read-only plan, then the same apply path.
    fn rollback(&self, id: &str) -> continuo_core::Result<Receipt> {
        let plan = self.writer.rollback_plan(id)?;
        Ok(self.writer.apply(&self.lock, &plan)?.unwrap())
    }

    fn batch(&self, count: usize) -> Changeset {
        let mut changes = Vec::new();
        for n in 0..count {
            let path = self.root.join(format!("note-{n}"));
            fs::write(&path, b"old").unwrap();
            changes.push(change(path, file("old"), file("new")));
        }
        Changeset {
            changes,
            reverts: None,
            links: Vec::new(),
        }
    }

    /// What an unfinished transaction has left on disk.
    fn remains(&self) -> Vec<PathBuf> {
        let halfway = self.writer.unfinished(&self.guard).unwrap();
        halfway.map(|h| h.remains()).unwrap_or_default()
    }

    fn journal(&self) -> PathBuf {
        self.writer.dir().join("journal.json")
    }
}

fn file(text: &str) -> Option<NodeState> {
    Some(NodeState::file(text))
}

fn change(path: PathBuf, before: Option<NodeState>, after: Option<NodeState>) -> FileChange {
    FileChange {
        path,
        fragments: vec![Fragment {
            locator: Some("block".into()),
            sources: vec![],
            readers: vec!["one".into(), "two".into()],
            sha256: node_sha256(&after),
            mode: None,
        }],
        before,
        after,
    }
}

fn batch_of(changes: Vec<FileChange>) -> Changeset {
    Changeset {
        changes,
        reverts: None,
        links: Vec::new(),
    }
}

// A byte-only snapshot would miss a rewrite of the same content.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (u64, i64, Vec<u8>)> {
    let mut result = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::symlink_metadata(&path).unwrap();
        let bytes = if meta.is_file() {
            fs::read(&path).unwrap()
        } else {
            Vec::new()
        };
        result.insert(path, (meta.ino(), meta.mtime_nsec(), bytes));
    }
    result
}

thread_local! {
    static FAIL: Cell<(&'static str, &'static str, usize)> = const { Cell::new(("", "", 0)) };
}

fn interrupt(h: &Home, stage: &'static str, point: &'static str, hit: usize) -> Writer {
    FAIL.set((stage, point, hit));
    h.writer.clone().with_fault(|s, p| {
        let (stage, point, hit) = FAIL.get();
        if s == stage && p == point && hit > 0 {
            FAIL.set((stage, point, hit - 1));
            return hit == 1;
        }
        false
    })
}

#[test]
fn lock_and_read_only_operations_do_not_initialize_writer_state() {
    let h = Home::new();
    assert_eq!(
        TxLock::acquire(&h.guard, &h.paths).unwrap_err().code,
        "busy"
    );
    assert!(h.writer.receipt("../journal").unwrap().is_none());
    assert!(h.writer.receipts().unwrap().is_empty());
    assert!(h.writer.ownership().unwrap().is_empty());
    assert_eq!(h.writer.recover(&h.lock).unwrap().action, Recovery::None);
    assert_eq!(
        h.writer.rollback_plan("missing").unwrap_err().code,
        "not_found"
    );
    // Neither bytes nor ownership change: no receipt, no state, no directories.
    let missing = h.root.join("not/created");
    let changes = batch_of(vec![FileChange {
        path: missing,
        before: None,
        after: None,
        fragments: vec![],
    }]);
    assert!(h.writer.apply(&h.lock, &changes).unwrap().is_none());
    assert!(!h.writer.dir().exists());
    assert!(!h.root.join("not").exists());
    // A lock taken for other local paths is refused before anything else.
    let other = tempfile::tempdir().unwrap();
    let foreign =
        TxLock::acquire(&guard(other.path()), &LocalPaths::for_home(other.path())).unwrap();
    assert_eq!(
        h.writer.apply(&foreign, &changes).unwrap_err().code,
        "internal_error"
    );
    assert_eq!(
        h.writer.recover(&foreign).unwrap_err().code,
        "internal_error"
    );
}

#[test]
fn rematerialized_plan_has_zero_native_and_state_writes() {
    let h = Home::new();
    let path = h.root.join("rules.md");
    fs::write(&path, b"original\r\n").unwrap();
    let plan = Plan {
        target: "sample".into(),
        agent: "fake".into(),
        ops: vec![FileOp::WholeFile {
            path: path.clone(),
            content: b"new\0\xff".to_vec(),
            executable: true,
            private: false,
        }
        .into()],
        effects: Default::default(),
        degradations: vec![],
        budget: Default::default(),
        manual_steps: vec![],
    };
    let scope = [PathScope::new(&h.root).tree("")];
    let view = ScopedView::new(&scope).unwrap();
    let first = changeset(&plan, &scope, &view).unwrap();
    let r = h.apply(&first);
    assert_eq!(r.changeset, first.digest().unwrap());
    assert_eq!(r.writes, 1);
    assert_eq!(Uuid::parse_str(&r.id).unwrap().get_version_num(), 4);
    assert_eq!(r.entries[0].fragments[0].readers, ["sample"]);
    assert!(r.entries[0].baseline.is_some());
    assert_eq!(
        r.entries[0].before,
        Some(NodeState::file("original\r\n").sha256())
    );
    assert_eq!(
        r.entries[0].after,
        first.changes[0].after.as_ref().map(NodeState::sha256)
    );
    assert_eq!(fs::read(&path).unwrap(), b"new\0\xff");
    // The existing 0644 file keeps its bits and gains execute where readable.
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o755);
    let owned: Ownership = [(path.clone(), first.changes[0].fragments.clone())].into();
    assert_eq!(h.writer.ownership().unwrap(), owned);
    assert_eq!(fs::metadata(h.writer.dir()).unwrap().mode() & 0o777, 0o700);
    for entry in fs::read_dir(h.writer.dir()).unwrap() {
        assert_eq!(entry.unwrap().metadata().unwrap().mode() & 0o777, 0o600);
    }
    let state = snapshot(h.writer.dir());
    let native = snapshot(&h.root);
    let second = changeset(&plan, &scope, &view).unwrap();
    assert!(second.is_noop());
    // Same bytes and same ownership: nothing is written or recorded, and no receipt exists.
    assert!(h.writer.apply(&h.lock, &second).unwrap().is_none());
    // Replaying a stale before is different from rematerializing the plan.
    assert_eq!(
        h.writer.apply(&h.lock, &first).unwrap_err().code,
        "external_change"
    );
    assert_eq!(state, snapshot(h.writer.dir()));
    assert_eq!(native, snapshot(&h.root));
    // Rollback is planned read-only first; nothing changes until it is applied.
    let plan_back = h.writer.rollback_plan(&r.id).unwrap();
    assert_eq!(plan_back.reverts.as_ref(), Some(&r.id));
    assert_eq!(
        plan_back.changes[0].after,
        Some(NodeState::file("original\r\n"))
    );
    assert!(plan_back.changes[0].fragments.is_empty());
    assert_eq!(state, snapshot(h.writer.dir()));
    let undo = h.apply(&plan_back);
    assert_eq!(undo.reverts.as_ref(), Some(&r.id));
    assert_eq!(fs::read(&path).unwrap(), b"original\r\n");
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o644);
    assert_eq!(h.writer.ownership().unwrap()[&path], []);
    let redo = h.rollback(&undo.id).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new\0\xff");
    assert_eq!(h.writer.ownership().unwrap(), owned);
    assert_eq!(h.writer.receipts().unwrap(), [r, undo, redo]);
}

#[test]
fn external_change_anywhere_prevents_the_entire_apply_and_rollback() {
    let h = Home::new();
    let mut changes = h.batch(3);
    let last = changes.changes[2].path.clone();
    changes.changes[2].after = file("old");
    fs::write(&last, b"hand edit").unwrap();
    let before = snapshot(&h.root);
    assert_eq!(
        h.writer.apply(&h.lock, &changes).unwrap_err().code,
        "external_change"
    );
    assert_eq!(before, snapshot(&h.root));
    assert!(!h.writer.dir().exists());
    fs::write(&last, b"old").unwrap();
    let r = h.apply(&changes);
    assert_eq!(r.writes, 2);
    assert_eq!(r.entries[0].fragments[0].locator.as_deref(), Some("block"));
    assert_eq!(r.entries[0].fragments[0].readers, ["one", "two"]);
    assert!(!r.entries[2].written);
    fs::write(&last, b"unmanaged").unwrap();
    let first = &changes.changes[0].path;
    // A mode change alone is an external change.
    fs::set_permissions(first, fs::Permissions::from_mode(0o600)).unwrap();
    let before = snapshot(&h.root);
    let state = snapshot(h.writer.dir());
    assert_eq!(h.rollback(&r.id).unwrap_err().code, "external_change");
    assert_eq!(before, snapshot(&h.root));
    assert_eq!(state, snapshot(h.writer.dir()));
    fs::set_permissions(first, fs::Permissions::from_mode(0o644)).unwrap();
    // The unwritten entry only gives its ownership back; its hand-edited bytes stay.
    let undo = h.rollback(&r.id).unwrap();
    assert_eq!(undo.entries.len(), 3);
    assert_eq!(undo.writes, 2);
    assert_eq!(fs::read(&last).unwrap(), b"unmanaged");
    assert!(h.writer.ownership().unwrap().values().all(Vec::is_empty));
}

#[test]
fn files_links_and_owned_directories_round_trip_without_following_links() {
    let h = Home::new();
    let dir = h.root.join("package");
    let path = dir.join("README");
    let target = h.root.join("outside");
    fs::write(&target, b"untouched").unwrap();
    let link = h.root.join("current");
    symlink(&target, &link).unwrap();
    let old = h.root.join("delete-me");
    fs::write(&old, b"saved").unwrap();
    let batch = Changeset {
        reverts: None,
        changes: vec![
            change(path.clone(), None, file("package")),
            change(dir.clone(), None, Some(NodeState::Dir)),
            change(
                link.clone(),
                Some(NodeState::Symlink {
                    target: target.clone(),
                }),
                Some(NodeState::Symlink {
                    target: "package".into(),
                }),
            ),
            change(old.clone(), file("saved"), None),
        ],
        links: Vec::new(),
    };
    let r = h.apply(&batch);
    assert_eq!(r.writes, 4);
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("package"));
    assert_eq!(fs::read(&path).unwrap(), b"package");
    assert!(!old.exists());
    fs::write(dir.join("unowned"), b"keep").unwrap();
    assert_eq!(h.rollback(&r.id).unwrap_err().code, "external_change");
    assert!(!old.exists());
    assert!(!h.journal().exists());
    fs::remove_file(dir.join("unowned")).unwrap();
    h.rollback(&r.id).unwrap();
    assert!(!dir.exists());
    assert_eq!(fs::read_link(&link).unwrap(), target);
    assert_eq!(fs::read(&target).unwrap(), b"untouched");
    assert_eq!(fs::read(&old).unwrap(), b"saved");
}

#[test]
fn rejects_linked_parents_hard_links_special_files_and_state_overlap_before_any_write() {
    let h = Home::new();
    let ordinary = h.batch(1);
    let source = &ordinary.changes[0].path;
    let alias = h.root.join("alias");
    symlink(&h.root, &alias).unwrap();
    // macOS sockaddr_un is shorter than many temporary HOME paths.
    let sockets = tempfile::tempdir_in("/tmp").unwrap();
    let socket = sockets.path().canonicalize().unwrap().join("socket");
    let _server = UnixListener::bind(&socket).unwrap();
    let hard = h.root.join("hard");
    let original = h.root.join("original");
    fs::write(&original, b"old").unwrap();
    fs::hard_link(original, &hard).unwrap();
    for path in [
        alias.join("new"),
        hard,
        socket,
        h.root.join("../escape"),
        "relative".into(),
        h.journal(),
        h.paths.lock_file(),
    ] {
        let mut batch = ordinary.clone();
        batch.changes.push(change(path, None, file("bad")));
        assert_eq!(
            h.writer.apply(&h.lock, &batch).unwrap_err().code,
            "out_of_scope"
        );
        assert!(!h.writer.dir().exists());
        assert_eq!(fs::read(source).unwrap(), b"old");
    }
    symlink(&h.root, h.writer.dir()).unwrap();
    assert_eq!(
        h.writer.apply(&h.lock, &ordinary).unwrap_err().code,
        "out_of_scope"
    );
    assert!(!h.journal().exists());
}

#[test]
fn damaged_backup_or_journal_cannot_be_used_as_native_content() {
    let h = Home::new();
    let batch = h.batch(2);
    let r = h.apply(&batch);
    let backup = h.writer.dir().join(r.entries[0].backup.as_ref().unwrap());
    fs::write(backup, b"bad backup").unwrap();
    let state = snapshot(h.writer.dir());
    let before = snapshot(&h.root);
    assert_eq!(h.writer.rollback_plan(&r.id).unwrap_err().code, "io_error");
    assert_eq!(state, snapshot(h.writer.dir()));
    assert_eq!(before, snapshot(&h.root));
    fs::write(h.journal(), b"bad journal").unwrap();
    let e = h.writer.recover(&h.lock).unwrap_err();
    assert_eq!(e.code, "io_error");
    assert!(!e.message.contains("bad journal"));
    assert_eq!(fs::read(h.journal()).unwrap(), b"bad journal");
    assert_eq!(before, snapshot(&h.root));
}

const WRITE_STEPS: [&str; 8] = [
    "temp", "write", "flush", "chmod", "fsync", "rename", "dirsync", "readback",
];

#[test]
fn fault_at_every_publication_boundary_recovers_exactly_once() {
    let mut cases = vec![
        ("apply", "locked", 1),
        ("apply", "verified", 1),
        ("apply", "readback", 1),
    ];
    for phase in ["backup", "journal", "node", "baseline", "receipt"] {
        for step in WRITE_STEPS {
            cases.push((phase, step, 1));
            if phase == "node" || phase == "backup" {
                cases.push((phase, step, 2));
            }
        }
    }
    for step in ["remove", "dirsync", "readback"] {
        cases.push(("clear", step, 1));
    }

    for (phase, step, hit) in cases {
        let h = Home::new();
        let batch = h.batch(2);
        let err = interrupt(&h, phase, step, hit)
            .apply(&h.lock, &batch)
            .unwrap_err();
        let case = format!("{phase}.{step} #{hit}");
        assert_eq!(err.code, "io_error", "{case}");
        assert_eq!(FAIL.get().2, 0, "{case}");
        let published = matches!(step, "rename" | "dirsync" | "readback");
        let complete = phase == "node" && hit == 2 && published
            || phase == "apply" && step == "readback"
            || matches!(phase, "baseline" | "receipt" | "clear");
        let pending = phase == "journal" && published
            || matches!(phase, "node" | "baseline" | "receipt")
            || (phase == "apply" && step == "readback");
        assert_eq!(h.journal().exists(), pending, "{case}");
        if pending {
            assert_eq!(
                h.writer.apply(&h.lock, &batch).unwrap_err().code,
                "journal_pending"
            );
            assert_eq!(
                h.writer.rollback_plan("unknown").unwrap_err().code,
                "journal_pending"
            );
        }
        let restart = Writer::new(&h.paths);
        let report = restart.recover(&h.lock).unwrap();
        if !pending {
            assert_eq!(report.action, Recovery::None, "{case}");
        } else if complete {
            assert_eq!(
                report.action,
                Recovery::Completed {
                    receipt: report.journal.unwrap()
                },
                "{case}"
            );
        } else {
            assert_eq!(report.action, Recovery::RolledBack, "{case}");
        }
        assert_eq!(
            restart.receipts().unwrap().len(),
            usize::from(complete),
            "{case}"
        );
        assert!(!h.journal().exists());
        assert_eq!(restart.recover(&h.lock).unwrap().action, Recovery::None);
        for c in &batch.changes {
            assert_eq!(
                fs::read(&c.path).unwrap(),
                if complete { b"new" } else { b"old" },
                "{case}"
            );
        }
        assert_eq!(fs::read_dir(&h.root).unwrap().count(), 2);
    }
}

#[test]
fn recovery_and_rollback_are_themselves_restartable() {
    for step in WRITE_STEPS {
        let h = Home::new();
        let batch = h.batch(3);
        let r = h.apply(&batch);
        let back = h.writer.rollback_plan(&r.id).unwrap();
        interrupt(&h, "node", "rename", 2)
            .apply(&h.lock, &back)
            .unwrap_err();
        interrupt(&h, "undo", step, 1).recover(&h.lock).unwrap_err();
        assert!(h.journal().exists());
        assert_eq!(
            h.writer.recover(&h.lock).unwrap().action,
            Recovery::RolledBack
        );
        assert_eq!(h.writer.receipts().unwrap(), [r.clone()]);
        for c in &batch.changes {
            assert_eq!(fs::read(&c.path).unwrap(), b"new");
        }
        interrupt(&h, "receipt", step, 1)
            .apply(&h.lock, &h.writer.rollback_plan(&r.id).unwrap())
            .unwrap_err();
        let report = h.writer.recover(&h.lock).unwrap();
        assert!(matches!(report.action, Recovery::Completed { .. }));
        let undo = h.writer.receipt(&report.journal.unwrap()).unwrap().unwrap();
        assert_eq!(undo.reverts, Some(r.id));
        assert_eq!(h.writer.receipts().unwrap().len(), 2);
        for c in &batch.changes {
            assert_eq!(fs::read(&c.path).unwrap(), b"old");
        }
    }
}

#[test]
fn third_bytes_in_a_written_node_block_all_compensation() {
    let h = Home::new();
    let mut batch = h.batch(4);
    batch.changes[3].after = file("old");
    interrupt(&h, "node", "dirsync", 2)
        .apply(&h.lock, &batch)
        .unwrap_err();
    let second = batch.changes[1].path.clone();
    let unchanged = batch.changes[3].path.clone();
    fs::write(&second, b"third").unwrap();
    fs::write(&unchanged, b"manual").unwrap();
    let state = snapshot(h.writer.dir());
    let native = snapshot(&h.root);
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(
        report.action,
        Recovery::Blocked {
            paths: vec![second.clone()]
        }
    );
    assert_eq!(state, snapshot(h.writer.dir()));
    assert_eq!(native, snapshot(&h.root));
    assert_eq!(fs::read(&batch.changes[0].path).unwrap(), b"new");
    fs::write(&second, b"old").unwrap();
    // The other one was never to be written: it is not in the way.
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(report.kept, [unchanged.clone()]);
    assert_eq!(fs::read(&unchanged).unwrap(), b"manual");
    assert_eq!(fs::read(&batch.changes[0].path).unwrap(), b"old");
    assert!(h.writer.receipts().unwrap().is_empty());
}

#[test]
fn interrupted_directory_link_and_removal_are_compensated() {
    for step in ["mkdir", "link", "rename", "remove"] {
        let h = Home::new();
        let dir = h.root.join("package");
        let link = dir.join("link");
        let old = h.root.join("gone");
        fs::write(&old, b"old").unwrap();
        let mut batch = h.batch(1);
        batch.changes.splice(
            0..0,
            [
                change(dir.clone(), None, Some(NodeState::Dir)),
                change(
                    link.clone(),
                    None,
                    Some(NodeState::Symlink {
                        target: "missing".into(),
                    }),
                ),
                change(old.clone(), file("old"), None),
            ],
        );
        interrupt(&h, "node", step, 1)
            .apply(&h.lock, &batch)
            .unwrap_err();
        assert_eq!(
            h.writer.recover(&h.lock).unwrap().action,
            Recovery::RolledBack
        );
        assert!(!dir.exists());
        assert_eq!(fs::read(&old).unwrap(), b"old");
    }
}

#[test]
fn recovery_freezes_if_parent_was_replaced_or_owned_directory_gained_a_foreign_child() {
    let h = Home::new();
    let mut batch = h.batch(1);
    let dir = h.root.join("package");
    batch.changes.splice(
        0..0,
        [
            change(dir.clone(), None, Some(NodeState::Dir)),
            change(dir.join("owned"), None, file("managed")),
        ],
    );
    interrupt(&h, "node", "rename", 1)
        .apply(&h.lock, &batch)
        .unwrap_err();
    fs::write(dir.join("extra"), b"foreign").unwrap();
    let native = snapshot(&dir);
    assert_eq!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::Blocked {
            paths: vec![dir.clone()]
        }
    );
    assert_eq!(native, snapshot(&dir));
    let moved = h.root.join("moved");
    fs::rename(&dir, &moved).unwrap();
    symlink(&moved, &dir).unwrap();
    assert!(matches!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::Blocked { .. }
    ));
    assert_eq!(fs::read(moved.join("owned")).unwrap(), b"managed");
    assert!(h.journal().exists());
}

#[test]
fn process_exit_after_staging_leaves_a_recoverable_journal_and_releases_the_lock() {
    const CHILD: &str = "CONTINUO_A3_TEST_CHILD_ROOT";
    if let Some(path) = std::env::var_os(CHILD) {
        let home = PathBuf::from(path);
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard(&home), &paths).unwrap();
        let writer = Writer::new(&paths).with_fault(|phase, step| {
            if (phase, step) == ("node", "fsync") {
                std::process::exit(42);
            }
            false
        });
        let batch = batch_of(vec![change(home.join("sample"), file("old"), file("new"))]);
        writer.apply(&lock, &batch).unwrap();
        panic!("expected process interruption");
    }

    // SAFETY: umask only sets the process file-creation mask.
    unsafe { libc::umask(0o022) };
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join("sample"), b"old").unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("process_exit_after_staging_leaves_a_recoverable_journal_and_releases_the_lock")
        .env("HOME", home.path())
        .env(CHILD, home.path())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(42));
    let paths = LocalPaths::for_home(home.path());
    let lock = TxLock::acquire(&guard(home.path()), &paths).unwrap();
    let writer = Writer::new(&paths);
    assert_eq!(writer.recover(&lock).unwrap().action, Recovery::RolledBack);
    assert_eq!(fs::read(home.path().join("sample")).unwrap(), b"old");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);
}

#[test]
fn recheck_after_temp_fsync_preserves_a_late_hand_edit() {
    thread_local! {
        static EDIT: Cell<Option<PathBuf>> = const { Cell::new(None) };
    }
    let h = Home::new();
    let batch = h.batch(1);
    let path = batch.changes[0].path.clone();
    EDIT.set(Some(path.clone()));
    let racing = h.writer.clone().with_fault(|phase, step| {
        if (phase, step) == ("node", "fsync") {
            fs::write(EDIT.take().unwrap(), b"late edit").unwrap();
        }
        false
    });
    assert_eq!(
        racing.apply(&h.lock, &batch).unwrap_err().code,
        "external_change"
    );
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(report.kept, [path.clone()]);
    assert_eq!(fs::read(path).unwrap(), b"late edit");
    assert!(!h.journal().exists());
    assert!(h.writer.receipts().unwrap().is_empty());
    assert_eq!(fs::read_dir(&h.root).unwrap().count(), 1, "no staged file");
}

#[test]
fn recovery_compares_raw_link_bytes_even_if_paths_look_equal() {
    let h = Home::new();
    let mut batch = h.batch(1);
    let link = h.root.join("link");
    batch.changes.insert(
        0,
        change(
            link.clone(),
            None,
            Some(NodeState::Symlink {
                target: "a/b".into(),
            }),
        ),
    );
    interrupt(&h, "node", "rename", 1)
        .apply(&h.lock, &batch)
        .unwrap_err();
    fs::remove_file(&link).unwrap();
    symlink("a//b", &link).unwrap();
    assert_eq!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::Blocked {
            paths: vec![link.clone()]
        }
    );
    assert_eq!(fs::read_link(link).unwrap().as_os_str(), "a//b");
}

#[test]
fn recovered_receipt_has_a_verified_backup_and_private_permissions() {
    let h = Home::new();
    fs::create_dir(h.writer.dir()).unwrap();
    fs::set_permissions(h.writer.dir(), fs::Permissions::from_mode(0o755)).unwrap();
    let batch = h.batch(1);
    interrupt(&h, "receipt", "fsync", 1)
        .apply(&h.lock, &batch)
        .unwrap_err();
    let journal = fs::read(h.journal()).unwrap();
    assert_eq!(fs::metadata(h.writer.dir()).unwrap().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(h.journal()).unwrap().mode() & 0o777, 0o600);
    let parsed: serde_json::Value = serde_json::from_slice(&journal).unwrap();
    assert_eq!(
        parsed["data"]["changes"],
        serde_json::to_value(&batch).unwrap()
    );
    let backup = h.writer.dir().join(
        parsed["data"]["receipt"]["entries"][0]["backup"]
            .as_str()
            .unwrap(),
    );
    fs::remove_file(&backup).unwrap();
    let report = h.writer.recover(&h.lock).unwrap();
    assert!(matches!(report.action, Recovery::Completed { .. }));
    assert!(backup.is_file());
    h.rollback(&report.journal.unwrap()).unwrap();
    assert_eq!(fs::read(&batch.changes[0].path).unwrap(), b"old");
}

#[test]
fn completed_receipt_is_not_duplicated_or_left_active_after_compensation() {
    let h = Home::new();
    let batch = h.batch(2);
    interrupt(&h, "receipt", "readback", 1)
        .apply(&h.lock, &batch)
        .unwrap_err();
    assert_eq!(h.writer.receipts().unwrap().len(), 1);
    fs::write(&batch.changes[0].path, b"old").unwrap();
    let restart = interrupt(&h, "recover", "verified", 1);
    restart.recover(&h.lock).unwrap_err();
    assert_eq!(fs::read(&batch.changes[1].path).unwrap(), b"new");
    interrupt(&h, "withdraw", "remove", 1)
        .recover(&h.lock)
        .unwrap_err();
    assert!(h.journal().exists());
    assert_eq!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::RolledBack
    );
    assert!(h.writer.receipts().unwrap().is_empty());
    assert_eq!(fs::read(&batch.changes[1].path).unwrap(), b"old");
}

#[test]
fn ownership_only_changes_record_a_receipt_without_touching_native_files() {
    let h = Home::new();
    let path = h.root.join("CLAUDE.md");
    fs::write(&path, b"same").unwrap();
    let mut batch = batch_of(vec![change(path.clone(), file("same"), file("same"))]);
    let native = snapshot(&h.root);
    // Bytes equal, ownership new: a receipt with zero writes and a baseline.
    let r = h.apply(&batch);
    assert_eq!(r.writes, 0);
    assert!(!r.entries[0].written && r.entries[0].backup.is_none());
    let baseline = r.entries[0].baseline.clone().unwrap();
    assert!(h.writer.dir().join(baseline).is_file());
    assert_eq!(native, snapshot(&h.root));
    assert_eq!(
        h.writer.ownership().unwrap()[&path],
        batch.changes[0].fragments
    );
    // Same ownership again: nothing at all.
    let state = snapshot(h.writer.dir());
    assert!(h.writer.apply(&h.lock, &batch).unwrap().is_none());
    assert_eq!(state, snapshot(h.writer.dir()));
    // A reader added: ownership-only receipt again; rolling it back restores the old readers.
    batch.changes[0].fragments[0].readers.push("three".into());
    let wider = h.apply(&batch);
    assert_eq!(wider.writes, 0);
    let undo = h.rollback(&wider.id).unwrap();
    assert_eq!(undo.writes, 0);
    assert_eq!(h.writer.ownership().unwrap()[&path], r.entries[0].fragments);
    assert_eq!(native, snapshot(&h.root));
}

#[test]
fn modes_are_written_exactly_and_special_bits_are_refused() {
    let h = Home::new();
    let token = h.root.join("token.env");
    let script = h.root.join("run.sh");
    let batch = batch_of(vec![
        change(token.clone(), None, Some(NodeState::file_mode("t", 0o600))),
        change(
            script.clone(),
            None,
            Some(NodeState::file_mode("#!/bin/sh\n", 0o750)),
        ),
    ]);
    h.apply(&batch);
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o7777;
    assert_eq!(mode(&token), 0o600);
    assert_eq!(mode(&script), 0o750);
    let setuid = batch_of(vec![change(
        h.root.join("suid"),
        None,
        Some(NodeState::file_mode("x", 0o4755)),
    )]);
    let refused = |batch: &Changeset| {
        let e = h.writer.apply(&h.lock, batch).unwrap_err();
        assert_eq!(e.code, "blocked", "{e}");
        let details = e.details.unwrap();
        assert_eq!(details["reason"], "special_permissions");
        assert_eq!(details["path"], serde_json::json!(batch.changes[0].path));
    };
    refused(&setuid);
    assert!(!h.root.join("suid").exists());
    // One that is there could not come back once it is changed or removed.
    for bit in [0o4000, 0o2000, 0o1000] {
        let there = h.root.join(format!("there-{bit:o}"));
        fs::write(&there, b"x").unwrap();
        fs::set_permissions(&there, fs::Permissions::from_mode(bit | 0o644)).unwrap();
        let was = Some(NodeState::file_mode("x", bit | 0o644));
        for after in [Some(NodeState::file_mode("y", 0o644)), None] {
            refused(&batch_of(vec![change(there.clone(), was.clone(), after)]));
            assert_eq!(fs::read(&there).unwrap(), b"x");
            assert_eq!(mode(&there), bit | 0o644);
        }
        // Next to others that change it may stay as it is.
        let note = h.root.join(format!("note-{bit:o}"));
        h.apply(&batch_of(vec![
            change(there.clone(), was.clone(), was),
            change(note, None, file("new")),
        ]));
        assert_eq!(mode(&there), bit | 0o644);
    }
}

#[test]
fn native_files_next_to_the_legacy_directory_are_fine_but_aliases_into_it_are_not() {
    let h = Home::new();
    let home = h.root.parent().unwrap().to_path_buf();
    // A 0.7 directory as a sibling, like `~/.claude.json` next to `~/.continuo`.
    fs::create_dir(home.join(".continuo")).unwrap();
    fs::write(home.join(".continuo/vault.sqlite"), b"0.7 sentinel").unwrap();
    let json = home.join(".claude.json");
    h.apply(&batch_of(vec![change(json.clone(), None, file("{}"))]));
    assert_eq!(fs::read(&json).unwrap(), b"{}");
    // Inside it by name, or through a link alias, is refused before any write.
    symlink(home.join(".continuo"), home.join("alias")).unwrap();
    for path in [home.join(".continuo/notes.md"), home.join("alias/notes.md")] {
        let e = h
            .writer
            .apply(&h.lock, &batch_of(vec![change(path, None, file("x"))]))
            .unwrap_err();
        assert!(
            ["legacy_path_refused", "out_of_scope"].contains(&e.code.as_str()),
            "{e}"
        );
    }
    assert_eq!(fs::read_dir(home.join(".continuo")).unwrap().count(), 1);
    assert_eq!(
        fs::read(home.join(".continuo/vault.sqlite")).unwrap(),
        b"0.7 sentinel"
    );
}

/// Review item 18: the process is killed (no destructor runs) at each publication step of a
/// single-file apply. A temporary file that was only created, or only partly written, is known
/// and cleared; after the rename the transaction completes. Each restart recovers once, the
/// lock is free again, and no temporary file is left next to the target.
#[test]
fn real_process_exit_at_each_write_step_recovers_without_a_manual_step() {
    const CHILD: &str = "CONTINUO_A3_EXIT_CHILD";
    const STEP: &str = "CONTINUO_A3_EXIT_STEP";
    if let (Some(path), Some(step)) = (std::env::var_os(CHILD), std::env::var(STEP).ok()) {
        let home = PathBuf::from(path);
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard(&home), &paths).unwrap();
        // `fn` pointers cannot capture; the step travels through the environment.
        let writer = Writer::new(&paths).with_fault(|phase, step| {
            let wanted = std::env::var(STEP).unwrap();
            if format!("{phase}.{step}") == wanted {
                killed();
            }
            false
        });
        let batch = batch_of(vec![change(home.join("sample"), file("old"), file("new"))]);
        writer.apply(&lock, &batch).unwrap();
        panic!("expected a process exit at {step}");
    }

    // SAFETY: umask only sets the process file-creation mask.
    unsafe { libc::umask(0o022) };
    for (step, completes) in [
        ("node.temp", false),
        ("node.write", false),
        ("node.flush", false),
        ("node.chmod", false),
        ("node.fsync", false),
        ("node.rename", true),
        ("node.dirsync", true),
        ("apply.readback", true),
    ]
    .repeat(3)
    {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("sample"), b"old").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("real_process_exit_at_each_write_step_recovers_without_a_manual_step")
            .env("HOME", home.path())
            .env(CHILD, home.path())
            .env(STEP, step)
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{step}");
        let paths = LocalPaths::for_home(home.path());
        let lock = TxLock::acquire(&guard(home.path()), &paths).unwrap();
        let writer = Writer::new(&paths);
        let report = writer.recover(&lock).unwrap();
        if completes {
            assert!(
                matches!(report.action, Recovery::Completed { .. }),
                "{step}: {report:?}"
            );
            assert_eq!(fs::read(home.path().join("sample")).unwrap(), b"new");
            assert_eq!(writer.receipts().unwrap().len(), 1, "{step}");
        } else {
            assert_eq!(report.action, Recovery::RolledBack, "{step}");
            assert_eq!(fs::read(home.path().join("sample")).unwrap(), b"old");
            assert!(writer.receipts().unwrap().is_empty(), "{step}");
        }
        assert_eq!(
            writer.recover(&lock).unwrap().action,
            Recovery::None,
            "{step}"
        );
        let names: Vec<_> = fs::read_dir(home.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{step}: {names:?}");
    }
}

/// Ends this process like somebody who does not wait for it.
fn killed() -> ! {
    // SAFETY: neither call has a precondition.
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    loop {
        std::thread::park();
    }
}

fn temporary(home: &Path) -> Option<PathBuf> {
    let all = fs::read_dir(home).unwrap();
    all.map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "tmp"))
}

/// Killed while the kernel copies the content. What is in the file then can be anything, so it
/// is known by what nobody else could have made: its name, and that nobody may open it.
#[test]
fn a_kill_in_the_middle_of_the_content_recovers_without_a_manual_step() {
    const CHILD: &str = "CONTINUO_A3_KILL_CHILD";
    const ROUND: &str = "CONTINUO_A3_KILL_ROUND";
    const SIZE: usize = 16 << 20;
    if let Some(path) = std::env::var_os(CHILD) {
        let home = PathBuf::from(path);
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard(&home), &paths).unwrap();
        let writer = Writer::new(&paths).with_fault(|phase, step| {
            if (phase, step) == ("node", "temp") {
                let home = PathBuf::from(std::env::var_os(CHILD).unwrap());
                let temp = temporary(&home).unwrap();
                let round: u64 = std::env::var(ROUND).unwrap().parse().unwrap();
                std::thread::spawn(move || {
                    while fs::symlink_metadata(&temp).is_ok_and(|m| m.len() == 0) {}
                    std::thread::sleep(std::time::Duration::from_micros(round * 100));
                    killed();
                });
            }
            false
        });
        let new = "0123456789abcdef".repeat(SIZE / 16);
        let batch = batch_of(vec![change(home.join("sample"), file("old"), file(&new))]);
        writer.apply(&lock, &batch).unwrap();
        killed();
    }
    // SAFETY: umask only sets the process file-creation mask.
    unsafe { libc::umask(0o022) };
    let mut halfway = 0;
    for round in 0..24 {
        let home = tempfile::tempdir().unwrap();
        let sample = home.path().join("sample");
        fs::write(&sample, b"old").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("a_kill_in_the_middle_of_the_content_recovers_without_a_manual_step")
            .env("HOME", home.path())
            .env(CHILD, home.path())
            .env(ROUND, round.to_string())
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{round}");
        let left = temporary(home.path()).map(|t| fs::symlink_metadata(t).unwrap());
        halfway += usize::from(left.is_some_and(|m| m.mode() & 0o7777 == 0 && m.len() > 0));
        let paths = LocalPaths::for_home(home.path());
        let lock = TxLock::acquire(&guard(home.path()), &paths).unwrap();
        let writer = Writer::new(&paths);
        let content = match writer.recover(&lock).unwrap().action {
            Recovery::RolledBack => 3,
            Recovery::Completed { .. } => SIZE,
            other => panic!("{round}: {other:?}"),
        };
        assert_eq!(fs::read(&sample).unwrap().len(), content, "{round}");
        assert_eq!(temporary(home.path()), None, "{round}");
    }
    assert!(halfway > 0, "no round was killed while it wrote");
}

/// A temporary file nobody could open is this transaction's own. One that is like it but for
/// one thing is not, and neither is judged before the file it was for: both stay as they are.
#[test]
fn a_foreign_temporary_file_still_blocks_recovery() {
    const CHILD: &str = "CONTINUO_A3_FOREIGN_CHILD";
    if let Some(path) = std::env::var_os(CHILD) {
        let home = PathBuf::from(path);
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard(&home), &paths).unwrap();
        let writer = Writer::new(&paths).with_fault(|phase, step| {
            if (phase, step) == ("node", "temp") {
                killed();
            }
            false
        });
        let batch = batch_of(vec![change(home.join("sample"), file("old"), file("new"))]);
        writer.apply(&lock, &batch).unwrap();
        panic!("expected process interruption");
    }
    fn fill(temp: &Path, bytes: &str, mode: u32) {
        fs::set_permissions(temp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(temp, bytes).unwrap();
        fs::set_permissions(temp, fs::Permissions::from_mode(mode)).unwrap();
    }
    type Make = fn(&Path);
    let mut cases: Vec<(&str, bool, Make)> = vec![
        ("empty", true, |_| {}),
        ("other bytes", true, |t| fill(t, "30\n", 0)),
        ("the beginning, from an earlier version", true, |t| {
            fill(t, "ne", 0o600)
        }),
        // Killed while it wrote: the size is there, and not all of the bytes.
        ("nothing but its size, from an earlier version", true, |t| {
            fill(t, "\0\0\0", 0o600)
        }),
        (
            "the beginning and zeros, from an earlier version",
            true,
            |t| fill(t, "n\0", 0o600),
        ),
        ("one zero more", false, |t| fill(t, "\0\0\0\0", 0o600)),
        ("zeros in between", false, |t| fill(t, "n\0w", 0o600)),
        ("another beginning", false, |t| fill(t, "3\0\0", 0o600)),
        ("one byte more", false, |t| fill(t, "30\n\0", 0)),
        ("its owner may read it", false, |t| fill(t, "30\n", 0o400)),
        ("its owner may write it", false, |t| fill(t, "30\n", 0o200)),
        ("its group may read it", false, |t| fill(t, "30\n", 0o040)),
        ("private", false, |t| fill(t, "30\n", 0o600)),
        ("another name", false, |t| {
            fs::hard_link(t, t.with_file_name("also")).unwrap()
        }),
        ("a link", false, |t| {
            let elsewhere = t.with_file_name("elsewhere");
            fs::rename(t, &elsewhere).unwrap();
            symlink(elsewhere, t).unwrap();
        }),
        ("a folder", false, |t| {
            fs::remove_file(t).unwrap();
            fs::create_dir(t).unwrap();
            fs::set_permissions(t, fs::Permissions::from_mode(0)).unwrap();
        }),
    ];
    #[cfg(target_os = "macos")]
    cases.push(("somebody was given rights", false, |t| {
        fill(t, "30\n", 0);
        let args = ["+a", "everyone allow read"];
        let done = Command::new("/bin/chmod").args(args).arg(t).status();
        assert!(done.unwrap().success());
    }));
    // SAFETY: umask only sets the process file-creation mask.
    unsafe { libc::umask(0o022) };
    for (case, known, make) in cases {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("sample"), b"old").unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("a_foreign_temporary_file_still_blocks_recovery")
            .env("HOME", home.path())
            .env(CHILD, home.path())
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        let temp = temporary(home.path()).expect("the temporary file the child created");
        make(&temp);
        let now = || -> BTreeMap<PathBuf, (u32, u64, u64, u64)> {
            let all = fs::read_dir(home.path()).unwrap();
            all.map(|e| e.unwrap().path())
                .filter(|p| !p.ends_with(".config"))
                .map(|p| {
                    let m = fs::symlink_metadata(&p).unwrap();
                    (p, (m.mode(), m.len(), m.ino(), m.nlink()))
                })
                .collect()
        };
        let before = now();
        let paths = LocalPaths::for_home(home.path());
        let lock = TxLock::acquire(&guard(home.path()), &paths).unwrap();
        let action = Writer::new(&paths).recover(&lock).unwrap().action;
        if known {
            assert_eq!(action, Recovery::RolledBack, "{case}");
            assert_eq!(temporary(home.path()), None, "{case}");
            assert_eq!(fs::read(home.path().join("sample")).unwrap(), b"old");
        } else {
            assert!(
                matches!(action, Recovery::Blocked { .. }),
                "{case}: {action:?}"
            );
            assert_eq!(now(), before, "{case}");
        }
        // A folder nobody may open cannot be cleaned up with the rest.
        if temp.is_dir() {
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
}

/// Another name, if only by one character, is somebody else's file: it is neither in the way
/// nor touched.
#[test]
fn a_file_named_almost_like_a_temporary_one_stays() {
    let h = Home::new();
    let batch = h.batch(1);
    interrupt(&h, "node", "temp", 1)
        .apply(&h.lock, &batch)
        .unwrap_err();
    let journal: Value = serde_json::from_slice(&fs::read(h.journal()).unwrap()).unwrap();
    let id = journal["data"]["receipt"]["id"].as_str().unwrap();
    let dir = batch.changes[0].path.parent().unwrap();
    let almost = [
        format!(".continuo-{id}-1.tmp"),
        format!(".continuo-{id}-00.tmp"),
    ];
    for name in &almost {
        fs::write(dir.join(name), "").unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(0)).unwrap();
    }
    let action = Writer::new(&h.paths).recover(&h.lock).unwrap().action;
    assert_eq!(action, Recovery::RolledBack);
    for name in &almost {
        let meta = fs::symlink_metadata(dir.join(name)).unwrap();
        assert_eq!((meta.mode() & 0o7777, meta.len()), (0, 0), "{name}");
    }
}

/// Two of five files cannot go back: the others do, the error names those two and why, and the
/// next recovery ends it.
#[test]
fn what_cannot_go_back_is_named_and_the_rest_goes_back() {
    let h = Home::new();
    let mut batch = h.batch(3);
    let locked = h.root.join("locked");
    fs::create_dir(&locked).unwrap();
    for name in ["a", "b"] {
        fs::write(locked.join(name), b"old").unwrap();
        let path = locked.join(name);
        batch
            .changes
            .insert(1, change(path, file("old"), file("new")));
    }
    let mode = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
    interrupt(&h, "node", "dirsync", 4)
        .apply(&h.lock, &batch)
        .unwrap_err();
    assert_eq!(h.remains().len(), 4);
    mode(0o500);
    let stuck = [locked.join("a"), locked.join("b")];
    for _ in 0..2 {
        let error = h.writer.recover(&h.lock).unwrap_err();
        assert_eq!(error.code, "journal_pending");
        let details = error.details.unwrap();
        assert_eq!(details["paths"], serde_json::json!(stuck));
        assert_eq!(details["stuck"][1]["path"], stuck[1].to_str().unwrap());
        assert_eq!(details["stuck"][1]["code"], "io_error");
        assert!(h.journal().exists());
        assert_eq!(fs::read(&stuck[0]).unwrap(), b"new");
        for change in batch.changes.iter().filter(|c| !stuck.contains(&c.path)) {
            assert_eq!(fs::read(&change.path).unwrap(), b"old");
        }
    }
    let mut left = h.remains();
    left.sort();
    assert_eq!(left, stuck);
    mode(0o755);
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert!(report.kept.is_empty() && h.remains().is_empty());
    assert_eq!(fs::read(&stuck[1]).unwrap(), b"old");
}

#[test]
fn a_baseline_and_the_next_backup_have_one_body_and_rollback_requires_that_body() {
    let h = Home::new();
    let first = h.apply(&h.batch(1));
    let path = h.root.join("note-0");
    let second = h.apply(&batch_of(vec![change(
        path.clone(),
        file("new"),
        file("later"),
    )]));
    let reference = |name: &Option<String>| {
        let bytes = fs::read(h.writer.dir().join(name.as_ref().unwrap())).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(manifest["data"].get("content").is_none());
        manifest["data"]["text"].as_str().unwrap().to_owned()
    };
    let text = reference(&first.entries[0].baseline);
    assert_eq!(text, reference(&second.entries[0].backup));
    let body = h.paths.state().join("texts").join(text);
    assert_eq!(fs::read(&body).unwrap(), b"new");
    fs::write(&body, b"bad").unwrap();
    assert!(h.rollback(&second.id).is_err());
    assert_eq!(fs::read(&body).unwrap(), b"bad");
    fs::remove_file(&body).unwrap();
    assert!(h.rollback(&second.id).is_err());
    assert_eq!(fs::read(path).unwrap(), b"later");
}

#[test]
fn recovery_uses_the_journal_even_when_the_text_store_disappeared() {
    for (phase, step, hit) in [
        ("node", "rename", 1),
        ("node", "rename", 2),
        ("baseline", "texts", 1),
        ("receipt", "rename", 1),
    ] {
        let h = Home::new();
        let work = h.batch(2);
        interrupt(&h, phase, step, hit)
            .apply(&h.lock, &work)
            .unwrap_err();
        let earlier = h.writer.earlier(&[h.root.join("note-0")]).unwrap();
        let original = earlier[0].backup.as_ref().unwrap();
        assert!(original.starts_with(h.paths.state().join("texts")));
        assert_eq!(fs::read(original).unwrap(), b"old");
        fs::remove_dir_all(h.paths.state().join("texts")).unwrap();
        let restart = Writer::new(&h.paths);
        restart.recover(&h.lock).unwrap();
        restart.settled().unwrap();
        if let Some(r) = restart.receipts().unwrap().first() {
            assert_eq!(
                restart.backed_up(&r.id, &h.root.join("note-0")).unwrap(),
                file("old")
            );
            assert_eq!(
                restart.baseline(&r.id, &h.root.join("note-0")).unwrap(),
                file("new")
            );
            h.rollback(&r.id).unwrap();
        }
        assert_eq!(fs::read(h.root.join("note-0")).unwrap(), b"old");
    }
}

#[test]
fn three_hundred_writes_reuse_the_two_file_bodies() {
    let h = Home::new();
    let path = h.root.join("note");
    let mut before = None;
    let text = ["a".repeat(64 * 1024), "b".repeat(64 * 1024)];
    for n in 0..300 {
        let after = file(&text[n % 2]);
        h.apply(&batch_of(vec![change(path.clone(), before, after.clone())]));
        before = after;
    }
    let dir = h.paths.state().join("texts");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    let size = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum::<u64>()
    };
    let total = size(&dir) + size(h.writer.dir());
    eprintln!("300 writes, texts and writer files: {total} bytes");
    assert!(total < 1024 * 1024);
}

#[test]
fn damage_old_body_is_saved_and_the_journal_finishes() {
    let h = Home::new();
    let path = h.root.join("note");
    h.apply(&batch_of(vec![change(path.clone(), None, file("one"))]));
    h.apply(&batch_of(vec![change(
        path.clone(),
        file("one"),
        file("two"),
    )]));
    let dir = h.paths.state().join("texts");
    let body = dir.join(sha256_hex(b"one"));
    fs::write(&body, b"on").unwrap();
    let receipt = h.apply(&batch_of(vec![change(
        path.clone(),
        file("two"),
        file("one"),
    )]));
    assert!(!h.journal().exists());
    assert_eq!(fs::read(&body).unwrap(), b"one");
    assert!(fs::read_dir(&dir).unwrap().any(|e| {
        let saved = e.unwrap().path().join(body.file_name().unwrap());
        fs::read(saved).is_ok_and(|b| b == b"on")
    }));
    let again = Writer::new(&h.paths);
    again.recover(&h.lock).unwrap();
    assert_eq!(again.baseline(&receipt.id, &path).unwrap(), file("one"));
    h.apply(&batch_of(vec![change(
        h.root.join("other"),
        None,
        file("x"),
    )]));
    h.rollback(&receipt.id).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"two");
}

#[test]
fn damage_interrupted_write_repairs_copies_only_from_its_journal() {
    let h = Home::new();
    let work = h.batch(1);
    interrupt(&h, "receipt", "rename", 1)
        .apply(&h.lock, &work)
        .unwrap_err();
    let dir = h.paths.state().join("texts");
    for word in ["old", "new"] {
        let name = dir.join(sha256_hex(word.as_bytes()));
        assert!(name.is_file());
        fs::write(name, "damaged").unwrap();
    }
    let again = Writer::new(&h.paths);
    again.recover(&h.lock).unwrap();
    again.settled().unwrap();
    let r = again.receipts().unwrap().pop().unwrap();
    let path = h.root.join("note-0");
    assert_eq!(again.backed_up(&r.id, &path).unwrap(), file("old"));
    assert_eq!(again.baseline(&r.id, &path).unwrap(), file("new"));
    h.rollback(&r.id).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"old");
}

/// Two processes write the same words at the same time, one of the copies damaged now
/// and then between their writes.
#[test]
fn two_processes_write_the_same_words() {
    const CHILD: &str = "CONTINUO_TEST_SHARED_WRITER";
    const ROUNDS: usize = 60;
    let words = [
        "fold ".repeat(4000),
        "crane ".repeat(4000),
        "short".to_owned(),
    ];
    if let Ok(who) = std::env::var(CHILD) {
        // SAFETY: as in `Home::new`.
        unsafe { libc::umask(0o022) };
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        assert!(matches!(who.as_str(), "a" | "b"));
        assert!(home.join("shared-writer-fixture").is_file());
        let paths = LocalPaths::for_home(&home);
        let path = home.join("fake-agent").join(&who);
        let mut before = None;
        for n in 0..ROUNDS {
            let lock =
                TxLock::acquire_within(&guard(&home), &paths, std::time::Duration::from_secs(60))
                    .unwrap();
            let writer = Writer::new(&paths);
            writer.settled().unwrap();
            let after = file(&words[n % 3]);
            if n % 7 == 3 {
                // What the other one is about to use, too.
                let body = paths
                    .state()
                    .join("texts")
                    .join(sha256_hex(words[n % 3].as_bytes()));
                if body.exists() {
                    fs::write(body, "damaged").unwrap();
                }
            }
            let c = batch_of(vec![change(path.clone(), before.clone(), after.clone())]);
            writer.apply(&lock, &c).unwrap().unwrap();
            before = after;
        }
        return;
    }
    let h = Home::new();
    fs::write(h._home.path().join("shared-writer-fixture"), []).unwrap();
    drop(h.lock);
    let exe = std::env::current_exe().unwrap();
    let mut all: Vec<_> = ["a", "b"]
        .iter()
        .map(|who| {
            Command::new(&exe)
                .args([
                    "--exact",
                    "two_processes_write_the_same_words",
                    "--nocapture",
                ])
                .env("HOME", h._home.path())
                .env(CHILD, who)
                .spawn()
                .unwrap()
        })
        .collect();
    // A reader without the lock never sees half a text.
    let mut seen = 0;
    while all.iter_mut().any(|c| c.try_wait().unwrap().is_none()) {
        for who in ["a", "b"] {
            if let Ok(text) = fs::read_to_string(h.root.join(who)) {
                assert!(words.contains(&text));
            }
        }
        let _ = Writer::new(&h.paths).receipts().unwrap();
        seen += 1;
    }
    assert!(all.iter_mut().all(|c| c.wait().unwrap().success()));
    let lock = TxLock::acquire(&guard(h._home.path()), &h.paths).unwrap();
    h.writer.recover(&lock).unwrap();
    let receipts = h.writer.receipts().unwrap();
    assert_eq!(receipts.len(), 2 * ROUNDS);
    let mut good = 0;
    for r in &receipts {
        let path = &r.entries[0].path;
        if h.writer.baseline(&r.id, path).is_ok() && h.writer.backed_up(&r.id, path).is_ok() {
            good += 1;
        }
    }
    let texts = h.paths.state().join("texts");
    let names: Vec<_> = fs::read_dir(&texts)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    let saved = names.iter().filter(|n| n.starts_with(".damaged-")).count();
    assert!(seen > 0);
    assert_eq!(good, 2 * ROUNDS);
    assert!(saved > 0);
    assert_eq!(names.len() - saved, 3);
}

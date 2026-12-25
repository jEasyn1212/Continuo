//! A directory and a link taking each other's place in one transaction, both ways: applied,
//! rolled back, and stopped at every write step (a real process exit), including the moment
//! the old node is gone and the new one is not there yet.
use super::*;
use continuo_core::v2::adapter::transforms::swap;

const TREE: &[(&str, u32, &str)] = &[
    ("SKILL.md", 0o644, "Fold once.\n"),
    ("scripts/run.sh", 0o755, "#!/bin/sh\n"),
];

/// `store` stands for the library a link points into; nothing may ever change there.
pub(super) fn store(root: &Path) -> PathBuf {
    let store = root.join("store");
    fs::create_dir_all(store.join("scripts")).unwrap();
    fs::write(store.join("SKILL.md"), "In the library.\n").unwrap();
    fs::write(store.join("scripts/run.sh"), "library\n").unwrap();
    store
}

fn install(root: &Path) -> PathBuf {
    fs::create_dir_all(root.join("skills")).unwrap();
    root.join("skills/fold")
}

pub(super) fn as_dir(root: &Path) {
    let dir = install(root);
    fs::create_dir_all(dir.join("scripts")).unwrap();
    for (name, mode, text) in TREE {
        fs::write(dir.join(name), text).unwrap();
        fs::set_permissions(dir.join(name), fs::Permissions::from_mode(*mode)).unwrap();
    }
    symlink("SKILL.md", dir.join("alias")).unwrap();
    fs::set_permissions(dir.join("scripts"), fs::Permissions::from_mode(0o750)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
}

pub(super) fn as_link(root: &Path) {
    symlink(root.join("store"), install(root)).unwrap();
}

fn dir_mode(mode: u32) -> Option<NodeState> {
    Some(NodeState::DirMode { mode })
}

fn link(target: impl Into<PathBuf>) -> Option<NodeState> {
    Some(NodeState::Symlink {
        target: target.into(),
    })
}

pub(super) fn to_link(root: &Path) -> Changeset {
    let dir = root.join("skills/fold");
    let mut changes = vec![
        change(dir.clone(), dir_mode(0o755), link(root.join("store"))),
        change(dir.join("alias"), link("SKILL.md"), None),
        change(dir.join("scripts"), dir_mode(0o750), None),
    ];
    for (name, mode, text) in TREE {
        changes.push(change(
            dir.join(name),
            Some(NodeState::file_mode(*text, *mode)),
            None,
        ));
    }
    batch_of(changes)
}

pub(super) fn to_dir(root: &Path) -> Changeset {
    let dir = root.join("skills/fold");
    let mut changes = vec![
        change(dir.clone(), link(root.join("store")), dir_mode(0o700)),
        change(dir.join("scripts"), None, Some(NodeState::Dir)),
    ];
    for (name, mode, text) in TREE {
        changes.push(change(
            dir.join(name),
            None,
            Some(NodeState::file_mode(*text, *mode)),
        ));
    }
    batch_of(changes)
}

pub(super) type Way = (fn(&Path), fn(&Path) -> Changeset);
pub(super) const WAYS: [(&str, Way); 2] = [
    ("to_link", (as_dir, to_link)),
    ("to_dir", (as_link, to_dir)),
];

/// Every node below `root`: permissions, and bytes or link target. Links are not followed. A
/// temporary file that is not finished cannot be opened: only how much is in it is told.
pub(super) fn state(root: &Path) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::symlink_metadata(&path).unwrap();
        let bytes = if meta.is_symlink() {
            let to = fs::read_link(&path).unwrap();
            [b"-> ", to.to_str().unwrap().as_bytes()].concat()
        } else if meta.is_dir() {
            out.extend(state(&path));
            b"dir".to_vec()
        } else if meta.permissions().mode() & 0o7777 == 0 {
            format!("{} bytes", meta.len()).into_bytes()
        } else {
            fs::read(&path).unwrap()
        };
        let mode = match meta.is_symlink() {
            true => 0,
            false => meta.permissions().mode() & 0o7777,
        };
        out.insert(path, (mode, bytes));
    }
    out
}

#[test]
fn a_directory_and_a_link_swap_both_ways_and_come_back_exactly() {
    for (name, (before, plan)) in WAYS {
        let h = Home::new();
        store(&h.root);
        before(&h.root);
        let old = state(&h.root);
        let changes = plan(&h.root);
        let receipt = h.apply(&changes);
        let new = state(&h.root);
        let fold = h.root.join("skills/fold");
        if name == "to_link" {
            assert_eq!(fs::read_link(&fold).unwrap(), h.root.join("store"));
        } else {
            assert_eq!(new[&fold], (0o700, b"dir".to_vec()));
            assert_eq!(new[&fold.join("scripts")].0, 0o700);
            assert_eq!(new[&fold.join("scripts/run.sh")].0, 0o755);
            assert_eq!(new[&fold.join("SKILL.md")].1, b"Fold once.\n");
        }
        // The same change set describes files that are gone: it is refused, not repeated.
        assert_eq!(
            h.writer.apply(&h.lock, &changes).unwrap_err().code,
            "external_change"
        );
        let back = h.rollback(&receipt.id).unwrap();
        assert_eq!(state(&h.root), old, "{name}");
        h.rollback(&back.id).unwrap();
        assert_eq!(state(&h.root), new, "{name}");
        let library = |s: &BTreeMap<PathBuf, (u32, Vec<u8>)>| -> Vec<_> {
            s.iter()
                .filter(|(p, _)| p.starts_with(h.root.join("store")))
                .map(|(p, n)| (p.clone(), n.clone()))
                .collect()
        };
        assert_eq!(library(&new), library(&old), "{name}");
    }
}

/// Stops a child process at the `CONTINUO_SWAP_STEP`-th write step of the swap.
#[test]
fn a_process_exit_at_every_step_of_a_swap_is_recovered() {
    const CHILD: &str = "CONTINUO_SWAP_CHILD";
    const WAY: &str = "CONTINUO_SWAP_WAY";
    const STEP: &str = "CONTINUO_SWAP_STEP";
    thread_local!(static LEFT: Cell<usize> = const { Cell::new(0) });
    if let Some(home) = std::env::var_os(CHILD) {
        let home = PathBuf::from(home);
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard(&home), &paths).unwrap();
        LEFT.set(std::env::var(STEP).unwrap().parse().unwrap());
        let writer = Writer::new(&paths).with_fault(|phase, step| {
            if phase == "node" {
                LEFT.set(LEFT.get() - 1);
                if LEFT.get() == 0 {
                    println!("stopped-at:{step}");
                    std::process::exit(42);
                }
            }
            false
        });
        let way = std::env::var(WAY).unwrap();
        let (_, (_, plan)) = WAYS.iter().find(|(name, _)| *name == way).unwrap();
        writer
            .apply(&lock, &plan(&home.join("fake-agent")))
            .unwrap();
        std::process::exit(0);
    }

    // SAFETY: umask only sets the process file-creation mask.
    unsafe { libc::umask(0o022) };
    for (name, (before, plan)) in WAYS {
        let mut seen = Vec::new();
        for step in 1.. {
            let home = tempfile::tempdir().unwrap();
            let root = home.path().join("fake-agent");
            fs::create_dir(&root).unwrap();
            store(&root);
            before(&root);
            let old = state(&root);
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "--nocapture"])
                .arg("writer_swap::a_process_exit_at_every_step_of_a_swap_is_recovered")
                .env("HOME", home.path())
                .env(CHILD, home.path())
                .env(WAY, name)
                .env(STEP, step.to_string())
                .output()
                .unwrap();
            let paths = LocalPaths::for_home(home.path());
            let lock = TxLock::acquire(&guard(home.path()), &paths).unwrap();
            let writer = Writer::new(&paths);
            if out.status.code() == Some(0) {
                assert_eq!(writer.recover(&lock).unwrap().action, Recovery::None);
                break;
            }
            assert_eq!(out.status.code(), Some(42), "{name} {step}: {out:?}");
            let text = String::from_utf8(out.stdout).unwrap();
            let at = text.split("stopped-at:").nth(1).unwrap().trim().to_owned();
            let case = format!("{name} step {step} ({at})");
            seen.push(at);
            let report = writer.recover(&lock).unwrap();
            match report.action {
                Recovery::RolledBack => assert_eq!(state(&root), old, "{case}"),
                // Only the last node was written and nothing else was left to do.
                Recovery::Completed { .. } => {
                    assert!(writer.recover(&lock).unwrap().journal.is_none(), "{case}");
                    let done = &plan(&root).changes[0];
                    let link = matches!(done.after, Some(NodeState::Symlink { .. }));
                    let meta = fs::symlink_metadata(&done.path).unwrap();
                    assert_eq!(meta.is_symlink(), link, "{case}");
                }
                other => panic!("{case}: {other:?}"),
            }
            assert_eq!(writer.recover(&lock).unwrap().action, Recovery::None);
            assert!(
                !state(&root)
                    .keys()
                    .any(|p| p.to_string_lossy().contains(".continuo-")),
                "{case}: a temporary node was left"
            );
        }
        for step in ["swap", "rename", "dirsync", "readback"] {
            assert!(seen.iter().any(|s| s == step), "{name}: {seen:?}");
        }
        let staged = if name == "to_link" { "link" } else { "chmod" };
        assert!(seen.iter().any(|s| s == staged), "{name}: {seen:?}");
    }
}

#[test]
fn going_back_from_a_swap_can_itself_be_interrupted_at_every_step() {
    for (name, (before, plan)) in WAYS {
        for stop in ["swap", "dirsync"] {
            for hit in 1.. {
                let h = Home::new();
                store(&h.root);
                before(&h.root);
                let old = state(&h.root);
                // Stop inside the swap, or right after it when more nodes follow.
                let count = if stop == "swap" || name == "to_dir" {
                    1
                } else {
                    4
                };
                interrupt(&h, "node", stop, count)
                    .apply(&h.lock, &plan(&h.root))
                    .unwrap_err();
                HITS.set(hit);
                let stopped = h
                    .writer
                    .clone()
                    .with_fault(|phase, _| {
                        phase == "undo" && {
                            HITS.set(HITS.get() - 1);
                            HITS.get() == 0
                        }
                    })
                    .recover(&h.lock);
                let case = format!("{name} {stop} undo #{hit}");
                if stopped.is_ok() {
                    assert!(hit > 1, "{case}: nothing was undone");
                    assert_eq!(state(&h.root), old, "{case}");
                    break;
                }
                assert!(h.journal().exists(), "{case}");
                assert_eq!(
                    h.writer.recover(&h.lock).unwrap().action,
                    Recovery::RolledBack,
                    "{case}"
                );
                assert_eq!(state(&h.root), old, "{case}");
                assert!(h.writer.receipts().unwrap().is_empty(), "{case}");
            }
        }
    }
}

thread_local!(static HITS: Cell<i64> = const { Cell::new(0) });

#[test]
fn a_swap_never_loses_what_someone_else_put_there() {
    // Added after the plan was made: refused, and named, before anything is written.
    let h = Home::new();
    store(&h.root);
    as_dir(&h.root);
    let extra = h.root.join("skills/fold/scripts/mine.txt");
    fs::write(&extra, "mine").unwrap();
    let old = state(&h.root);
    let error = h.writer.apply(&h.lock, &to_link(&h.root)).unwrap_err();
    assert_eq!(error.code, "external_change");
    assert_eq!(error.details.unwrap()["paths"][0], extra.to_str().unwrap());
    assert_eq!(state(&h.root), old);
    assert!(!h.journal().exists());

    // Added while the transaction runs: the directory is not empty, so it stays, and going
    // back keeps the new file.
    fs::remove_file(&extra).unwrap();
    let clean = state(&h.root);
    interrupt(&h, "node", "remove", 3)
        .apply(&h.lock, &to_link(&h.root))
        .unwrap_err();
    let added = h.root.join("skills/fold/note.txt");
    fs::write(&added, "mine").unwrap();
    assert_eq!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::RolledBack
    );
    assert_eq!(fs::read(&added).unwrap(), b"mine");
    fs::remove_file(&added).unwrap();
    assert_eq!(state(&h.root), clean);

    // Added to a half-built copy: recovery stops instead of removing it with the directory.
    let h = Home::new();
    store(&h.root);
    as_link(&h.root);
    interrupt(&h, "node", "fsync", 1)
        .apply(&h.lock, &to_dir(&h.root))
        .unwrap_err();
    let added = h.root.join("skills/fold/note.txt");
    fs::write(&added, "mine").unwrap();
    assert_eq!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::Blocked {
            paths: vec![h.root.join("skills/fold")]
        }
    );
    assert_eq!(fs::read(&added).unwrap(), b"mine");
    fs::remove_file(&added).unwrap();
    assert_eq!(
        h.writer.recover(&h.lock).unwrap().action,
        Recovery::RolledBack
    );
    assert!(fs::symlink_metadata(h.root.join("skills/fold"))
        .unwrap()
        .is_symlink());

    // A copy that gained a file is not taken back to a link either.
    let receipt = h.apply(&to_dir(&h.root));
    fs::write(&added, "mine").unwrap();
    assert_eq!(h.rollback(&receipt.id).unwrap_err().code, "external_change");
    assert_eq!(fs::read(&added).unwrap(), b"mine");
}

#[test]
fn only_a_checked_swap_between_a_directory_and_a_link_is_written() {
    let h = Home::new();
    let store = store(&h.root);
    as_dir(&h.root);
    let dir = h.root.join("skills/fold");
    let refused = |mut changes: Changeset, code: &str| {
        let old = state(&h.root);
        let error = h.writer.apply(&h.lock, &changes).unwrap_err();
        assert!(code.contains(&error.code), "{error}");
        changes.changes.reverse();
        let error = h.writer.apply(&h.lock, &changes).unwrap_err();
        assert!(code.contains(&error.code), "{error}");
        assert_eq!(state(&h.root), old);
        assert!(!h.journal().exists());
    };
    // The permissions of the directory are not known.
    let mut unknown = to_link(&h.root);
    unknown.changes[0].before = Some(NodeState::Dir);
    refused(unknown, "blocked");
    // They changed since the plan was made.
    let mut stale = to_link(&h.root);
    stale.changes[0].before = dir_mode(0o700);
    refused(stale, "external_change");
    // A file is not a link.
    let mut file_there = to_link(&h.root);
    file_there.changes[0].after = file("text");
    refused(file_there, "blocked");
    // A child of the new link may not be written through it (whichever node is judged first).
    let mut through = to_link(&h.root);
    through.changes[1].after = file("text");
    refused(through, "external_change or out_of_scope");
    // A directory its owner cannot write into could not be filled again.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let mut readonly = to_link(&h.root);
    readonly.changes[0].before = dir_mode(0o555);
    refused(readonly, "blocked");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

    // What a plan claims to find below a link is judged as absent, never read through it.
    fs::remove_dir_all(&dir).unwrap();
    as_link(&h.root);
    let mut below = to_dir(&h.root);
    below.changes[2].before = Some(NodeState::file("In the library.\n"));
    refused(below, "external_change");
    let mut kept = to_dir(&h.root);
    kept.changes[0].after = kept.changes[0].before.clone();
    refused(kept, "out_of_scope");
    assert_eq!(
        fs::read(store.join("SKILL.md")).unwrap(),
        b"In the library.\n"
    );
}

/// The files in it are written as usual, and a directory whose old permissions could not be
/// worked with again is refused.
#[test]
fn a_directory_that_stays_only_changes_its_permissions() {
    let h = Home::new();
    as_dir(&h.root);
    let dir = h.root.join("skills/fold");
    let old = state(&h.root);
    let plan = |mode: u32| {
        batch_of(vec![
            change(dir.clone(), dir_mode(0o755), dir_mode(mode)),
            change(
                dir.join("SKILL.md"),
                Some(NodeState::file_mode(TREE[0].2, TREE[0].1)),
                Some(NodeState::file_mode("Fold twice.\n", 0o600)),
            ),
        ])
    };
    let mut new = old.clone();
    new.insert(dir.clone(), (0o700, b"dir".to_vec()));
    new.insert(dir.join("SKILL.md"), (0o600, b"Fold twice.\n".to_vec()));
    for step in ["chmod", "readback"] {
        let stopped = interrupt(&h, "node", step, 1);
        stopped.apply(&h.lock, &plan(0o700)).unwrap_err();
        let report = h.writer.recover(&h.lock).unwrap();
        assert_eq!(report.action, Recovery::RolledBack, "{step}");
        assert_eq!(state(&h.root), old, "{step}");
    }
    let receipt = h.apply(&plan(0o700));
    assert_eq!(state(&h.root), new);
    let back = h.rollback(&receipt.id).unwrap();
    assert_eq!(state(&h.root), old);
    h.rollback(&back.id).unwrap();
    assert_eq!(state(&h.root), new);

    // It has other permissions than the plan says.
    let stale = h.writer.apply(&h.lock, &plan(0o750)).unwrap_err();
    assert_eq!(stale.code, "external_change");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    let closed = batch_of(vec![change(dir.clone(), dir_mode(0o500), dir_mode(0o700))]);
    let error = h.writer.apply(&h.lock, &closed).unwrap_err();
    assert_eq!(error.code, "blocked");
    assert_eq!(state(&h.root)[&dir].0, 0o500);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Permissions somebody gave a directory after a write are theirs, like the bytes of a file.
#[test]
fn a_directory_whose_permissions_changed_since_is_not_rolled_back() {
    // Only its permissions were written.
    let h = Home::new();
    as_dir(&h.root);
    let dir = h.root.join("skills/fold");
    let receipt = h.apply(&batch_of(vec![change(
        dir.clone(),
        dir_mode(0o755),
        dir_mode(0o700),
    )]));
    let entry = &receipt.entries[0];
    assert_eq!(
        (entry.before_mode, entry.after_mode),
        (Some(0o755), Some(0o700))
    );
    chmod(&dir, 0o710);
    let error = h.writer.rollback_plan(&receipt.id).unwrap_err();
    assert_eq!(error.code, "external_change");
    assert_eq!(mode_of(&dir), 0o710);
    chmod(&dir, 0o700);
    h.rollback(&receipt.id).unwrap();
    assert_eq!(mode_of(&dir), 0o755);

    // It took the place of a link, with a directory in it.
    for changed in ["skills/fold", "skills/fold/scripts"] {
        let h = Home::new();
        store(&h.root);
        as_link(&h.root);
        let old = state(&h.root);
        let receipt = h.apply(&to_dir(&h.root));
        let changed = h.root.join(changed);
        chmod(&changed, 0o750);
        let now = state(&h.root);
        let error = h.writer.rollback_plan(&receipt.id).unwrap_err();
        assert_eq!(error.code, "external_change", "{changed:?}");
        assert_eq!(state(&h.root), now);
        chmod(&changed, 0o700);
        h.rollback(&receipt.id).unwrap();
        assert_eq!(state(&h.root), old);
    }
}

/// Receipts and journals of earlier versions do not say what permissions a directory had: they
/// are read, rolled back and recovered as before.
#[test]
fn records_without_directory_permissions_still_work() {
    let forget = |path: &Path| {
        let record = fs::read_to_string(path).unwrap();
        let (_, data) = record.split_once(r#","data":"#).unwrap();
        let mut data = data.strip_suffix('}').unwrap().to_owned();
        for silent in [r#","before_mode":493"#, r#","after_mode":448"#] {
            assert!(data.contains(silent), "{data}");
            data = data.replace(silent, "");
        }
        let digest = sha256_hex(data.as_bytes());
        fs::write(path, format!(r#"{{"digest":"{digest}","data":{data}}}"#)).unwrap();
    };
    let h = Home::new();
    as_dir(&h.root);
    let dir = h.root.join("skills/fold");
    let mut plan = batch_of(vec![change(dir.clone(), dir_mode(0o755), dir_mode(0o700))]);
    plan.changes[0].fragments[0].locator = None;
    let mode = || h.writer.ownership().unwrap()[&dir][0].mode;

    let stopped = interrupt(&h, "node", "chmod", 1);
    stopped.apply(&h.lock, &plan).unwrap_err();
    forget(&h.journal());
    let report = h.writer.recover(&h.lock).unwrap();
    let Recovery::Completed { receipt } = report.action else {
        panic!("{report:?}")
    };
    assert_eq!(mode(), None);
    chmod(&dir, 0o710);
    let back = h.rollback(&receipt).unwrap();
    assert_eq!(mode_of(&dir), 0o755);

    let receipt = h.apply(&plan);
    assert_eq!(mode(), Some(0o700));
    let stored = |id: &str| {
        let mut files = fs::read_dir(h.writer.dir()).unwrap();
        let name = format!("-{id}.json");
        files
            .find_map(|f| {
                let path = f.unwrap().path();
                let file = path.file_name()?.to_str()?;
                (file.starts_with("receipt-") && file.ends_with(&name)).then_some(path)
            })
            .unwrap()
    };
    forget(&stored(&receipt.id));
    assert_ne!(back.id, receipt.id);
    assert_eq!(mode(), None);
    chmod(&dir, 0o710);
    h.rollback(&receipt.id).unwrap();
    assert_eq!(mode_of(&dir), 0o755);
}

/// The record says what a directory was left with, not what somebody made of it since, and a
/// change of its permissions alone is no reason to record it again.
#[test]
fn ownership_keeps_the_permissions_a_directory_was_written_with() {
    let h = Home::new();
    let dir = h.root.join("skills");
    let mut plan = batch_of(vec![change(dir.clone(), None, Some(NodeState::Dir))]);
    plan.changes[0].fragments[0].locator = None;
    let owned = || h.writer.ownership().unwrap()[&dir].clone();
    h.apply(&plan);
    assert_eq!(owned()[0].mode, Some(0o700));

    chmod(&dir, 0o755);
    let again = |plan: &Changeset| h.writer.apply(&h.lock, plan).unwrap();
    plan.changes[0].before = dir_mode(0o755);
    assert!(again(&plan).is_none());
    plan.changes[0].fragments[0].readers.push("three".into());
    let receipt = again(&plan).unwrap();
    assert_eq!((receipt.writes, owned()[0].mode), (0, Some(0o700)));
    assert_eq!(mode_of(&dir), 0o755);
    // Taking the reader back is no write to the directory either.
    h.rollback(&receipt.id).unwrap();
    assert_eq!(
        (owned()[0].readers.len(), owned()[0].mode),
        (2, Some(0o700))
    );
    assert_eq!(mode_of(&dir), 0o755);

    // It is not removed as it is now, nor replaced by a link.
    let node = dir_mode(0o755).unwrap();
    let owned = h.writer.ownership().unwrap();
    assert!(swap::owns(&owned, &dir, &node));
    assert!(!swap::untouched(&owned, &dir, &node));
    assert!(swap::untouched(&owned, &dir, &dir_mode(0o700).unwrap()));
}

//! Somebody else is at work while a transaction runs. What they put where Continuo found
//! nothing is never replaced, forwards or while going back; and once they moved a directory
//! Continuo writes in, nothing is called finished or rolled back.
use super::writer_swap::{as_dir, state, store, to_link, WAYS};
use super::*;
use std::cell::RefCell;

type Act = Box<dyn FnOnce()>;

thread_local! {
    /// What another program does, at which write step, counting its repeats.
    static OTHER: RefCell<Option<(&'static str, &'static str, usize, Act)>> = const { RefCell::new(None) };
}

const THEIRS: &[u8] = b"somebody else's";

/// A writer during whose `hit`-th `step` of `phase` another program does `act`.
fn meanwhile(
    h: &Home,
    (phase, step, hit): (&'static str, &'static str, usize),
    act: impl FnOnce() + 'static,
) -> Writer {
    OTHER.set(Some((phase, step, hit, Box::new(act))));
    h.writer.clone().with_fault(|phase, step| {
        OTHER.with_borrow_mut(|other| match other {
            Some((p, s, hit, _)) if (phase, step) == (*p, *s) && *hit > 1 => *hit -= 1,
            Some((p, s, ..)) if (phase, step) == (*p, *s) => (other.take().unwrap().3)(),
            _ => {}
        });
        false
    })
}

fn while_creating(h: &Home, at: (&'static str, &'static str, usize), path: &Path) -> Writer {
    let path = path.to_path_buf();
    meanwhile(h, at, move || fs::write(path, THEIRS).unwrap())
}

/// `path` holds the other program's file, recovery says so and touches nothing, and once the
/// file is out of the way the transaction goes back to `old`.
fn kept(h: &Home, path: &Path, old: &BTreeMap<PathBuf, (u32, Vec<u8>)>, case: &str) {
    assert_eq!(fs::read(path).unwrap(), THEIRS, "{case}");
    assert!(h.journal().exists(), "{case}");
    let now = state(&h.root);
    for _ in 0..2 {
        assert_eq!(
            h.writer.recover(&h.lock).unwrap().action,
            Recovery::Blocked {
                paths: vec![path.to_path_buf()]
            },
            "{case}"
        );
    }
    assert_eq!(state(&h.root), now, "{case}");
    fs::remove_file(path).unwrap();
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack, "{case}");
    assert_eq!(&state(&h.root), old, "{case}");
}

#[test]
fn what_appears_between_the_halves_of_a_swap_stays() {
    for (name, (before, plan)) in WAYS {
        let h = Home::new();
        store(&h.root);
        before(&h.root);
        let old = state(&h.root);
        let fold = h.root.join("skills/fold");
        let error = while_creating(&h, ("node", "swap", 1), &fold)
            .apply(&h.lock, &plan(&h.root))
            .unwrap_err();
        assert_eq!(error.code, "external_change", "{name}");
        assert_eq!(error.details.unwrap()["paths"][0], fold.to_str().unwrap());
        kept(&h, &fold, &old, name);

        // The same while going back.
        interrupt(&h, "node", "swap", 1)
            .apply(&h.lock, &plan(&h.root))
            .unwrap_err();
        let error = while_creating(&h, ("undo", "publish", 1), &fold)
            .recover(&h.lock)
            .unwrap_err();
        assert_eq!(error.code, "journal_pending", "{name}");
        let details = error.details.unwrap();
        assert_eq!(details["paths"][0], fold.to_str().unwrap(), "{name}");
        assert_eq!(details["stuck"][0]["code"], "external_change", "{name}");
        kept(&h, &fold, &old, &format!("{name} undone"));
    }
}

#[test]
fn what_appears_where_a_new_node_goes_stays() {
    let link = NodeState::Symlink {
        target: "missing".into(),
    };
    // Directories are written first, everything else after the file of the batch. The staged node
    // next to it shows that ours never took the place; a plain directory has none.
    for (name, node, hit, staged) in [
        ("file", NodeState::file("ours"), 2, true),
        ("link", link, 2, true),
        ("directory", NodeState::DirMode { mode: 0o700 }, 1, true),
        ("plain directory", NodeState::Dir, 1, false),
    ] {
        let h = Home::new();
        let batch = h.batch(1);
        let old = state(&h.root);
        let path = h.root.join("new");
        let mut changes = batch.changes.clone();
        changes.push(change(path.clone(), None, Some(node)));
        let error = while_creating(&h, ("node", "publish", hit), &path)
            .apply(&h.lock, &batch_of(changes))
            .unwrap_err();
        assert_eq!(error.code, "external_change", "{name}");
        if !staged {
            kept(&h, &path, &old, name);
            continue;
        }
        let report = h.writer.recover(&h.lock).unwrap();
        assert_eq!(report.action, Recovery::RolledBack, "{name}");
        assert_eq!(report.kept, [path.clone()], "{name}");
        assert_eq!(fs::read(&path).unwrap(), THEIRS, "{name}");
        fs::remove_file(&path).unwrap();
        assert_eq!(state(&h.root), old, "{name}");
    }
}

/// The third file of a batch of four is changed by somebody else, at one of the moments of its
/// own write or before it: it stays, and everything else goes back. Once ours may have taken its
/// place, the batch waits for that person instead.
#[test]
fn a_file_that_was_not_written_yet_does_not_keep_the_others_from_going_back() {
    type Edit = fn(&Path);
    let edits: [(&str, Edit); 3] = [
        ("edited", |path| fs::write(path, THEIRS).unwrap()),
        ("removed", |path| fs::remove_file(path).unwrap()),
        ("replaced", |path| {
            let _ = fs::remove_file(path);
            symlink("elsewhere", path).unwrap();
        }),
    ];
    for (kind, after) in [("written", file("new")), ("deleted", None)] {
        for (what, edit) in edits {
            // The second one is in place; the third one is staged, about to be put there, there.
            for (step, hit, certain) in [
                ("dirsync", 2, true),
                ("fsync", 3, true),
                ("publish", 3, true),
                ("dirsync", 3, false),
            ] {
                let case = format!("{kind} {what} {step} #{hit}");
                // Nothing is staged for a deletion, and once it is under way nobody can tell who
                // did it.
                let begun = (step, hit) != ("dirsync", 2);
                if kind == "deleted" && (step == "fsync" || begun && what == "removed") {
                    continue;
                }
                // Somebody put another one there after ours was gone.
                let certain = certain || kind == "deleted";
                let h = Home::new();
                let mut batch = h.batch(4);
                batch.changes[2].after = after.clone();
                let path = batch.changes[2].path.clone();
                let old = state(&h.root);
                let there = path.clone();
                let error =
                    meanwhile(&h, ("node", step, hit), move || edit(&there)).apply(&h.lock, &batch);
                // Right before it takes the place of what was there nobody looks any more.
                if step == "publish" && error.is_ok() {
                    continue;
                }
                error.unwrap_err();
                let theirs = state(&h.root).remove(&path);
                let report = h.writer.recover(&h.lock).unwrap();
                if !certain {
                    let paths = vec![path];
                    assert_eq!(report.action, Recovery::Blocked { paths }, "{case}");
                    assert!(h.journal().exists(), "{case}");
                    continue;
                }
                assert_eq!(report.action, Recovery::RolledBack, "{case}");
                assert_eq!(report.kept, [path.clone()], "{case}");
                assert!(!h.journal().exists(), "{case}");
                let mut now = state(&h.root);
                assert_eq!(now.remove(&path), theirs, "{case}");
                let mut old = old;
                old.remove(&path);
                assert_eq!(now, old, "{case}");
            }
        }
    }
}

/// The second file of a batch of four got its old text back from somebody after it was written,
/// and the third one was changed after it was written as well: that the second looks untouched
/// says nothing about the third.
#[test]
fn a_file_put_back_does_not_make_the_next_one_look_untouched() {
    let h = Home::new();
    let batch = h.batch(4);
    let old = state(&h.root);
    let [second, third] = [1, 2].map(|i| batch.changes[i].path.clone());
    interrupt(&h, "node", "dirsync", 3)
        .apply(&h.lock, &batch)
        .unwrap_err();
    let before = |path: &Path| old[path].1.clone();
    fs::write(&second, before(&second)).unwrap();
    fs::write(&third, THEIRS).unwrap();
    let now = state(&h.root);
    for _ in 0..2 {
        let report = h.writer.recover(&h.lock).unwrap();
        let paths = vec![third.clone()];
        assert_eq!(report.action, Recovery::Blocked { paths });
        assert_eq!(state(&h.root), now);
    }
    // What it was before is said, and where that is.
    let earlier = h.writer.earlier(std::slice::from_ref(&third)).unwrap();
    assert_eq!(earlier.len(), 1);
    assert_eq!((&earlier[0].path, earlier[0].was), (&third, "file"));
    let backup = fs::read(earlier[0].backup.as_ref().unwrap()).unwrap();
    let backup: serde_json::Value = serde_json::from_slice(&backup).unwrap();
    let kept: NodeState = serde_json::from_value(backup["data"].clone()).unwrap();
    let NodeState::File { content, .. } = kept else {
        panic!("{backup}");
    };
    assert_eq!(content, before(&third));
    fs::write(&third, content).unwrap();
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(state(&h.root), old);
    assert!(!h.journal().with_file_name("progress").exists());
}

/// How far the writer got is only known while the computer stays on, and not from a journal of an
/// earlier version. Then a file somebody changed stops the batch, whether its turn came or not.
#[test]
fn without_knowing_how_far_it_got_a_changed_file_stops_the_batch() {
    for case in ["known", "restarted", "earlier version", "cut off"] {
        let h = Home::new();
        let batch = h.batch(4);
        let old = state(&h.root);
        interrupt(&h, "node", "dirsync", 2)
            .apply(&h.lock, &batch)
            .unwrap_err();
        let third = batch.changes[2].path.clone();
        fs::write(&third, THEIRS).unwrap();
        let progress = h.journal().with_file_name("progress");
        let said = fs::read_to_string(&progress).unwrap();
        match case {
            "restarted" => {
                let (first, rest) = said.split_once('\n').unwrap();
                let id = first.split_once(' ').unwrap().0;
                fs::write(&progress, format!("{id} another-start\n{rest}")).unwrap();
            }
            "earlier version" => fs::remove_file(&progress).unwrap(),
            "cut off" => fs::write(&progress, &said[..said.len() - 3]).unwrap(),
            _ => {}
        }
        let report = h.writer.recover(&h.lock).unwrap();
        if case == "known" {
            assert_eq!(report.kept, [third]);
        } else {
            let paths = vec![third.clone()];
            assert_eq!(report.action, Recovery::Blocked { paths }, "{case}");
            fs::write(&third, &old[&third].1).unwrap();
            let report = h.writer.recover(&h.lock).unwrap();
            assert_eq!(report.action, Recovery::RolledBack, "{case}");
            assert_eq!(state(&h.root), old, "{case}");
        }
    }
}

/// Going back is interrupted at each of its steps. What was left to somebody else before is left
/// to them again, although what told it apart may be gone by then.
#[test]
fn what_is_left_alone_stays_so_however_often_going_back_is_interrupted() {
    let mut stopped = 0;
    for (phase, step) in [
        ("recover", "verified"),
        ("cleanup", "publish"),
        ("cleanup", "dirsync"),
        ("undo", "temp"),
        ("undo", "publish"),
        ("undo", "dirsync"),
        ("clear", "publish"),
    ] {
        for hit in 1..=2 {
            let h = Home::new();
            let batch = h.batch(4);
            let mut old = state(&h.root);
            let third = batch.changes[2].path.clone();
            let there = third.clone();
            let edit = move || fs::write(&there, THEIRS).unwrap();
            meanwhile(&h, ("node", "fsync", 3), edit)
                .apply(&h.lock, &batch)
                .unwrap_err();
            let case = format!("{phase} {step} #{hit}");
            if interrupt(&h, phase, step, hit).recover(&h.lock).is_ok() {
                continue;
            }
            stopped += 1;
            let report = h.writer.recover(&h.lock).unwrap();
            assert_eq!(report.action, Recovery::RolledBack, "{case}");
            assert_eq!(report.kept, std::slice::from_ref(&third), "{case}");
            let mut now = state(&h.root);
            assert_eq!(now.remove(&third).unwrap().1, THEIRS, "{case}");
            old.remove(&third);
            assert_eq!(now, old, "{case}");
        }
    }
    assert!(stopped >= 9, "{stopped}");
}

/// The directory of the second file takes nothing any more once that file is staged in it: what
/// was staged cannot go away, which is said, and the first file goes back all the same.
#[test]
fn a_staged_file_that_cannot_go_away_does_not_keep_the_others_from_going_back() {
    for unfinished in [false, true] {
        let h = Home::new();
        let shut = h.root.join("shut");
        fs::create_dir(&shut).unwrap();
        let mode =
            |dir: &Path, mode| fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        let mut batch = h.batch(1);
        batch
            .changes
            .push(change(shut.join("b.md"), None, file("b")));
        let old = state(&h.root);
        let dir = shut.clone();
        meanwhile(&h, ("node", "fsync", 2), move || mode(&dir, 0o500))
            .apply(&h.lock, &batch)
            .unwrap_err();
        let staged: Vec<_> = fs::read_dir(&shut).unwrap().collect();
        let staged = staged.into_iter().next().unwrap().unwrap().path();
        if unfinished {
            mode(&staged, 0);
        }
        for _ in 0..2 {
            let e = h.writer.recover(&h.lock).unwrap_err();
            assert_eq!(e.code, "journal_pending", "{e}");
            assert_eq!(e.details.unwrap()["paths"], serde_json::json!([staged]));
            assert_eq!(h.writer.unfinished().unwrap(), [staged.clone()]);
            let first = &batch.changes[0].path;
            assert_eq!(fs::read(first).unwrap(), old[first].1);
        }
        mode(&shut, 0o755);
        let report = h.writer.recover(&h.lock).unwrap();
        assert_eq!(report.action, Recovery::RolledBack);
        assert_eq!(state(&h.root), old);
        assert!(h.writer.unfinished().unwrap().is_empty());
    }
}

/// The name of the temporary file for node `i` of the pending transaction.
fn temporary_of(h: &Home, batch: &Changeset, i: usize) -> PathBuf {
    let journal: serde_json::Value =
        serde_json::from_slice(&fs::read(h.journal()).unwrap()).unwrap();
    let id = journal["data"]["receipt"]["id"].as_str().unwrap();
    let name = format!(".continuo-{id}-{i}.tmp");
    batch.changes[i].path.with_file_name(name)
}

/// A temporary file that was not finished goes away whatever became of the file it was for. It
/// is no sign that this one was never written: going back stages the old file the same way.
#[test]
fn an_unfinished_temporary_file_says_nothing_about_the_file_it_was_for() {
    for (step, written) in [("temp", false), ("dirsync", true)] {
        let h = Home::new();
        let batch = h.batch(2);
        let old = state(&h.root);
        interrupt(&h, "node", step, 2)
            .apply(&h.lock, &batch)
            .unwrap_err();
        let second = batch.changes[1].path.clone();
        let temp = temporary_of(&h, &batch, 1);
        fs::write(&temp, b"0").unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0)).unwrap();
        fs::write(&second, THEIRS).unwrap();
        let report = h.writer.recover(&h.lock).unwrap();
        if written {
            let paths = vec![second.clone()];
            assert_eq!(report.action, Recovery::Blocked { paths });
            assert!(temp.symlink_metadata().is_ok());
            fs::write(&second, &old[&second].1).unwrap();
            let report = h.writer.recover(&h.lock).unwrap();
            assert_eq!(report.action, Recovery::RolledBack);
            assert_eq!(state(&h.root), old);
        } else {
            assert_eq!(report.action, Recovery::RolledBack);
            assert_eq!(report.kept, [second.clone()]);
            let mut now = state(&h.root);
            let theirs = now.insert(second.clone(), old[&second].clone()).unwrap();
            assert_eq!(theirs.1, THEIRS);
            assert_eq!(now, old);
        }
        assert!(temp.symlink_metadata().is_err());
    }
}

/// A new directory that somebody else put a file of the batch into stays with that file, and so
/// does the one around it. A file nobody planned still stops the whole batch.
#[test]
fn a_new_directory_stays_with_somebody_elses_file() {
    let h = Home::new();
    let dir = h.root.join("package");
    let lib = dir.join("lib");
    let mut batch = h.batch(1);
    let mode = Some(NodeState::DirMode { mode: 0o755 });
    batch.changes.extend([
        change(dir.clone(), None, mode.clone()),
        change(lib.clone(), None, mode),
        change(dir.join("a.md"), None, file("a")),
        change(lib.join("b.md"), None, file("b")),
    ]);
    let old = state(&h.root);
    let theirs = lib.join("b.md");
    while_creating(&h, ("node", "dirsync", 4), &theirs)
        .apply(&h.lock, &batch)
        .unwrap_err();
    let extra = dir.join("extra.md");
    fs::write(&extra, THEIRS).unwrap();
    let paths = vec![dir.clone()];
    let blocked = h.writer.recover(&h.lock).unwrap();
    assert_eq!(blocked.action, Recovery::Blocked { paths });
    assert!(dir.join("a.md").exists());
    fs::remove_file(&extra).unwrap();
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(report.kept, [theirs.clone(), lib, dir.clone()]);
    assert!(!dir.join("a.md").exists());
    assert_eq!(fs::read(&theirs).unwrap(), THEIRS);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(state(&h.root), old);
}

/// Another program moves `dir` out of the agent's files and leaves an empty one in its place.
fn move_away(dir: &Path) -> impl FnOnce() + 'static {
    let (dir, to) = (dir.to_path_buf(), outside(dir));
    move || {
        fs::rename(&dir, to).unwrap();
        fs::create_dir(dir).unwrap();
    }
}

fn outside(dir: &Path) -> PathBuf {
    let home = dir.ancestors().find(|p| p.ends_with("fake-agent"));
    home.unwrap().parent().unwrap().join("unmanaged")
}

fn bring_back(dir: &Path) {
    fs::remove_dir(dir).unwrap();
    fs::rename(outside(dir), dir).unwrap();
}

/// Recovery names `dir` every time and touches nothing, wherever it is now.
fn unconfirmed(h: &Home, dir: &Path, case: &str) {
    assert!(h.journal().exists(), "{case}");
    let now = (state(&h.root), state(&outside(dir)));
    for _ in 0..2 {
        let report = h.writer.recover(&h.lock).unwrap();
        let paths = vec![dir.to_path_buf()];
        assert_eq!(report.action, Recovery::Blocked { paths }, "{case}");
        assert_eq!(h.writer.displaced().unwrap(), [dir], "{case}");
    }
    assert_eq!((state(&h.root), state(&outside(dir))), now, "{case}");
}

#[test]
fn a_directory_moved_away_while_it_is_written_in_is_reported() {
    for (name, (before, plan)) in WAYS {
        let staged = if name == "to_link" { "link" } else { "chmod" };
        let steps = ["publish", staged, "swap", "rename", "dirsync"];
        let first = if name == "to_link" {
            ("remove", 1)
        } else {
            ("fsync", 1)
        };
        let last = if name == "to_link" {
            ("remove", 4)
        } else {
            ("fsync", 2)
        };
        for (step, hit) in steps.map(|s| (s, 1)).into_iter().chain([first, last]) {
            let case = format!("{name} {step} #{hit}");
            let h = Home::new();
            store(&h.root);
            before(&h.root);
            let old = state(&h.root);
            let skills = h.root.join("skills");
            let error = meanwhile(&h, ("node", step, hit), move_away(&skills))
                .apply(&h.lock, &plan(&h.root))
                .unwrap_err();
            assert_eq!(error.code, "external_change", "{case}");
            unconfirmed(&h, &skills, &case);
            // Nothing new was put where the directory went.
            if [staged, "swap"].contains(&step) {
                let there = fs::symlink_metadata(outside(&skills).join("fold"));
                let link = there.is_ok_and(|meta| meta.is_symlink());
                assert_eq!(link, name == "to_dir" && step == staged, "{case}");
            }
            bring_back(&skills);
            match h.writer.recover(&h.lock).unwrap().action {
                Recovery::RolledBack => assert_eq!(state(&h.root), old, "{case}"),
                // The link was the last node and is in place.
                Recovery::Completed { .. } => {
                    assert!(name == "to_link" && ["rename", "dirsync"].contains(&step));
                    let to = fs::read_link(skills.join("fold")).unwrap();
                    assert_eq!(to, h.root.join("store"));
                }
                other => panic!("{case}: {other:?}"),
            }
        }
    }
}

#[test]
fn a_directory_moved_away_while_going_back_is_reported() {
    for (name, (before, plan)) in WAYS {
        let h = Home::new();
        store(&h.root);
        before(&h.root);
        let old = state(&h.root);
        let skills = h.root.join("skills");
        interrupt(&h, "node", "swap", 1)
            .apply(&h.lock, &plan(&h.root))
            .unwrap_err();
        let error = meanwhile(&h, ("undo", "publish", 1), move_away(&skills))
            .recover(&h.lock)
            .unwrap_err();
        assert_eq!(error.code, "journal_pending", "{name}");
        unconfirmed(&h, &skills, name);
        bring_back(&skills);
        let report = h.writer.recover(&h.lock).unwrap();
        assert_eq!(report.action, Recovery::RolledBack, "{name}");
        assert_eq!(state(&h.root), old, "{name}");
    }
}

/// Between a crash and the next start the directory was replaced by one that looks the same, or
/// that has nothing in it, as before.
#[test]
fn a_replaced_directory_is_not_taken_for_the_one_written_in() {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir(to).unwrap();
        for (path, (mode, bytes)) in state(from) {
            let to = to.join(path.strip_prefix(from).unwrap());
            match bytes.strip_prefix(b"-> ") {
                Some(target) => {
                    let target = std::str::from_utf8(target).unwrap();
                    symlink(target, &to).unwrap();
                    continue;
                }
                None if path.is_dir() => fs::create_dir(&to).unwrap(),
                None => fs::write(&to, bytes).unwrap(),
            }
            fs::set_permissions(&to, fs::Permissions::from_mode(mode)).unwrap();
        }
    }
    let h = Home::new();
    store(&h.root);
    as_dir(&h.root);
    let old = state(&h.root);
    let skills = h.root.join("skills");
    let looks = h.root.join("looks");
    copy(&skills, &looks);
    interrupt(&h, "node", "remove", 2)
        .apply(&h.lock, &to_link(&h.root))
        .unwrap_err();
    fs::rename(&skills, outside(&skills)).unwrap();
    fs::rename(&looks, &skills).unwrap();
    assert_eq!(state(&h.root), old);
    unconfirmed(&h, &skills, "same content");
    // Gone altogether.
    fs::rename(&skills, &looks).unwrap();
    unconfirmed(&h, &skills, "gone");
    fs::rename(outside(&skills), &skills).unwrap();
    fs::remove_dir_all(&looks).unwrap();
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(state(&h.root), old);

    // The parents of a new file were made on the way: what counts is where they were made.
    let there = h.root.join("skills");
    let new = change(there.join("a/b/new.md"), None, file("ours"));
    let mut changes = h.batch(1);
    changes.changes.insert(0, new);
    let old = state(&h.root);
    interrupt(&h, "node", "dirsync", 1)
        .apply(&h.lock, &changes)
        .unwrap_err();
    move_away(&there)();
    unconfirmed(&h, &there, "made on the way");
    bring_back(&there);
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    let mut now = state(&h.root);
    now.retain(|path, _| !path.starts_with(there.join("a")));
    assert_eq!(now, old);
}

/// A new skill, with its directories in the change set or made on the way.
fn new_skill(root: &Path, listed: bool) -> Changeset {
    let fold = root.join("skills/fold");
    let mut changes = vec![
        change(fold.join("SKILL.md"), None, file("ours")),
        change(fold.join("lib/steps.md"), None, file("ours")),
    ];
    if listed {
        let dir = |path: PathBuf| change(path, None, Some(NodeState::DirMode { mode: 0o755 }));
        changes.push(dir(fold.join("lib")));
        changes.push(dir(fold));
    }
    batch_of(changes)
}

/// A directory the write itself made is no different: that it is not there is not "as before"
/// once something was written into it.
#[test]
fn a_directory_it_made_that_is_moved_away_is_reported() {
    for listed in [true, false] {
        let first = if listed { 3 } else { 1 };
        for (step, hit) in [("temp", 1), ("fsync", 2), ("dirsync", first)] {
            let case = format!("listed {listed}, {step} #{hit}");
            let h = Home::new();
            fs::create_dir(h.root.join("skills")).unwrap();
            let old = state(&h.root);
            let fold = h.root.join("skills/fold");
            let went = |h: &Home| {
                let mut now = state(&h.root);
                // Directories nobody listed stay behind, empty.
                now.retain(|path, _| listed || !path.starts_with(&fold));
                assert_eq!(now, old, "{case}");
            };
            let plan = new_skill(&h.root, listed);
            // While it is written in, with an empty one in its place.
            let error = meanwhile(&h, ("node", step, hit), move_away(&fold))
                .apply(&h.lock, &plan)
                .unwrap_err();
            assert_eq!(error.code, "external_change", "{case}");
            unconfirmed(&h, &fold, &case);
            bring_back(&fold);
            let report = h.writer.recover(&h.lock).unwrap();
            assert_eq!(report.action, Recovery::RolledBack, "{case}");
            went(&h);

            // After a crash, with nothing in its place.
            let _ = fs::remove_dir_all(&fold);
            interrupt(&h, "node", step, hit)
                .apply(&h.lock, &plan)
                .unwrap_err();
            fs::rename(&fold, outside(&fold)).unwrap();
            let moved = state(&outside(&fold));
            unconfirmed(&h, &fold, &case);
            assert_eq!(state(&outside(&fold)), moved, "{case}");
            fs::rename(outside(&fold), &fold).unwrap();
            // Going back may stop anywhere too: its own removals are no reason to stay stuck.
            for (step, hit) in [("remove", 1), ("dirsync", 1), ("readback", 2)] {
                let _ = interrupt(&h, "undo", step, hit).recover(&h.lock);
            }
            h.writer.recover(&h.lock).unwrap();
            assert!(!h.journal().exists(), "{case}");
            went(&h);
            let _ = fs::remove_dir_all(&fold);
            assert!(h.writer.apply(&h.lock, &plan).unwrap().is_some());
        }
    }
}

/// A directory that was deleted cannot come back. Without the record of where the write was made,
/// recovery goes by what is at each path: what is missing there and was there before is named.
#[test]
fn without_the_record_a_deleted_directory_is_no_reason_to_stay_stuck() {
    let h = Home::new();
    let skills = h.root.join("skills");
    fs::create_dir(&skills).unwrap();
    fs::write(skills.join("old.md"), "before").unwrap();
    // Nothing was moved anywhere.
    fs::create_dir(outside(&skills)).unwrap();
    let old = state(&h.root);
    let mut plan = new_skill(&h.root, true);
    let edited = change(skills.join("old.md"), file("before"), file("ours"));
    plan.changes.push(edited);
    let aside = |h: &Home| {
        let file = h.writer.places_file().unwrap().unwrap();
        fs::remove_file(file).unwrap();
        assert!(h.writer.displaced().unwrap().is_empty());
    };

    // Only what the write made is gone.
    interrupt(&h, "node", "readback", 5)
        .apply(&h.lock, &plan)
        .unwrap_err();
    assert_eq!(fs::read(skills.join("old.md")).unwrap(), b"ours");
    fs::remove_dir_all(skills.join("fold")).unwrap();
    unconfirmed(&h, &skills.join("fold"), "made");
    aside(&h);
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(state(&h.root), old);

    // So is a file that was there before.
    interrupt(&h, "node", "readback", 5)
        .apply(&h.lock, &plan)
        .unwrap_err();
    fs::remove_dir_all(&skills).unwrap();
    unconfirmed(&h, &skills, "both");
    aside(&h);
    let paths = vec![skills.join("old.md")];
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::Blocked { paths });
    fs::create_dir(&skills).unwrap();
    fs::write(skills.join("old.md"), "before").unwrap();
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::RolledBack);
    assert_eq!(state(&h.root), old);
    assert!(h.writer.apply(&h.lock, &plan).unwrap().is_some());
}

/// The `data` of one of the writer's files, and the file with other data.
fn data(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    let (_, data) = text.split_once(r#","data":"#).unwrap();
    data.strip_suffix('}').unwrap().to_owned()
}

fn write_data(path: &Path, data: &str) {
    let digest = sha256_hex(data.as_bytes());
    fs::write(path, format!(r#"{{"digest":"{digest}","data":{data}}}"#)).unwrap();
}

/// Rewrites where the record next to the journal says it wrote, as another start of this computer
/// left it.
fn rewrite(h: &Home, edit: impl Fn(&mut serde_json::Value)) {
    let file = h.writer.places_file().unwrap().unwrap();
    let mut recorded: serde_json::Value = serde_json::from_str(&data(&file)).unwrap();
    edit(&mut recorded["places"]);
    // Its digest is over the fields in the order of the record.
    let (journal, places) = (&recorded["journal"], &recorded["places"]);
    write_data(
        &file,
        &format!(r#"{{"journal":{journal},"places":{places}}}"#),
    );
}

#[test]
fn a_journal_is_read_after_a_restart_and_from_an_earlier_version() {
    let stopped = || {
        let h = Home::new();
        store(&h.root);
        as_dir(&h.root);
        let old = state(&h.root);
        interrupt(&h, "node", "swap", 1)
            .apply(&h.lock, &to_link(&h.root))
            .unwrap_err();
        (h, old)
    };
    let back = |h: &Home, old| {
        let report = h.writer.recover(&h.lock).unwrap();
        assert_eq!(report.action, Recovery::RolledBack);
        assert_eq!(state(&h.root), old);
    };
    // The same volume may get another device number each time it is mounted.
    let (h, old) = stopped();
    let renumber = |places: &mut serde_json::Value, by: i64| {
        for dir in places["dirs"].as_object_mut().unwrap().values_mut() {
            dir["dev"] = (dir["dev"].as_i64().unwrap() + by).into();
        }
    };
    rewrite(&h, |places| {
        places["device"] = (places["device"].as_i64().unwrap() + 7).into();
        renumber(places, 7);
    });
    back(&h, old);
    // Only that directory is on another one.
    let (h, old) = stopped();
    let move_dev = |by: i64| rewrite(&h, |places| renumber(places, by));
    move_dev(7);
    let paths = vec![h.root.join("skills")];
    let report = h.writer.recover(&h.lock).unwrap();
    assert_eq!(report.action, Recovery::Blocked { paths });
    move_dev(-7);
    back(&h, old);
    // An earlier version had that in the journal itself, and one before it nowhere.
    for said in [true, false] {
        let (h, old) = stopped();
        let file = h.writer.places_file().unwrap().unwrap();
        if said {
            let recorded = data(&file);
            let (_, places) = recorded.split_once(r#","places":"#).unwrap();
            let places = places.strip_suffix('}').unwrap();
            let journal = data(&h.journal());
            let journal = journal.strip_suffix('}').unwrap();
            write_data(&h.journal(), &format!(r#"{journal},"places":{places}}}"#));
        }
        fs::remove_file(file).unwrap();
        assert_eq!(h.writer.places_file().unwrap(), None);
        let skills = h.root.join("skills");
        fs::rename(&skills, outside(&skills)).unwrap();
        let moved = h.writer.displaced().unwrap();
        assert_eq!(moved, if said { vec![skills.clone()] } else { vec![] });
        fs::rename(outside(&skills), &skills).unwrap();
        back(&h, old);
    }
}

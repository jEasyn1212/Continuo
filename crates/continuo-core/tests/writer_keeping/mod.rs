//! A process that ends at any step of a write, and somebody who changes the files before
//! Continuo runs again: the person says so, what was written goes back, what was changed stays.
//! What a preview says beforehand is what comes out.
use super::writer_swap::{state, store, WAYS};
use super::*;
use continuo_core::v2::writer::Found;
use std::collections::BTreeSet;

const CHILD: &str = "CONTINUO_KEEPING_CHILD";
const WAY: &str = "CONTINUO_KEEPING_WAY";
const STEP: &str = "CONTINUO_KEEPING_STEP";
const THEIRS: &str = "somebody else's";

fn some_files(root: &Path) {
    fs::write(root.join("changed"), "old").unwrap();
    fs::write(root.join("removed"), "gone soon").unwrap();
    fs::write(root.join("only owned"), "stays").unwrap();
}

fn plain(root: &Path) -> Changeset {
    let new = root.join("new");
    batch_of(vec![
        change(root.join("changed"), file("old"), file("new")),
        change(new.clone(), None, Some(NodeState::Dir)),
        change(new.join("inside"), None, file("made")),
        change(root.join("only owned"), file("stays"), file("stays")),
        change(root.join("removed"), file("gone soon"), None),
    ])
}

type Way = (fn(&Path), fn(&Path) -> Changeset);

fn ways() -> Vec<(&'static str, Way)> {
    let mut out: Vec<(&str, Way)> = vec![("plain", (some_files, plain))];
    out.extend(WAYS);
    out
}

/// What somebody does to the files of `changes`: which paths they changed.
type Act = fn(&Changeset) -> Vec<PathBuf>;

fn real(path: &Path) -> Option<fs::Metadata> {
    let linked = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink());
    // Only what is in the agent's directory: the ones above may be links (`/var` on macOS).
    let inside = |p: &&Path| p.ancestors().skip(1).any(|dir| dir.ends_with("fake-agent"));
    if path.ancestors().skip(1).take_while(inside).any(linked) {
        return None;
    }
    fs::symlink_metadata(path).ok()
}

const ACTS: [(&str, Act); 4] = [
    ("the first file", |changes| {
        let mut paths = changes.changes.iter().map(|c| c.path.clone());
        let found = paths.find(|p| real(p).is_some_and(|m| m.is_file()));
        found.iter().for_each(|p| fs::write(p, THEIRS).unwrap());
        found.into_iter().collect()
    }),
    ("the last file", |changes| {
        let mut paths = changes.changes.iter().rev().map(|c| c.path.clone());
        let found = paths.find(|p| real(p).is_some_and(|m| m.is_file()));
        found.iter().for_each(|p| fs::write(p, THEIRS).unwrap());
        found.into_iter().collect()
    }),
    ("a file more in every directory", |changes| {
        let paths = changes.changes.iter().map(|c| c.path.clone());
        let dirs = paths.filter(|p| real(p).is_some_and(|m| m.is_dir()));
        let more: Vec<PathBuf> = dirs.map(|dir| dir.join("more")).collect();
        more.iter().for_each(|p| fs::write(p, THEIRS).unwrap());
        more
    }),
    ("a file where nothing is", |changes| {
        let mut paths = changes.changes.iter().map(|c| c.path.clone());
        let found = paths
            .find(|p| real(p).is_none() && real(p.parent().unwrap()).is_some_and(|m| m.is_dir()));
        found.iter().for_each(|p| fs::write(p, THEIRS).unwrap());
        found.into_iter().collect()
    }),
];

#[test]
fn whatever_stopped_and_whoever_came_between_it_can_be_settled() {
    thread_local!(static LEFT: Cell<usize> = const { Cell::new(0) });
    if let Some(home) = std::env::var_os(CHILD) {
        let home = PathBuf::from(home);
        let paths = LocalPaths::for_home(&home);
        let lock = TxLock::acquire(&guard(&home), &paths).unwrap();
        LEFT.set(std::env::var(STEP).unwrap().parse().unwrap());
        let writer = Writer::new(&paths).with_fault(|phase, step| {
            // Every step of the agent's files; of Continuo's own, where recovery decides anew.
            let own = ["readback", "temp", "remove"].contains(&step);
            if !(phase == "node" || own && phase != "backup") {
                return false;
            }
            LEFT.set(LEFT.get() - 1);
            if LEFT.get() == 0 {
                std::process::exit(42);
            }
            false
        });
        let way = std::env::var(WAY).unwrap();
        let (_, (_, plan)) = (ways().into_iter().find(|(name, _)| *name == way)).unwrap();
        let plan = plan(&home.join("fake-agent"));
        writer.apply(&lock, &plan).unwrap();
        std::process::exit(0);
    }

    // SAFETY: umask only sets the process file-creation mask.
    unsafe { libc::umask(0o022) };
    let mut blocked = 0;
    for (name, (before, plan)) in ways() {
        for (what, act) in ACTS {
            for step in 1.. {
                let home = tempfile::tempdir().unwrap();
                let root = home.path().join("fake-agent");
                fs::create_dir(&root).unwrap();
                store(&root);
                before(&root);
                let old = state(&root);
                let changes = plan(&root);
                let status = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "--nocapture"])
                    .arg("writer_keeping::whatever_stopped_and_whoever_came_between_it_can_be_settled")
                    .env("HOME", home.path())
                    .env(CHILD, home.path())
                    .env(WAY, name)
                    .env(STEP, step.to_string())
                    .stdout(std::process::Stdio::null())
                    .status()
                    .unwrap();
                if status.success() {
                    break;
                }
                assert_eq!(status.code(), Some(42));
                let case = format!("{name}, step {step}, {what}");
                let theirs = act(&changes);

                let paths = LocalPaths::for_home(home.path());
                let guard = guard(home.path());
                let lock = TxLock::acquire(&guard, &paths).unwrap();
                let writer = Writer::new(&paths);
                let now = state(&root);
                let Some(seen) = writer.unfinished(&guard).unwrap() else {
                    assert_eq!(writer.recover(&lock).unwrap().action, Recovery::None);
                    continue;
                };
                assert_eq!(state(&root), now, "{case}: looking changes nothing");
                let managed: BTreeSet<&Path> =
                    changes.changes.iter().map(|c| c.path.as_path()).collect();
                let on_disk = |path: &Path| {
                    Ok(real(path).map(|meta| {
                        let mode = meta.permissions().mode() & 0o7777;
                        match (meta.is_dir(), meta.is_symlink()) {
                            (true, _) => NodeState::DirMode { mode },
                            (_, true) => NodeState::Symlink {
                                target: fs::read_link(path).unwrap(),
                            },
                            _ => NodeState::file_mode(fs::read(path).unwrap(), mode),
                        }
                    }))
                };
                let expected: Vec<Option<NodeState>> = (managed.iter())
                    .map(|path| seen.read(&managed, path, on_disk).unwrap())
                    .collect();

                // Recovery alone stops, as often as it is tried, when somebody came between.
                let report = writer.recover(&lock).unwrap();
                let waits = matches!(report.action, Recovery::Blocked { .. });
                assert_eq!(waits, !seen.unknown.is_empty(), "{case}");
                let kept = match waits {
                    true => {
                        blocked += 1;
                        assert_eq!(state(&root), now, "{case}");
                        writer.recover_keeping(&lock).unwrap().kept
                    }
                    // What it certainly had not come to stays without asking.
                    false => report.kept,
                };
                let after = state(&root);
                assert!(!writer.dir().join("journal.json").exists(), "{case}");
                writer.settled().unwrap();
                for path in &theirs {
                    assert_eq!(after[path].1, THEIRS.as_bytes(), "{case}: {path:?}");
                }
                if !seen.complete {
                    for (path, expected) in managed.iter().zip(expected) {
                        assert_eq!(on_disk(path).unwrap(), expected, "{case}: {path:?}");
                        let stays = kept.iter().any(|k| path.starts_with(k));
                        assert!(
                            stays || after.get(*path) == old.get(*path),
                            "{case}: {path:?}"
                        );
                    }
                }
                let scratch = |p: &&PathBuf| p.to_str().unwrap().contains(".continuo-");
                assert_eq!(after.keys().find(scratch), None, "{case}");
                for (path, found) in &seen.nodes {
                    let changed = *found == Found::Changed;
                    let stays = kept.iter().any(|k| path.starts_with(k));
                    assert_eq!(changed, stays, "{case}: {path:?}");
                }
                // The next write is an ordinary one again.
                let note = root.join("after");
                let next = batch_of(vec![change(note, None, file("next"))]);
                writer.apply(&lock, &next).unwrap().unwrap();
            }
        }
    }
    assert!(blocked > 50, "{blocked}");
}

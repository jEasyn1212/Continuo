//! Somebody else is at work while a transaction runs. What they put where Continuo found
//! nothing is never replaced, forwards or while going back.
use super::writer_swap::{as_dir, as_link, state, store, to_dir, to_link};
use super::*;
use std::cell::RefCell;

thread_local! {
    /// Where the other program acts, and at which write step, counting its repeats.
    static OTHER: RefCell<(PathBuf, &'static str, &'static str, usize)> = RefCell::default();
}

const THEIRS: &[u8] = b"somebody else's";

/// A writer during whose `hit`-th `step` of `phase` another program creates a file at `path`.
fn while_creating(
    h: &Home,
    (phase, step, hit): (&'static str, &'static str, usize),
    path: &Path,
) -> Writer {
    OTHER.set((path.to_path_buf(), phase, step, hit));
    h.writer.clone().with_fault(|phase, step| {
        OTHER.with_borrow_mut(|(path, p, s, hit)| {
            if (phase, step) == (*p, *s) && *hit > 0 {
                *hit -= 1;
                if *hit == 0 {
                    fs::write(&*path, THEIRS).unwrap();
                }
            }
        });
        false
    })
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

type Way = (fn(&Path), fn(&Path) -> Changeset);

#[test]
fn what_appears_between_the_halves_of_a_swap_stays() {
    let ways: [(&str, Way); 2] = [
        ("to_link", (as_dir, to_link)),
        ("to_dir", (as_link, to_dir)),
    ];
    for (name, (before, plan)) in ways {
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
        assert_eq!(error.code, "external_change", "{name}");
        kept(&h, &fold, &old, &format!("{name} undone"));
    }
}

#[test]
fn what_appears_where_a_new_node_goes_stays() {
    let link = NodeState::Symlink {
        target: "missing".into(),
    };
    // Directories are written first, everything else after the file of the batch.
    for (name, node, hit) in [
        ("file", NodeState::file("ours"), 2),
        ("link", link, 2),
        ("directory", NodeState::DirMode { mode: 0o700 }, 1),
        ("plain directory", NodeState::Dir, 1),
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
        kept(&h, &path, &old, name);
    }
}

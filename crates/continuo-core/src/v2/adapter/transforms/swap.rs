//! A directory and a link taking each other's place at an install path (a skill that was linked
//! is now installed as a copy, or the other way round).
//!
//! The writer refuses such a change unless it was checked here: only a link this machine
//! recorded and nobody edited becomes a directory, and only a directory whose every node this
//! machine recorded, byte for byte, becomes a link. The directory side then carries its exact
//! permissions, and what it held is listed as ordinary removals, so the writer backs every node
//! up, can stop anywhere and can put all of it back.
use crate::{
    v2::{
        adapter::host::MaterializeView,
        contract::{
            api::{KeptFile, KeptReason},
            Changeset, FileChange, Fragment, NodeState, Ownership,
        },
        secrets::sealed,
    },
    Result,
};
use std::path::{Path, PathBuf};

/// Permissions of the directory that replaces a link: only its owner reads the copy.
const COPY_MODE: u32 = 0o700;

/// `node` is exactly what this machine recorded as its own whole node at `path`.
pub fn owns(owned: &Ownership, path: &Path, node: &NodeState) -> bool {
    owned.get(path).is_some_and(|fragments| {
        fragments
            .iter()
            .any(|f| f.locator.is_none() && f.sha256.as_ref() == Some(&node.sha256()))
    })
}

/// The whole node Continuo recorded at `path`, if it still has one there.
pub fn whole<'a>(owned: &'a Ownership, path: &Path) -> Option<&'a Fragment> {
    let recorded = owned.get(path)?;
    recorded
        .iter()
        .find(|f| f.locator.is_none() && f.sha256.is_some())
}

/// [`owns`], also when another program gave other users permissions on it: that is no edit of
/// the person's (`sealed`).
pub fn intact(owned: &Ownership, path: &Path, node: &NodeState) -> bool {
    owns(owned, path, node)
        || whole(owned, path)
            .and_then(|f| f.sha256.as_deref())
            .is_some_and(|sha| sealed::widened(node, sha))
}

/// What stands below `dir` that is not as Continuo wrote it. A folder it did not write is
/// named without what it holds.
pub fn strangers(
    view: &MaterializeView<'_>,
    dir: &Path,
    owned: &Ownership,
) -> Result<Vec<KeptFile>> {
    let mut out = Vec::new();
    for name in view.list(dir)? {
        let path = dir.join(name);
        // A special file, or one the view refuses to read, is not ours either.
        match view.node(&path) {
            Ok(Some(node)) if intact(owned, &path, &node) => {
                if node.is_dir() {
                    out.extend(strangers(view, &path, owned)?);
                }
            }
            Ok(None) => {}
            _ => {
                let reason = match whole(owned, &path) {
                    Some(_) => KeptReason::Edited,
                    None => KeptReason::Foreign,
                };
                out.push(KeptFile { path, reason });
            }
        }
    }
    Ok(out)
}

/// Complete every swap in `changes` that this machine may make, and return the nodes that stand
/// in the way of the others: something in a directory to be replaced that Continuo did not
/// write, or that changed since. When any is returned nothing may be written. A directory or
/// link without a record is left as it is, for `check_owned` and the effects to refuse.
pub fn complete(
    changes: &mut Changeset,
    view: &MaterializeView<'_>,
    owned: &Ownership,
) -> Result<Vec<PathBuf>> {
    let mut out = Vec::with_capacity(changes.changes.len());
    let mut blocking = Vec::new();
    for mut c in std::mem::take(&mut changes.changes) {
        if !c.swaps_kind() || !c.before.as_ref().is_some_and(|b| owns(owned, &c.path, b)) {
            out.push(c);
            continue;
        }
        let mut removed = Vec::new();
        match (&c.before, &c.after) {
            (Some(NodeState::Symlink { .. }), Some(after)) if after.is_dir() => {
                c.after = Some(NodeState::DirMode { mode: COPY_MODE });
            }
            (Some(before), Some(NodeState::Symlink { .. })) if before.is_dir() => {
                c.before = view.node(&c.path)?;
                empty(view, &c.path, owned, &mut removed, &mut blocking)?;
            }
            _ => {}
        }
        out.push(c);
        out.append(&mut removed);
    }
    changes.changes = out;
    Ok(blocking)
}

/// Remove everything below `dir`, or name what this machine does not own.
fn empty(
    view: &MaterializeView<'_>,
    dir: &Path,
    owned: &Ownership,
    removed: &mut Vec<FileChange>,
    blocking: &mut Vec<PathBuf>,
) -> Result<()> {
    for name in view.list(dir)? {
        let path = dir.join(name);
        // A special file, or one the view refuses to read, is not ours either.
        let node = match view.node(&path) {
            Ok(Some(node)) if owns(owned, &path, &node) => node,
            Ok(None) => continue,
            _ => {
                blocking.push(path);
                continue;
            }
        };
        if node.is_dir() {
            empty(view, &path, owned, removed, blocking)?;
        }
        let readers = owned
            .get(&path)
            .into_iter()
            .flatten()
            .flat_map(|f| f.readers.iter().cloned())
            .collect();
        removed.push(FileChange {
            path,
            before: Some(node),
            after: None,
            fragments: vec![Fragment {
                locator: None,
                sources: Vec::new(),
                readers,
                sha256: None,
            }],
        });
    }
    Ok(())
}

/// `path` goes away with a directory that `changes` replaces by a link: the swap reports it.
pub(super) fn replaced_with(changes: &Changeset, path: &Path) -> bool {
    changes.changes.iter().any(|c| {
        c.checked_swap()
            && matches!(c.after, Some(NodeState::Symlink { .. }))
            && path != c.path
            && path.starts_with(&c.path)
    })
}

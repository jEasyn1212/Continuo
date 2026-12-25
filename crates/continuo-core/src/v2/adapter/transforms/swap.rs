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
            plan::dir_mode_changed,
            Changeset, EntryKind, FileChange, Fragment, NodeState, Ownership, Receipt,
        },
        secrets::sealed,
    },
    Result,
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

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

/// The whole `node` at `path` is as Continuo made it: what is on record or, where the person no
/// longer has it managed, what a receipt says was written there.
pub fn made(owned: &Ownership, path: &Path, node: &NodeState, receipts: &[Receipt]) -> bool {
    let Some(recorded) = owned.get(path) else {
        return false;
    };
    let sha256 = node.sha256();
    let mut live = recorded.iter().filter(|f| f.locator.is_none());
    if let Some(live) = live.find_map(|f| f.sha256.as_ref()) {
        return *live == sha256;
    }
    // Nothing may be left of the record but that there was one. The last write says whose it is
    // then: one that gave the agent's own back did not record it as Continuo's, and what is there
    // since is the person's, whatever it leads to.
    let whole = |f: &Fragment| f.locator.is_none() && f.sha256.as_ref() == Some(&sha256);
    let mut entries = receipts.iter().rev().flat_map(|r| &r.entries);
    let last = entries.find(|e| e.written && e.path == path);
    last.is_some_and(|e| e.after.as_ref() == Some(&sha256) && e.fragments.iter().any(whole))
}

/// The whole node Continuo recorded at `path`, if it still has one there.
pub fn whole<'a>(owned: &'a Ownership, path: &Path) -> Option<&'a Fragment> {
    let recorded = owned.get(path)?;
    recorded
        .iter()
        .find(|f| f.locator.is_none() && f.sha256.is_some())
}

/// What Continuo recorded at `path` may be a link it made: only the folder of a skill ever is.
pub fn linked(owned: &Ownership, path: &Path) -> bool {
    let alone = path.parent().and_then(|p| whole(owned, p)).is_none();
    alone
        && whole(owned, path).is_some_and(|f| {
            f.sources.iter().any(|s| s.kind == EntryKind::Skill)
                && f.sha256.as_deref() != Some(&NodeState::Dir.sha256())
        })
}

/// [`owns`], also when another program gave other users permissions on it: that is no edit of
/// the person's (`sealed`).
pub fn intact(owned: &Ownership, path: &Path, node: &NodeState) -> bool {
    owns(owned, path, node)
        || whole(owned, path)
            .and_then(|f| f.sha256.as_deref())
            .is_some_and(|sha| sealed::widened(node, sha))
}

/// [`owns`], and nobody gave a directory other permissions since. Asked before one goes away:
/// the permissions a person gave it are theirs, like an edit of a file.
pub fn untouched(owned: &Ownership, path: &Path, node: &NodeState) -> bool {
    let whole = |f: &&Fragment| f.locator.is_none();
    owns(owned, path, node)
        && !(owned.get(path).into_iter().flatten())
            .filter(whole)
            .any(|f| dir_mode_changed(Some(node), f.mode))
}

/// What Finder leaves in every folder somebody opened: a regular file of exactly this name. It
/// is nobody's work, so it never keeps a folder here, and it goes with the folder.
pub fn litter(path: &Path, node: &NodeState) -> bool {
    matches!(node, NodeState::File { .. }) && path.file_name().is_some_and(|n| n == ".DS_Store")
}

/// `change` takes [`litter`] away with its folder, or puts it back: not worth a line anywhere.
/// A file of that name somebody renders is no litter.
pub fn swept(change: &FileChange) -> bool {
    let node = match (&change.before, &change.after) {
        (Some(node), None) | (None, Some(node)) => node,
        _ => return false,
    };
    litter(&change.path, node) && change.fragments.iter().all(|f| f.sha256.is_none())
}

/// The [`litter`] that is all that would stay among `children` of a folder once what `goes`
/// went; `None` when anything else stays. `read` answers nothing for a node that may not go.
pub fn only_litter(
    children: impl IntoIterator<Item = PathBuf>,
    goes: impl Fn(&Path) -> bool,
    read: impl Fn(&Path) -> Result<Option<NodeState>>,
) -> Option<Vec<(PathBuf, NodeState)>> {
    let mut out = Vec::new();
    for path in children.into_iter().filter(|path| !goes(path)) {
        match read(&path) {
            Ok(Some(node)) if litter(&path, &node) => out.push((path, node)),
            // Also one that cannot be read: it is somebody's.
            _ => return None,
        }
    }
    Some(out)
}

/// The folders `changes` gives back to what was there before Continuo take [`litter`] along.
pub fn sweep(
    changes: &mut Vec<FileChange>,
    read: impl Fn(&Path) -> Result<Option<NodeState>>,
) -> Result<()> {
    let names = |folder: &Path| {
        let names = fs::read_dir(folder)?;
        names.map(|entry| Ok(entry?.path())).collect()
    };
    sweep_among(changes, names, read)
}

/// [`sweep`], where `names` says what a folder holds.
pub fn sweep_among(
    changes: &mut Vec<FileChange>,
    names: impl Fn(&Path) -> Result<BTreeSet<PathBuf>>,
    read: impl Fn(&Path) -> Result<Option<NodeState>>,
) -> Result<()> {
    let is_dir = |node: &Option<NodeState>| node.as_ref().is_some_and(NodeState::is_dir);
    let mut found = Vec::new();
    for folder in changes
        .iter()
        .filter(|c| is_dir(&c.before) && !is_dir(&c.after))
    {
        let goes = |path: &Path| removes(changes, path);
        found.extend(only_litter(names(&folder.path)?, goes, &read).unwrap_or_default());
    }
    changes.extend(found.into_iter().map(|(path, node)| FileChange {
        path,
        before: Some(node),
        after: None,
        fragments: Vec::new(),
    }));
    Ok(())
}

/// One of `changes` takes the node at `path` away.
pub fn removes(changes: &[FileChange], path: &Path) -> bool {
    changes
        .iter()
        .any(|c| c.path == path && c.before.is_some() && c.after.is_none())
}

/// `node` goes away with the directory it is in.
pub fn gone(path: PathBuf, node: NodeState, readers: Vec<String>) -> FileChange {
    FileChange {
        path,
        before: Some(node),
        after: None,
        fragments: vec![Fragment {
            locator: None,
            sources: Vec::new(),
            readers,
            sha256: None,
            mode: None,
        }],
    }
}

/// What stands below `dir` that is not as Continuo wrote it, except [`litter`]. A folder it did
/// not write is named without what it holds.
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
            Ok(Some(node)) if litter(&path, &node) => {}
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
/// write, or that changed since, or the directory itself when its permissions did. When any is
/// returned nothing may be written. A directory or link without a record is left as it is, for
/// `check_owned` and the effects to refuse.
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
                if !(c.before.as_ref()).is_some_and(|dir| untouched(owned, &c.path, dir)) {
                    blocking.push(c.path.clone());
                }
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

/// Remove everything below `dir`, or name what this machine does not own. [`litter`] is in
/// nobody's way.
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
            Ok(Some(node)) if untouched(owned, &path, &node) || litter(&path, &node) => node,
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
        removed.push(gone(path, node, readers));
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

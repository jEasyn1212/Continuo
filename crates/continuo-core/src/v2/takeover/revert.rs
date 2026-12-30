//! Giving a takeover back as one batch (`local.takeover_revert`), and finishing a revert that
//! stopped as `"退回未完成"`.
//!
//! Every file of the batch is judged by its bytes now, not by what an earlier attempt meant to
//! do: still as the takeover left it (restored now), back as it was before the takeover
//! (nothing to do), or neither. A file that is neither is never overwritten by itself: the person
//! puts it back, names it in `keep` to leave it as it is and restore the rest, or names it in
//! `restore` to have the earlier content back, with what it holds now in the writer's backup.
//! Both lists are part of what is confirmed. What cannot be written now waits in the same way
//! ([`aside`]). An attempt that fails is undone completely, so the batch stays what it
//! was and can be tried again. The permanent backup is never removed.
//!
//! The landings it gives back are on record before anything is written ([`store::GivenBack`]):
//! from then on only the person writes there again.
use super::*;
use crate::v2::{
    adapter::{
        host::{self, stuck},
        onlookers::alters,
    },
    effective::{held, Loaded},
    secrets::{grants, sealed::Confidential},
    sync::graded,
    writer::{refused_node, Found},
};
use aside::{cannot_write, words, Aside};
use std::{collections::BTreeMap, path::Component};

/// A link of the person's own that led into the active worktree, and the held copy it is put
/// back leading to: the worktree follows the library again after a revert, and the content must
/// stay what it was before the takeover.
struct Fixed {
    link: PathBuf,
    /// The link as it was before the takeover.
    original: Option<NodeState>,
    copy: held::Copy,
    edited: Option<EditedCopy>,
}

impl Fixed {
    /// Its copy was edited, and nobody said which content the link is to show.
    fn undecided(&self) -> bool {
        self.edited.as_ref().is_some_and(|e| e.choice.is_none())
    }
}

/// `path` without `.` and `..`, by its text alone.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// What a revert would do to one batch now. Holds raw bytes: no `Debug`, never serialized.
pub(super) struct RevertPlan {
    /// Native files, released ownership and the effective ledger.
    changes: Changeset,
    /// Back at their bytes before the takeover without this revert.
    restored: Vec<PathBuf>,
    /// Neither as the takeover left them nor as they were before it.
    inconsistent: Vec<PathBuf>,
    /// Left as they are: `keep`, and directories that still hold something.
    left: BTreeSet<PathBuf>,
    /// Those of `inconsistent` that cannot be written now.
    unwritable: Vec<Unwritable>,
    /// Of `inconsistent`, files the earlier content can take the place of.
    restorable: Vec<PathBuf>,
    /// Those the person wants it for.
    replaced: BTreeSet<PathBuf>,
    /// `inconsistent` without `keep` and `replaced`: the revert cannot run.
    open: Vec<PathBuf>,
    /// Active worktree commit now and after the revert.
    from: Option<String>,
    to: Option<String>,
}

impl RevertPlan {
    /// Of `open`, what waits only because it cannot be written.
    fn stuck(&self) -> Vec<&Unwritable> {
        let open = |u: &&Unwritable| self.open.contains(&u.path);
        self.unwritable.iter().filter(open).collect()
    }
}

fn is_dir(node: &Option<NodeState>) -> bool {
    node.as_ref().is_some_and(NodeState::is_dir)
}

fn listed(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    paths
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// What is in the directory `path`.
fn names(path: &Path) -> Result<BTreeSet<PathBuf>> {
    std::fs::read_dir(path)?.map(|e| Ok(e?.path())).collect()
}

/// A directory to remove, or to turn back into a link, that still holds a node this plan does
/// not remove.
fn occupied(
    changes: &[FileChange],
    children: &dyn Fn(&Path) -> Result<BTreeSet<PathBuf>>,
) -> Result<Option<usize>> {
    let removing: BTreeSet<&Path> = changes
        .iter()
        .filter(|c| c.before.is_some() && c.after.is_none())
        .map(|c| c.path.as_path())
        .collect();
    for (at, change) in changes.iter().enumerate() {
        if !is_dir(&change.before) || is_dir(&change.after) {
            continue;
        }
        let held = children(&change.path)?;
        if held.iter().any(|child| !removing.contains(child.as_path())) {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

impl Takeover<'_> {
    /// The writer receipt of the batch's native transaction. `None` when a failed takeover
    /// never completed one, so nothing it wrote is live.
    fn batch_receipt(&self, backup: &store::TakeoverBackup) -> Result<Option<Receipt>> {
        if let Some(id) = &backup.receipt_id {
            return Ok(Some(self.writer.receipt(id)?.ok_or_else(|| {
                Code::NotFound.err("the takeover receipt is missing")
            })?));
        }
        let own = |s: &Switch| Some(&s.id) == backup.switch_id.as_ref();
        let switch = match (self.writer.switch_pending()?.filter(own), &backup.switch_id) {
            (None, Some(id)) => self.writer.switch_receipt(id)?.map(|r| r.switch),
            (switch, _) => switch,
        };
        match switch {
            Some(switch) => self.completed(&switch),
            None => Ok(None),
        }
    }

    /// The receipt that proves the native transaction of `switch` completed.
    fn completed(&self, switch: &Switch) -> Result<Option<Receipt>> {
        Ok(self
            .writer
            .receipts()?
            .into_iter()
            .skip(switch.receipts_before)
            .find(|r| r.changeset == switch.changeset))
    }

    /// [`Self::completed`], unless what it wrote was taken back since.
    pub(super) fn standing(&self, switch: &Switch) -> Result<Option<Receipt>> {
        fn taken_back(all: &[Receipt], id: &str) -> bool {
            all.iter()
                .any(|r| r.reverts.as_deref() == Some(id) && !taken_back(all, &r.id))
        }
        let Some(receipt) = self.completed(switch)? else {
            return Ok(None);
        };
        let all = self.writer.receipts()?;
        Ok((!taken_back(&all, &receipt.id)).then_some(receipt))
    }

    /// Clear the journal an earlier attempt left, as its receipt has it when there is one.
    fn close_earlier(&self, lock: &TxLock, old: &Switch) -> Result<()> {
        let outcome = match self.writer.switch_receipt(&old.id)? {
            Some(told) => told.outcome,
            None if self.standing(old)?.is_some() => SwitchOutcome::Completed,
            None => SwitchOutcome::RolledBack,
        };
        self.writer.finish_switch(lock, old, outcome, self.now)?;
        Ok(())
    }

    /// The ledger as it was before the takeover, from the writer's own backups.
    fn earlier_ledger(&self, backup: &store::TakeoverBackup) -> Result<Option<NodeState>> {
        let path = Ledger::path(self.paths);
        if backup.ledger_before.is_none() {
            return Ok(None);
        }
        for receipt in self.writer.receipts()?.iter().rev() {
            if receipt
                .entries
                .iter()
                .any(|e| e.written && e.path == path && e.before == backup.ledger_before)
            {
                return self.writer.backed_up(&receipt.id, &path);
            }
        }
        Err(Code::NotFound.err("the effective ledger before the takeover has no backup"))
    }

    /// Landings that giving `backup` back takes out of Continuo's hands: those of the batch that
    /// no other takeover in force covers.
    fn gives_back(&self, state: &TakeoverState, backup: &store::TakeoverBackup) -> Vec<String> {
        let mut targets: BTreeSet<&String> = match state.batch(&backup.batch_id) {
            Some(batch) => batch.targets.iter().collect(),
            None => backup.nodes.iter().flat_map(|n| &n.targets).collect(),
        };
        for other in &state.batches {
            if other.batch_id != backup.batch_id && other.status == BatchStatus::Active {
                for target in &other.targets {
                    targets.remove(target);
                }
            }
        }
        targets.into_iter().cloned().collect()
    }

    /// The backup of a batch as a revert restores it: links that led into the active worktree
    /// lead to held copies ([`Fixed`]). Never saved.
    fn to_restore(&self, batch_id: &str) -> Result<(store::TakeoverBackup, Vec<Fixed>)> {
        let mut backup = store::load_backup(self.paths, batch_id)?
            .ok_or_else(|| Code::NotFound.err("permanent takeover backup not found"))?;
        let Some(commit) = backup.worktree_commit_before.clone() else {
            return Ok((backup, Vec::new()));
        };
        let before: BTreeMap<PathBuf, Option<PathBuf>> = backup
            .nodes
            .iter()
            .map(|n| match &n.before {
                Some(NodeState::Symlink { target }) => (n.path.clone(), Some(target.clone())),
                _ => (n.path.clone(), None),
            })
            .collect();
        let mut choices = self.hooks.copies();
        let mut fixed = Vec::new();
        for node in &mut backup.nodes {
            // Continuo's own link follows the ledger, which the round after the revert serves.
            let own = backup.ownership_before.get(&node.path);
            if own.is_some_and(|f| !f.is_empty()) {
                continue;
            }
            let Some(at) = self.in_worktree(&before, &node.path) else {
                continue;
            };
            // A link that led nowhere had no content to keep.
            let Some(found) = held::anything(self.paths, self.staging, &commit, &at)? else {
                continue;
            };
            let mut copy = found.copy;
            let edited = found.edited.map(|e| EditedCopy {
                link: node.path.clone(),
                copy: e.path,
                files: e.files,
                choice: choices.remove(&node.path),
            });
            if let Some(e) = &edited {
                if e.choice == Some(CopyChoice::Edited) {
                    copy = held::Copy {
                        path: e.copy.clone(),
                        changes: Vec::new(),
                    };
                }
            }
            let to = NodeState::Symlink {
                target: copy.path.clone(),
            };
            fixed.push(Fixed {
                link: node.path.clone(),
                original: node.before.replace(to),
                copy,
                edited,
            });
        }
        if !choices.is_empty() {
            return Err(Code::InvalidParams
                .err("copies may only name links the revert preview lists in edited_copies")
                .details(serde_json::json!({"paths": choices.keys().collect::<Vec<_>>()})));
        }
        Ok((backup, fixed))
    }

    /// Files of `backup` an interrupted write has put back as they were before the takeover.
    fn back_already(&self, backup: &store::TakeoverBackup) -> Result<BTreeSet<PathBuf>> {
        let Some(halfway) = self.writer.unfinished(self.guard)? else {
            return Ok(BTreeSet::new());
        };
        let known = verify::managed(&backup.nodes);
        let written = |path: &Path| {
            let mut nodes = halfway.nodes.iter();
            nodes.any(|(p, found)| p == path && *found == Found::Written)
        };
        let nodes = backup.nodes.iter().filter(|n| written(&n.path));
        let back = nodes.filter(|n| {
            verify::read_among(self.guard, &known, &n.path).is_ok_and(|now| now == n.before)
        });
        Ok(back.map(|n| n.path.clone()).collect())
    }

    /// The agents' files that settling an interrupted write puts back before anything else.
    fn taken_back(&self) -> Result<Vec<PathBuf>> {
        let halfway = self.writer.unfinished(self.guard)?.unwrap_or_default();
        let paths = halfway.back.changes.into_iter().map(|c| c.path);
        Ok(listed(
            paths.filter(|p| !p.starts_with(self.paths.config_dir())),
        ))
    }

    /// Links that lead to a copy a revert made, with what somebody edited in it since. Nothing
    /// of that is in the library.
    pub fn edited_copies(&self) -> Result<Vec<EditedCopy>> {
        let links = store::load_state(self.paths)?.fixed_links;
        let links = links
            .into_iter()
            .filter(|(link, copy)| std::fs::read_link(link).is_ok_and(|to| to == *copy));
        let links: Vec<(PathBuf, PathBuf)> = links.collect();
        if links.is_empty() {
            return Ok(Vec::new());
        }
        let copies = held::root(self.paths);
        let mut wrote = BTreeMap::new();
        for receipt in self.writer.receipts()? {
            for entry in receipt.entries {
                if entry.path.starts_with(&copies) {
                    match entry.after {
                        Some(sha) => wrote.insert(entry.path, sha),
                        None => wrote.remove(&entry.path),
                    };
                }
            }
        }
        let mut edited = Vec::new();
        for (link, copy) in links {
            let files = held::edited(self.paths, &copy, &wrote)?;
            if !files.is_empty() {
                edited.push(EditedCopy {
                    link,
                    copy,
                    files,
                    choice: None,
                });
            }
        }
        Ok(edited)
    }

    /// Where in the active worktree the link `path` led before the takeover, directly or through
    /// links that are not of the batch (those of the batch are put back on their own).
    fn in_worktree(
        &self,
        before: &BTreeMap<PathBuf, Option<PathBuf>>,
        path: &Path,
    ) -> Option<String> {
        let real = std::fs::canonicalize(self.worktree).ok();
        let first = before.get(path)?.as_ref()?;
        let mut at = plain(&path.parent()?.join(first));
        for _ in 0..40 {
            for root in [Some(self.worktree), real.as_deref()].into_iter().flatten() {
                if let Ok(rel) = at.strip_prefix(root) {
                    return rel.to_str().map(str::to_owned);
                }
            }
            let mut above: Vec<&Path> = at.ancestors().collect();
            above.reverse();
            let (link, to) = above.into_iter().find_map(|p| match before.get(p) {
                Some(None) => None,
                Some(Some(_)) => Some((p, None)),
                None => std::fs::read_link(p).ok().map(|to| (p, Some(to))),
            })?;
            let rest = at.strip_prefix(link).ok()?;
            let next = plain(&link.parent()?.join(to?).join(rest));
            at = next;
        }
        None
    }

    fn plan_revert(
        &self,
        backup: &store::TakeoverBackup,
        fixed: &[Fixed],
        keep: &[PathBuf],
    ) -> Result<RevertPlan> {
        let receipt = self.batch_receipt(backup)?;
        let owned = self.writer.ownership()?;
        let keep: BTreeSet<PathBuf> = keep.iter().cloned().collect();
        let replaced = self.hooks.restore();
        let known = verify::managed(&backup.nodes);
        // Judged as it is once an interrupted write was taken back, which the revert does first.
        let halfway = self.writer.unfinished(self.guard)?;
        let read = |managed: &BTreeSet<&Path>, path: &Path| match &halfway {
            Some(halfway) => halfway.read(managed, path, |path| {
                verify::read_among(self.guard, managed, path)
            }),
            None => verify::read_among(self.guard, managed, path),
        };
        let mut restored = Vec::new();
        let mut inconsistent = verify::verify_drivers(self.guard, &backup.drivers)?;
        let mut restorable = Vec::new();
        // A file or link goes back in place; a directory may hold what nobody looked at.
        let swaps = |path: &Path, now: &Option<NodeState>, earlier: &Option<NodeState>| {
            let place = earlier.is_none() || path.parent().is_some_and(Path::is_dir);
            place && !is_dir(now) && !is_dir(earlier)
        };
        let mut left = keep.clone();
        let mut changes = Vec::new();
        // A failed takeover whose transaction never completed changed no ownership record.
        let before = if receipt.is_some() {
            &backup.ownership_before
        } else {
            &owned
        };
        let recorded = |path: &Path| before.get(path).cloned().unwrap_or_default();
        // What Continuo wrote after the batch: `local.apply` and sync rounds move a managed
        // file on, and that is no external edit.
        let later = match &receipt {
            Some(taken) => self
                .writer
                .receipts()?
                .into_iter()
                .skip_while(|r| r.id != taken.id)
                .skip(1)
                .collect(),
            None => Vec::new(),
        };
        let managed: BTreeSet<&Path> = known
            .iter()
            .copied()
            .chain(owned.keys().chain(before.keys()).map(PathBuf::as_path))
            .collect();
        let as_left = |node: &store::BackedNode, current: &Option<NodeState>| {
            node.left(current)
                || only_ours(
                    &later,
                    &node.path,
                    Some((&node.after_sha256, node.after_mode)),
                    current,
                )
        };
        // A directory on record that is a link now, which nobody here made it: what is below it
        // cannot be seen. That is not the same as gone, as it is below a link of Continuo's own.
        let expected = |path: &Path, current: &Option<NodeState>| {
            let node = backup.nodes.iter().find(|n| n.path == path);
            node.is_some_and(|n| *current == n.before || as_left(n, current))
                || fixed
                    .iter()
                    .any(|f| f.link == path && f.original == *current)
                || current
                    .as_ref()
                    .is_some_and(|n| swap::owns(&owned, path, n))
                || only_ours(&later, path, None, current)
        };
        let mut veils = BTreeSet::new();
        for path in managed.iter().filter(|path| verify::is_link(path)) {
            if let Ok(Some(link)) = read(&managed, path) {
                if !expected(path, &Some(link)) {
                    veils.insert(*path);
                }
            }
        }
        let look = |path: &Path| match path.ancestors().skip(1).find(|p| veils.contains(p)) {
            Some(link) => Err(Code::OutOfScope
                .err("a directory on record is a link now; what is behind it is not looked at")
                .details(serde_json::json!({ "path": link }))),
            None => read(&managed, path),
        };
        // A directory of the batch that is somebody else's node now: what was in it has no
        // place to go back to, and is decided with the directory. Other permissions alone are a
        // change of the directory, not of what is in it.
        let any_mode = |node: &Option<NodeState>| match is_dir(node) {
            true => Some(NodeState::Dir),
            false => node.clone(),
        };
        let mut closed = BTreeSet::new();
        for node in backup.nodes.iter().filter(|n| is_dir(&n.before)) {
            let inside =
                |n: &&store::BackedNode| n.path != node.path && n.path.starts_with(&node.path);
            let back = || {
                let mut all = backup.nodes.iter().filter(inside);
                all.all(|n| look(&n.path).is_ok_and(|now| now == n.before))
            };
            match look(&node.path) {
                Ok(current) if as_left(node, &any_mode(&current)) => {}
                // Somebody put a directory where the takeover had none: the earlier one, or
                // another in its place, which keeps all it has and gets nothing of the earlier.
                Ok(current) if current == node.before && back() => {}
                Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                _ => {
                    closed.insert(node.path.as_path());
                }
            }
        }
        let mut aside = Aside::default();
        for node in &backup.nodes {
            if matches!(look(&node.path), Ok(None)) && aside.away(&owned, &backup.nodes, &node.path)
            {
                continue;
            }
            let above = |dir: &&Path| node.path != **dir && node.path.starts_with(dir);
            if let Some(dir) = closed.iter().find(|dir| above(dir)) {
                if keep.contains(*dir) {
                    left.insert(node.path.clone());
                }
                if let Ok(current) = look(&node.path) {
                    changes.push(FileChange {
                        path: node.path.clone(),
                        before: current.clone(),
                        after: current,
                        fragments: recorded(&node.path),
                    });
                }
                continue;
            }
            let current = match look(&node.path) {
                Ok(current) => current,
                // A special file, or a link that appeared on the way: not even readable. What is
                // on record there stays on record.
                Err(e) if Code::OutOfScope.is(&e) => {
                    inconsistent.push(node.path.clone());
                    continue;
                }
                Err(e) => return Err(e),
            };
            let after = if closed.contains(node.path.as_path()) {
                inconsistent.push(node.path.clone());
                current.clone()
            } else if current == node.before {
                if node_sha256(&node.before) != node.after_sha256 {
                    restored.push(node.path.clone());
                }
                current.clone()
            } else if as_left(node, &current)
                || (fixed.iter()).any(|f| f.link == node.path && f.original == current)
            {
                node.before.clone()
            } else {
                inconsistent.push(node.path.clone());
                let can = swaps(&node.path, &current, &node.before);
                if can {
                    restorable.push(node.path.clone());
                }
                match can && replaced.contains(&node.path) {
                    true => node.before.clone(),
                    false => current.clone(),
                }
            };
            changes.push(FileChange {
                path: node.path.clone(),
                before: current,
                after,
                fragments: recorded(&node.path),
            });
        }
        // What Continuo installed since goes away again; what somebody else changed there, or
        // what was released from its care, has no earlier bytes to give back, so leaving it is
        // the person's call too.
        let active = |o: &Ownership, path: &Path| o.get(path).filter(|f| !f.is_empty()).cloned();
        let ours = |path: &Path| {
            path.starts_with(self.paths.config_dir()) || path.starts_with(self.worktree)
        };
        let paths: BTreeSet<&PathBuf> = owned.keys().chain(before.keys()).collect();
        for path in paths {
            if known.contains(path.as_path()) || ours(path) {
                continue;
            }
            let first = later.iter().find_map(|r| {
                let entry = r.entries.iter().find(|e| &e.path == path)?;
                Some((r, entry))
            });
            let same = active(&owned, path) == active(before, path);
            let current = match look(path) {
                Ok(current) => current,
                Err(e) if Code::OutOfScope.is(&e) => {
                    if !same {
                        inconsistent.push(path.clone());
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            if !same && current.is_none() && aside.away(&owned, &backup.nodes, path) {
                continue;
            }
            if same {
                // A directory made on the way to a file has no owner of its own.
                let made = first.is_some_and(|(_, e)| e.written && e.before.is_none());
                if !(made && current == Some(NodeState::Dir)) {
                    continue;
                }
            }
            let released = active(before, path).is_some();
            let after = match first {
                Some((receipt, entry)) if !released && only_ours(&later, path, None, &current) => {
                    match entry.written {
                        true => self.writer.backed_up(&receipt.id, path)?,
                        false => current.clone(),
                    }
                }
                _ => {
                    inconsistent.push(path.clone());
                    let written = first.filter(|(_, e)| !released && e.written);
                    let earlier =
                        written.and_then(|(r, _)| self.writer.backed_up(&r.id, path).ok());
                    let earlier = earlier.filter(|earlier| swaps(path, &current, earlier));
                    if earlier.is_some() {
                        restorable.push(path.clone());
                    }
                    let earlier = earlier.filter(|_| replaced.contains(path));
                    earlier.unwrap_or_else(|| current.clone())
                }
            };
            if !released {
                changes.push(FileChange {
                    path: path.clone(),
                    before: current,
                    after,
                    fragments: Vec::new(),
                });
            }
        }
        // A directory Continuo created goes away only when nothing stays in it but what Finder
        // left. What cannot be written stays, so it is taken out before, and once more for what
        // Finder left.
        aside.take(self.host, &mut changes);
        let children = |path: &Path| match &halfway {
            Some(halfway) => halfway.children(path),
            None => names(path),
        };
        swap::sweep_among(&mut changes, &children, |path| read(&managed, path))?;
        aside.take(self.host, &mut changes);
        for place in aside.places() {
            inconsistent.push(place.clone());
            if keep.contains(place) {
                left.extend(aside.behind(place).cloned());
            }
        }
        // Nothing can take their place before that is mended.
        restorable.retain(|path| !aside.holds(path));
        while let Some(at) = occupied(&changes, &children)? {
            let path = changes[at].path.clone();
            let stays = changes[at].before.clone();
            changes[at].after = stays;
            for child in children(&path)? {
                if !known.contains(child.as_path()) && !aside.holds(&child) {
                    inconsistent.push(child);
                }
            }
            left.insert(path);
        }
        // Held copies stay, as in `local.rollback`: they are content-addressed, a kept file or a
        // later landing may read them, and C4 clears the unused ones.
        let from = self.staging.worktree_head(self.worktree)?;
        let mut to = from.clone();
        if receipt.is_some() {
            let Loaded { ledger, node: now } = Ledger::load(self.paths, self.writer)?;
            let mut after = self.earlier_ledger(backup)?;
            // What was released since stays on record, but for what this writes away itself.
            let mut then = Ledger::parse(self.paths, &after)?;
            let was = then.released_secrets.clone();
            grants::carry(&mut then, &ledger);
            let written = Changeset {
                changes: changes.clone(),
                reverts: None,
                links: Vec::new(),
            };
            grants::settle(
                &mut then,
                self.host,
                self.paths,
                self.staging.env(),
                &written,
            );
            if then.released_secrets.iter().flatten().next().is_some()
                && then.released_secrets != was
            {
                after = then.with_traces(self.paths, &after)?;
            }
            if node_sha256(&now) != node_sha256(&after) {
                changes.push(FileChange {
                    path: Ledger::path(self.paths),
                    before: now,
                    after,
                    fragments: Vec::new(),
                });
            }
            to.clone_from(&backup.worktree_commit_before);
        }
        let inconsistent = listed(inconsistent);
        let extra: Vec<&PathBuf> = keep.iter().filter(|p| !inconsistent.contains(p)).collect();
        if !extra.is_empty() {
            return Err(Code::InvalidParams
                .err("「留现在的」（keep）只能选退回预览里列出来的位置")
                .details(serde_json::json!({"paths": extra, "allowed": inconsistent})));
        }
        let restorable = listed(restorable);
        let extra: Vec<&PathBuf> = replaced
            .iter()
            .filter(|p| keep.contains(*p) || !restorable.contains(p))
            .collect();
        if !extra.is_empty() {
            return Err(Code::InvalidParams
                .err("「换回接管前的」（restore）只能选退回预览的 restorable 里列出来的文件，也不能同时选「留现在的」")
                .details(serde_json::json!({"paths": extra, "allowed": restorable})));
        }
        let mut changes = Changeset {
            changes,
            reverts: receipt.map(|r| r.id),
            links: Vec::new(),
        };
        let landed = Ledger::load(self.paths, self.writer)?.ledger.landings;
        let landed = landed.values().map(|l| &l.instance);
        changes.links = self.host.links_left(landed, &changes)?;
        Ok(RevertPlan {
            changes,
            restored: listed(restored),
            open: inconsistent
                .iter()
                .filter(|p| !keep.contains(*p) && !replaced.contains(*p))
                .cloned()
                .collect(),
            inconsistent,
            unwritable: aside.listed(),
            left,
            restorable,
            replaced,
            from,
            to,
        })
    }

    /// The batch can be given back: it is live, or it is the one a revert left unfinished.
    fn check_revertible(&self, state: &TakeoverState, batch_id: &str) -> Result<()> {
        match &state.revert_incomplete {
            Some(inc) if inc.batch_id == batch_id => return Ok(()),
            Some(inc) => {
                return Err(Code::ExternalChange
                    .err("另一批退回未完成，请先完成那一批")
                    .details(serde_json::json!({
                        "status": REVERT_INCOMPLETE_LABEL,
                        "batch_id": inc.batch_id,
                        "paths": inc.paths,
                    })))
            }
            None => {}
        }
        // Interrupted, and not marked yet.
        if state
            .pending
            .as_ref()
            .is_some_and(|j| j.batch_id == batch_id)
        {
            return Ok(());
        }
        let record = state
            .batch(batch_id)
            .ok_or_else(|| Code::NotFound.err("找不到这次接管的记录"))?;
        if !record.revertible() {
            let (reason, why) = match record.status {
                BatchStatus::Reverted => ("reverted", "这一批已经退回完了，不用再做什么"),
                _ => (
                    "rolled_back",
                    "这次接管没有做成，文件都已经是接管以前的样子，没有要退回的",
                ),
            };
            return Err(Code::Blocked
                .err(why)
                .details(serde_json::json!({"reason": reason})));
        }
        // A later takeover backed up what this one had written, so they go back in turn: this
        // one alone would take that one's files along without its backup.
        let after = state.batches.iter().skip_while(|b| b.batch_id != batch_id);
        let after = after.skip(1).filter(|b| b.status == BatchStatus::Active);
        if let Some(last) = after.last() {
            return Err(Code::Blocked
                .err("这次接管之后又接管过，要从最后一次开始退回。先退回后来那次，再退回这次")
                .details(serde_json::json!({
                    "batch_id": batch_id,
                    "later": last.batch_id,
                    "next": "local.takeover_revert the batch `later` first",
                })));
        }
        Ok(())
    }

    /// Who reads one of the files that go back without being one of `gives_back`, in words: its
    /// own file is a link to that one.
    fn read_along(
        &self,
        gives_back: &[String],
        plan: &Changeset,
        owned: &Ownership,
    ) -> Result<Vec<String>> {
        let at = Ledger::path(self.paths);
        let changed = plan.effective().filter(|c| alters(c) && c.path != at);
        let changed: Vec<&FileChange> = changed.collect();
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let ledger = Ledger::load(self.paths, self.writer)?.ledger;
        let agent_of = |id: &String| Some(ledger.landings.get(id)?.instance.agent.as_str());
        let given = gives_back.iter().cloned().collect();
        // Two landings of one agent may read the same file: it is told once.
        let (mut said, mut out) = (BTreeSet::new(), Vec::new());
        for o in self.hooks.onlookers(&given, &ledger, owned)? {
            let name = agent_name(&o.agent);
            for c in &changed {
                let records = owned.get(&c.path).into_iter().flatten();
                let readers = records.chain(&c.fragments).flat_map(|f| &f.readers);
                let writers = readers.filter_map(agent_of).collect();
                let Some(seen) = o.meets(&c.path, &writers) else {
                    continue;
                };
                if said.insert(o.told(seen.clone())) {
                    let (path, how) = (c.path.display(), seen.words());
                    out.push(format!("{path} 退回以后，{name} 读到的也跟着变：{how}"));
                }
            }
        }
        Ok(out)
    }

    fn revert_binding(
        &self,
        backup: &store::TakeoverBackup,
        fixed: &[Fixed],
        plan: &RevertPlan,
        gives_back: &[String],
    ) -> Result<(ConfirmationBinding, Vec<String>)> {
        let owned = self.writer.ownership()?;
        let along = self.read_along(gives_back, &plan.changes, &owned)?;
        let ledger = Ledger::path(self.paths);
        let paths: BTreeSet<&PathBuf> = backup
            .nodes
            .iter()
            .map(|n| &n.path)
            .chain(plan.changes.changes.iter().map(|c| &c.path))
            .filter(|p| **p != ledger)
            .collect();
        let mut scope: Vec<String> = paths
            .into_iter()
            .filter_map(|p| p.to_str().map(str::to_owned))
            .collect();
        scope.push(format!("batch:{}", backup.batch_id));
        scope.extend(plan.left.iter().map(|p| format!("keep:{}", p.display())));
        let replaced = plan.replaced.iter();
        scope.extend(replaced.map(|p| format!("restore:{}", p.display())));
        scope.extend(gives_back.iter().map(|t| format!("given_back:{t}")));
        let copies = fixed.iter().filter(|f| !plan.left.contains(&f.link));
        scope.extend(copies.map(|f| format!("copy:{}", f.copy.path.display())));
        let before = digest_json(&(
            plan.changes
                .changes
                .iter()
                .map(|c| (&c.path, node_sha256(&c.before)))
                .collect::<Vec<_>>(),
            &owned,
            &plan.from,
        ))?;
        let binding = ConfirmationBinding::new(
            "local.takeover_revert",
            scope,
            before,
            backup.batch_id.clone(),
            digest_json(&(plan.changes.digest()?, &plan.left, &plan.to, &along))?,
        );
        Ok((binding, along))
    }

    /// Read-only preview of giving a takeover batch back (`local.takeover_revert`), also after an
    /// attempt that stopped. `keep` names inconsistent files to leave as they are,
    /// [`Hooks::restore`] those to have as they were. Lists every external edit; none is
    /// overwritten that the person did not name.
    pub fn preview_revert(&self, batch_id: &str, keep: &[PathBuf]) -> Result<RevertPreview> {
        let state = store::load_state(self.paths)?;
        self.check_revertible(&state, batch_id)?;
        let (backup, fixed) = self.to_restore(batch_id)?;
        let plan = self.plan_revert(&backup, &fixed, keep)?;
        let gives_back = self.gives_back(&state, &backup);
        let there = |f: &&Fixed| !plan.left.contains(&f.link);
        let edited_copies: Vec<EditedCopy> = fixed
            .iter()
            .filter(there)
            .filter_map(|f| f.edited.clone())
            .collect();
        let undecided = fixed.iter().filter(there).filter(|f| f.undecided()).count();
        let as_edited = |f: &&Fixed| {
            let choice = f.edited.as_ref().map(|e| e.choice);
            matches!(choice, Some(None | Some(CopyChoice::Edited)))
        };
        let fixed_links: Vec<PathBuf> = fixed
            .iter()
            .filter(there)
            .filter(|f| !as_edited(f))
            .map(|f| f.link.clone())
            .collect();
        // What an interrupted revert got back already is back, although it is written once more.
        // One that was changed before that attempt wrote it holds the change again first, so it
        // is asked about once more.
        let mut back = self.back_already(&backup)?;
        back.retain(|p| !plan.inconsistent.contains(p));
        let taken_back = self.taken_back()?;
        let already_restored = listed(plan.restored.iter().chain(&back).cloned());
        let restore_paths: Vec<PathBuf> = plan
            .changes
            .effective()
            .filter(|c| !swap::swept(c))
            .map(|c| c.path.clone())
            .filter(|p| *p != Ledger::path(self.paths) && !back.contains(p))
            .collect();
        let (manual, mut paused): (Vec<_>, Vec<_>) = backup
            .legacy_entries
            .iter()
            .cloned()
            .partition(|e| e.kind == LegacyEntryKind::Manual);
        // The backup recorded them as they were before the takeover paused them.
        for entry in &mut paused {
            entry.disabled_by_continuo = true;
        }
        let mut preview = RevertPreview {
            batch_id: batch_id.to_owned(),
            ready: false,
            external_conflicts: plan.inconsistent.clone(),
            unwritable: plan.unwritable.clone(),
            restorable: plan.restorable.clone(),
            replaced: plan.replaced.iter().cloned().collect(),
            taken_back,
            already_restored,
            kept: plan.left.iter().cloned().collect(),
            plan: String::new(),
            binding: None,
            effects: Effects::none(),
            summary: Vec::new(),
            restore_paths,
            legacy_entries_to_restore: paused,
            legacy_entries_manual: manual,
            gives_back,
            read_along: Vec::new(),
            fixed_links,
            edited_copies,
            backup_path: store::backup_file(self.paths, batch_id)?,
        };
        if !plan.open.is_empty() {
            let stuck = plan.stuck();
            let edited = plan.open.len() - stuck.len();
            if edited > 0 {
                preview.summary.push(format!(
                    "接管以后有 {edited} 个文件被别处改过，为了不丢改动，先不覆盖"
                ));
            }
            if !stuck.is_empty() {
                preview.summary.push(format!(
                    "有 {} 处现在写不了：{}。也可以对它选「留现在的」，其余的照常退回",
                    stuck.len(),
                    words(stuck)
                ));
            }
        }
        if undecided > 0 {
            preview.summary.push(format!(
                "有 {undecided} 个链接的固定副本被改过，改动没有进知识库；选好留着现在的还是换回原来的，再退回"
            ));
        }
        if !preview.summary.is_empty() {
            return Ok(preview);
        }
        let owned = self.writer.ownership()?;
        let native = Changeset {
            changes: plan
                .changes
                .changes
                .iter()
                .filter(|c| c.path != Ledger::path(self.paths))
                .cloned()
                .collect(),
            reverts: None,
            links: plan.changes.links.clone(),
        };
        let confidential = Confidential::load(self.staging);
        let mut effects = redact_effects(&graded(
            &native,
            &owned,
            Effects::none(),
            transforms::derive_effects(&plan.changes, &owned),
            &confidential,
        )?);
        // What was encrypted since the takeover was plain text before it.
        let plain = native.changes.iter().filter_map(|c| {
            let mode = c.after.as_ref().filter(|_| !c.is_noop())?.mode()?;
            let mut sources = owned.get(&c.path)?.iter().flat_map(|f| &f.sources);
            let sealed = sources.any(|s| confidential.holds(s.kind, &s.id));
            let file = matches!(c.after, Some(NodeState::File { .. }));
            (sealed && file).then(|| format!("{}（{mode:04o}）", c.path.display()))
        });
        let plain: Vec<String> = plain.collect();
        // Giving agents back is a takeover too (review B M3): macOS verifies the device owner.
        effects.push(
            EffectKind::Takeover,
            None,
            "这些 agent 配置交还给原来的工具",
        );
        let (binding, along) = self.revert_binding(&backup, &fixed, &plan, &preview.gives_back)?;
        preview.ready = true;
        preview.plan = binding.digest()?;
        preview.binding = Some(binding);
        preview.effects = effects;
        preview.summary = vec![format!(
            "退回到接管之前：恢复 {} 个文件；已经导入知识库的内容不撤回",
            preview.restore_paths.len()
        )];
        if !plain.is_empty() {
            preview.summary.push(format!(
                "这些文件里有现在已经加密的条目，会恢复成接管前的明文和当时的权限：{}",
                plain.join("、")
            ));
        }
        preview.summary.extend(preview.replaced.iter().map(|p| {
            format!(
                "被别处改过，换回接管前的，现在的内容留一份在本机备份里：{}",
                p.display()
            )
        }));
        if !preview.taken_back.is_empty() {
            let paths: Vec<String> = (preview.taken_back.iter())
                .map(|p| p.display().to_string())
                .collect();
            preview.summary.push(format!(
                "上次写到一半停了，先把它写过的 {} 个文件恢复成那次写入以前的样子，再继续退回：{}",
                paths.len(),
                paths.join("、")
            ));
        }
        if !preview.gives_back.is_empty() {
            preview.summary.push(format!(
                "退回以后，这些落点先不自动写，同步照常；要恢复，重新应用或者重新接管：{}",
                preview.gives_back.join("、")
            ));
        }
        preview.summary.extend(along.iter().cloned());
        preview.read_along = along;
        preview.summary.extend(preview.fixed_links.iter().map(|p| {
            format!(
                "原来的链接指向知识库检出，改为指向一份固定副本，内容和接管前一样，以后同步不会改变它：{}",
                p.display()
            )
        }));
        preview
            .summary
            .extend(preview.edited_copies.iter().map(|e| {
                let (link, copy) = (e.link.display(), e.copy.display());
                match e.choice {
                    Some(CopyChoice::Original) => {
                        format!("{link} 的固定副本被改过：换回原来的内容，改过的那份还留在 {copy}")
                    }
                    _ => format!("{link} 的固定副本被改过：留着现在的内容，它没有进知识库"),
                }
            }));
        let names = |entries: &[LegacyEntry]| -> String {
            let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
            names.join("、")
        };
        if !preview.legacy_entries_to_restore.is_empty() {
            preview.summary.push(format!(
                "重新启用接管时停掉的旧工具：{}",
                names(&preview.legacy_entries_to_restore)
            ));
        }
        if !preview.legacy_entries_manual.is_empty() {
            preview.summary.push(format!(
                "只能手动运行的旧工具不受影响，Continuo 不会替你运行：{}",
                names(&preview.legacy_entries_manual)
            ));
        }
        if !preview.already_restored.is_empty() {
            preview.summary.push(format!(
                "{} 个文件已是接管前的样子",
                preview.already_restored.len()
            ));
        }
        (preview.summary).extend(plan.changes.linked(self.host.user_home()));
        preview.summary.extend(
            plan.left
                .iter()
                .map(|p| format!("保留现状，不恢复：{}", p.display())),
        );
        preview
            .summary
            .push("接管前的备份一直留着，位置写在「详情」里".into());
        Ok(preview)
    }

    /// Obtain local interactive confirmation for reverting a takeover batch (`Confirm::Always`).
    pub fn authorize_revert(
        &self,
        caller: &Caller,
        preview: &RevertPreview,
    ) -> Result<Confirmation> {
        if let Some(e) = preview.only_unwritable() {
            return Err(e);
        }
        if !preview.ready {
            return Err(Code::ExternalChange
                .err("接管以后有文件被改过，怕丢改动，什么都没写，先处理它们")
                .details(serde_json::json!({
                    "batch_id": preview.batch_id,
                    "conflicts": preview.external_conflicts,
                })));
        }
        let binding = preview
            .binding
            .as_ref()
            .ok_or_else(|| Code::Blocked.err("revert preview has no confirmation binding"))?;
        authorize(
            Confirm::Always,
            caller,
            binding,
            &preview.effects,
            &preview.summary,
        )?
        .ok_or_else(|| Code::NeedsLocalConfirmation.err("local interactive confirmation required"))
    }

    /// Execute a confirmed explicit overall revert (`local.takeover_revert`) under `TxLock`.
    ///
    /// An external edit found before writing marks `"退回未完成"`, keeps BOTH Continuo's
    /// background writes AND controllable legacy entries paused, and writes nothing. A failure
    /// after the first write puts everything this attempt wrote back; only when that is
    /// impossible too (an external edit in the middle) is the batch marked. Neither ever reports
    /// success, and both can be retried.
    pub fn revert(
        &self,
        lock: &TxLock,
        batch_id: &str,
        keep: &[PathBuf],
        proof: &Confirmation,
    ) -> Result<RevertReport> {
        check_lock(self.paths, self.guard, lock)?;
        let mut state = store::load_state(self.paths)?;
        self.check_revertible(&state, batch_id)?;
        // The attempt that left this batch unfinished may have left its journals too. The writer's
        // is taken back below, after the last check; what somebody changed since stays.
        let leftover = self.writer.switch_pending()?;
        let halfway = self.writer.unfinished(self.guard)?;
        let stopped = state.revert_incomplete.is_some() || halfway.is_some();
        let own = |s: &Switch| stopped && s.kind.starts_with("local.takeover");
        if state.pending.is_some() && halfway.is_none()
            || leftover.as_ref().is_some_and(|s| !own(s))
        {
            return Err(Code::JournalPending.err(crate::v2::writer::UNFINISHED));
        }
        let (backup, fixed) = self.to_restore(batch_id)?;
        let backup_path = store::backup_file(self.paths, batch_id)?;
        let mut sync_status = Status::load(self.paths)?;

        // Re-check for external edits under the lock BEFORE writing anything.
        let plan = self.plan_revert(&backup, &fixed, keep)?;
        let gives_back = self.gives_back(&state, &backup);
        // Nobody edited anything, and nothing is written yet: the batch is what it was.
        let stuck = plan.stuck();
        if !stuck.is_empty() && stuck.len() == plan.open.len() {
            return Err(cannot_write(stuck));
        }
        if !plan.open.is_empty() {
            return Err(self.mark_revert_incomplete(
                lock,
                &mut state,
                &mut sync_status,
                &backup,
                "external modification detected on managed files before revert",
                plan.open,
            )?);
        }
        let undecided = |f: &Fixed| f.undecided() && !plan.left.contains(&f.link);
        let (binding, _) = self.revert_binding(&backup, &fixed, &plan, &gives_back)?;
        if fixed.iter().any(undecided) || binding.digest()? != proof.binding() {
            return Err(Code::ConfirmationStale.err("确认以后情况又变了，请重新预览"));
        }

        let (backup, fixed, plan) = match halfway {
            None => (backup, fixed, plan),
            Some(halfway) => {
                if state.pending.is_some() {
                    self.mark_revert_incomplete(
                        lock,
                        &mut state,
                        &mut sync_status,
                        &backup,
                        INTERRUPTED,
                        halfway.unknown,
                    )?;
                }
                self.writer.recover_keeping(lock)?;
                let (backup, fixed) = self.to_restore(batch_id)?;
                let plan = self.plan_revert(&backup, &fixed, keep)?;
                let (now, _) = self.revert_binding(&backup, &fixed, &plan, &gives_back)?;
                if now.digest()? != proof.binding() {
                    return Err(Code::ConfirmationStale.err("确认以后情况又变了，请重新预览"));
                }
                (backup, fixed, plan)
            }
        };

        // The library's latest commit was live here, so it stays reviewed while the active
        // worktree is behind it.
        if let Some(live) = &plan.from {
            if self.staging.head()?.as_ref() == Some(live) {
                self.staging.note_reviewed(lock, live)?;
            }
        }

        // The landings are given back from here on, before the first byte is written: whatever
        // happens next, a file that went back is never one that is written by itself.
        let ledger = Ledger::load(self.paths, self.writer)?.ledger;
        let gives_back = gives_back
            .into_iter()
            .map(|t| {
                let instance = ledger.landings.get(&t).map(|l| l.instance.clone());
                (t, instance)
            })
            .collect();
        let given_back = state.give_back(batch_id, self.now, &ledger, gives_back);
        // Two links may lead to files of one directory: each file is written once.
        let mut copies: BTreeMap<PathBuf, FileChange> = BTreeMap::new();
        for f in fixed.iter().filter(|f| !plan.left.contains(&f.link)) {
            let copy = f.copy.path.clone();
            state.fixed_links.insert(f.link.clone(), copy);
            copies.extend(f.copy.changes.iter().map(|c| (c.path.clone(), c.clone())));
        }
        let copies = Changeset {
            changes: copies.into_values().collect(),
            links: Vec::new(),
            reverts: None,
        };

        // Pause Continuo's own background writes while keeping controllable legacy entries paused.
        let earlier = (state.background_paused, state.legacy_paused);
        let switch_id = uuid::Uuid::new_v4().to_string();
        state.background_paused = true;
        state.legacy_paused = true;
        state.pending = Some(TakeoverJournal {
            batch_id: batch_id.to_owned(),
            kind: JournalKind::Revert,
            binding: proof.binding().to_owned(),
            commit: backup.commit.clone(),
            started_at: self.now,
            pre_background_paused: earlier.0,
            pre_legacy_entries: backup.legacy_entries.clone(),
            backup_ready: true,
            switch_id: Some(switch_id.clone()),
            keep: plan.left.iter().cloned().collect(),
            given_back: given_back.clone(),
            left: Vec::new(),
        });
        store::save_state(lock, &state)?;
        let shown = sync_status
            .paused
            .replace("整体退回执行中，两边自动写入保持暂停".into());
        sync_status.save(lock)?;
        if let Some(old) = leftover {
            self.close_earlier(lock, &old)?;
        }

        // Write C4 Switch journal for the revert.
        let switch = self.revert_switch(&switch_id, proof.binding(), &plan)?;
        self.writer.begin_switch(lock, &switch)?;
        let readers = host::readers(&plan.changes, &self.writer.ownership()?);
        let written = (|| -> Result<Option<String>> {
            self.fault("before_revert_apply")?;
            let _by_hand = lock.by_hand();
            if !copies.changes.is_empty() {
                self.writer.apply(lock, &copies)?;
            }
            let receipt = self.writer.apply(lock, &plan.changes);
            let receipt = receipt.map_err(|e| self.host.placed(e, &readers))?;
            self.fault("after_revert_apply")?;
            if let Some(to) = plan.to.as_ref().filter(|_| plan.to != plan.from) {
                self.staging.checkout(lock, self.worktree, to)?;
            }
            self.fault("after_revert_checkout")?;
            // Full verification BEFORE restoring controllable legacy entries!
            let check = self.check_restored(&backup, &plan.left)?;
            if !check.ok() {
                return Err(Code::ExternalChange
                    .err(check.reasons.join("; "))
                    .details(serde_json::json!({"paths": check.mismatches})));
            }
            Ok(receipt.map(|r| r.id))
        })();
        let receipt_id = match written {
            Ok(id) => id,
            Err(cause) => {
                let mut details = serde_json::json!({
                    "batch_id": batch_id,
                    "rolled_back": true,
                    "cause_code": cause.code,
                    "cause": cause.details,
                });
                let why = because(&cause, &mut details);
                let kept = match self.undo_revert(lock, &switch, BTreeSet::new()) {
                    Ok(kept) => kept,
                    Err(paths) => {
                        return Err(self.mark_revert_incomplete(
                            lock,
                            &mut state,
                            &mut sync_status,
                            &backup,
                            &format!("revert execution failed: {why}"),
                            paths,
                        )?);
                    }
                };
                // Exactly what it was before this attempt, an earlier mark included.
                (state.background_paused, state.legacy_paused) = earlier;
                state.take_back(&given_back);
                state.pending = None;
                store::save_state(lock, &state)?;
                sync_status.paused = shown;
                sync_status.save(lock)?;
                let code = if Code::ExternalChange.is(&cause) {
                    Code::ExternalChange
                } else {
                    Code::Io
                };
                if !kept.is_empty() {
                    details["kept"] = serde_json::json!(kept);
                }
                return Err(code
                    .err(format!(
                        "退回没有完成，本次写入已全部复原，可以再试：{}",
                        redact(&why)
                    ))
                    .details(details));
            }
        };
        self.writer
            .finish_switch(lock, &switch, SwitchOutcome::Completed, self.now)?;

        // ONLY AFTER full verification passes: restore controllable legacy entries!
        if let Err(err) = self
            .hooks
            .legacy()
            .restore_controllable(&backup.legacy_entries)
        {
            return Err(self.mark_revert_incomplete(
                lock,
                &mut state,
                &mut sync_status,
                &backup,
                &format!(
                    "restoring controllable legacy entries failed: {}",
                    err.message
                ),
                Vec::new(),
            )?);
        }
        self.close_revert(lock, &mut state, &mut sync_status, &backup)?;
        let written = match &receipt_id {
            Some(id) => self.writer.receipt(id)?,
            None => None,
        };
        let entries = written.iter().flat_map(|r| &r.entries);
        let replaced = entries.filter(|e| plan.replaced.contains(&e.path));
        let replaced = replaced.map(|e| Replaced {
            path: e.path.clone(),
            backup: (e.backup.as_ref()).map(|name| self.paths.writer_state().join(name)),
        });
        let replaced = replaced.collect();
        Ok(RevertReport {
            replaced,
            batch_id: batch_id.to_owned(),
            receipt_id,
            switch_id,
            restored_paths: plan
                .changes
                .changes
                .iter()
                .map(|c| c.path.clone())
                .filter(|p| !plan.left.contains(p) && *p != Ledger::path(self.paths))
                .collect(),
            kept_paths: plan.left.into_iter().collect(),
            legacy_restored: true,
            drivers_verified: backup.drivers.len(),
            backup_preserved: backup_path,
        })
    }

    fn revert_switch(&self, id: &str, binding: &str, plan: &RevertPlan) -> Result<Switch> {
        let ledger_path = Ledger::path(self.paths);
        let ledger_now = self.writer.node_digest(&ledger_path)?;
        let ledger = plan.changes.changes.iter().find(|c| c.path == ledger_path);
        let native = || {
            plan.changes
                .effective()
                .filter(|c| c.path != Ledger::path(self.paths))
        };
        let target = |n: &Option<NodeState>| match n {
            Some(NodeState::Symlink { target }) => Some(target.clone()),
            _ => None,
        };
        Ok(Switch {
            id: id.to_owned(),
            kind: "local.takeover_revert".into(),
            record: None,
            plan: binding.to_owned(),
            worktree: self.worktree.to_path_buf(),
            from: plan.from.clone(),
            to: plan.to.clone(),
            changeset: plan.changes.digest()?,
            receipts_before: self.writer.receipts()?.len(),
            nodes: native()
                .map(|c| SwitchNode {
                    path: c.path.clone(),
                    before: node_sha256(&c.before),
                    after: node_sha256(&c.after),
                })
                .collect(),
            links: native()
                .map(|c| SwitchLink {
                    path: c.path.clone(),
                    before: target(&c.before),
                    after: target(&c.after),
                })
                .filter(|l| l.before.is_some() || l.after.is_some())
                .collect(),
            held: Vec::new(),
            ledger: SwitchNode {
                path: ledger_path,
                after: match ledger {
                    Some(c) => node_sha256(&c.after),
                    None => ledger_now.clone(),
                },
                before: ledger_now,
            },
        })
    }

    /// `verify_full_restore` for this batch, without what was left as it is. When a failed
    /// takeover never completed its transaction, only its files are checked: the ledger, the
    /// ownership and the worktree were never its to give back.
    fn check_restored(
        &self,
        backup: &store::TakeoverBackup,
        left: &BTreeSet<PathBuf>,
    ) -> Result<verify::RestoreCheck> {
        let whole = self.batch_receipt(backup)?.is_some();
        verify::verify_full_restore(
            self.guard,
            self.paths,
            self.writer,
            self.staging,
            self.worktree,
            backup,
            &verify::Except { left, whole },
        )
    }

    /// Put back everything the attempt `switch` journals has written: native files, ownership,
    /// ledger and worktree, then close the journal. `Err` lists the files that are in the way;
    /// nothing is overwritten and the journals stay. What somebody else changed before the
    /// attempt came to it stays as it is and in the answer, with what is in `kept` already.
    fn undo_revert(
        &self,
        lock: &TxLock,
        switch: &Switch,
        mut kept: BTreeSet<PathBuf>,
    ) -> std::result::Result<BTreeSet<PathBuf>, Vec<PathBuf>> {
        let unknown = |_| Vec::new();
        let report = self.recover_write(lock).map_err(|e| super::named(&e))?;
        if let Recovery::Blocked { paths } = report.action {
            return Err(paths);
        }
        kept.extend(report.kept);
        let managed = switch.nodes.iter().map(|n| n.path.as_path()).collect();
        let changed = |wanted: fn(&SwitchNode) -> &Option<String>| {
            let mut paths = Vec::new();
            for node in switch.nodes.iter().chain([&switch.ledger]) {
                let now = self.writer.digest_among(&managed, &node.path);
                if now.ok().as_ref() != Some(wanted(node)) {
                    paths.push(node.path.clone());
                }
            }
            paths
        };
        if let Some(receipt) = self.standing(switch).map_err(unknown)? {
            let _by_hand = lock.by_hand();
            self.writer
                .rollback_plan(&receipt.id)
                .and_then(|back| self.writer.apply(lock, &back))
                .map_err(|e| {
                    let mut paths = changed(|n| &n.after);
                    paths.extend(refused_node(&e));
                    paths
                })?;
        }
        if let Some(from) = &switch.from {
            self.staging
                .resume(lock, self.worktree, from, switch.to.as_deref())
                .map_err(|_| vec![self.worktree.to_path_buf()])?;
        }
        let mut paths = changed(|n| &n.before);
        paths.retain(|path| !kept.contains(path));
        // The writer reads no file with another name; whether its bytes are back can be told.
        paths.retain(|path| {
            let mut nodes = switch.nodes.iter().filter(|n| &n.path == path);
            let now = verify::read_among(self.guard, &managed, path);
            !now.is_ok_and(|now| nodes.any(|n| n.before == node_sha256(&now)))
        });
        if !paths.is_empty() {
            return Err(paths);
        }
        self.writer
            .finish_switch(lock, switch, SwitchOutcome::RolledBack, self.now)
            .map_err(unknown)?;
        Ok(kept)
    }

    /// Record `"退回未完成"` and return the error to report. Both sides stay paused.
    fn mark_revert_incomplete(
        &self,
        lock: &TxLock,
        state: &mut TakeoverState,
        sync_status: &mut Status,
        backup: &store::TakeoverBackup,
        reason: &str,
        paths: Vec<PathBuf>,
    ) -> Result<crate::Error> {
        let paths = listed(paths);
        let found: Vec<_> = paths.iter().map(|p| stuck(p)).collect();
        let edited = found.iter().any(Option::is_none);
        let places: BTreeMap<PathBuf, String> =
            found.into_iter().flatten().map(|o| (o.at, o.why)).collect();
        let row = |(path, reason)| Unwritable { path, reason };
        let places: Vec<Unwritable> = places.into_iter().map(row).collect();
        let cannot = format!("有写不了的位置（{}）", words(&places));
        let (met, what) = match (places.is_empty(), edited) {
            (true, _) => ("退回遇外部改动", "检测到外部改动".to_owned()),
            (_, true) => ("退回遇外部改动", format!("检测到外部改动，还{cannot}")),
            _ => ("退回遇到写不了的位置", cannot),
        };
        let reason = match places.is_empty() {
            true => reason.to_owned(),
            false => format!("{reason}; {}", words(&places)),
        };
        let reason = redact(&reason);
        state.background_paused = true;
        state.legacy_paused = true;
        state.pending = None;
        state.revert_incomplete = Some(RevertIncomplete {
            batch_id: backup.batch_id.clone(),
            label: REVERT_INCOMPLETE_LABEL.into(),
            reason: reason.clone(),
            paths: paths.clone(),
            recorded_at: self.now,
        });
        upsert_batch(
            state,
            backup,
            &store::backup_file(self.paths, &backup.batch_id)?,
            BatchStatus::RevertIncomplete,
            self.now,
        );
        store::save_state(lock, state)?;
        sync_status.paused = Some(format!(
            "{REVERT_INCOMPLETE_LABEL}：{met}，两边自动写入均保持暂停"
        ));
        sync_status.save(lock)?;
        Ok(Code::ExternalChange
            .err(format!(
                "{REVERT_INCOMPLETE_LABEL}：退回过程中{what}，已保护现场，两边自动写入均保持暂停"
            ))
            .details(serde_json::json!({
                "status": REVERT_INCOMPLETE_LABEL,
                "batch_id": backup.batch_id,
                "reason": reason,
                "paths": paths,
                "background_paused": true,
                "legacy_paused": true,
            })))
    }

    /// The batch is given back: clear its marks, alerts and pauses.
    fn close_revert(
        &self,
        lock: &TxLock,
        state: &mut TakeoverState,
        sync_status: &mut Status,
        backup: &store::TakeoverBackup,
    ) -> Result<()> {
        let batch = backup.batch_id.as_str();
        upsert_batch(
            state,
            backup,
            &store::backup_file(self.paths, batch)?,
            BatchStatus::Reverted,
            self.now,
        );
        // Taken over more than once: the files are again as the takeover before left them, so
        // that one is in force and can be given back next.
        if state.active_batch.as_deref() == Some(batch) {
            state.active_batch = state
                .batches
                .iter()
                .rev()
                .find(|b| b.status == BatchStatus::Active)
                .map(|b| b.batch_id.clone());
        }
        state.writer_switched = state.active_batch.is_some();
        state.background_paused = false;
        state.legacy_paused = state.writer_switched;
        state.pending = None;
        state.revert_incomplete = None;
        state.catch_up = true;
        state.writeback_alerts.retain(|a| a.batch_id != batch);
        state.paused_targets = paused_by(&state.writeback_alerts);
        store::save_state(lock, state)?;
        sync_status.paused = None;
        sync_status.save(lock)
    }

    /// Finish or undo a revert that was interrupted, once the writer's own journal is settled;
    /// `kept` is what it left as somebody else made it.
    pub(super) fn recover_revert(
        &self,
        lock: &TxLock,
        state: &mut TakeoverState,
        sync_status: &mut Status,
        journal: &TakeoverJournal,
        kept: BTreeSet<PathBuf>,
    ) -> Result<Option<RecoveryOutcome>> {
        let (backup, _) = self.to_restore(&journal.batch_id)?;
        let left: BTreeSet<PathBuf> = journal.keep.iter().cloned().collect();
        let own = |s: &Switch| Some(&s.id) == journal.switch_id.as_ref();
        let mut switch = self.writer.switch_pending()?;
        // Interrupted before the journal of the attempt before it was cleared.
        let earlier = |s: &Switch| !own(s) && s.kind.starts_with("local.takeover");
        if let Some(old) = switch.take_if(|s| earlier(s)) {
            self.close_earlier(lock, &old)?;
        }
        let switch = switch.filter(own);
        let batch_id = journal.batch_id.clone();
        // Everything was checked when the receipt was written: a file that is different now was
        // changed since, and the landings are what the receipt says all the same.
        let told = self.told(journal)?;
        let whole = match told {
            Some(outcome) => outcome == SwitchOutcome::Completed,
            None => self.check_restored(&backup, &left)?.ok(),
        };
        if whole {
            if let Some(switch) = &switch {
                self.writer
                    .finish_switch(lock, switch, SwitchOutcome::Completed, self.now)?;
            }
            self.hooks
                .legacy()
                .restore_controllable(&backup.legacy_entries)?;
            self.close_revert(lock, state, sync_status, &backup)?;
            return Ok(Some(RecoveryOutcome::Completed {
                batch_id,
                kind: JournalKind::Revert,
            }));
        }
        if let Some(switch) = &switch {
            if let Some(outcome) = told {
                self.writer.finish_switch(lock, switch, outcome, self.now)?;
            } else if let Err(paths) = self.undo_revert(lock, switch, kept) {
                return Err(self.mark_revert_incomplete(
                    lock,
                    state,
                    sync_status,
                    &backup,
                    "an interrupted revert met externally modified files",
                    paths,
                )?);
            }
        }
        // Nothing of the attempt is left; an earlier mark stays.
        state.background_paused = journal.pre_background_paused;
        state.legacy_paused = true;
        state.take_back(&journal.given_back);
        state.pending = None;
        store::save_state(lock, state)?;
        sync_status.paused = state
            .revert_incomplete
            .as_ref()
            .map(|_| format!("{REVERT_INCOMPLETE_LABEL}：两边自动写入均保持暂停"));
        sync_status.save(lock)?;
        Ok(Some(RecoveryOutcome::RolledBack {
            batch_id,
            kind: JournalKind::Revert,
            legacy_restored: false,
        }))
    }
}

/// Whether `path` went from `start` to `current` through `receipts` alone: each write found what
/// the one before it left. `start: None` begins with what the first of them found. A directory
/// is known by its digest and its permissions; receipts that do not say those accept any.
fn only_ours(
    receipts: &[Receipt],
    path: &Path,
    start: Option<(&Option<String>, Option<u32>)>,
    current: &Option<NodeState>,
) -> bool {
    let mut at = start;
    for entry in receipts.iter().flat_map(|r| &r.entries) {
        if entry.path != path {
            continue;
        }
        let known = at.and_then(|(_, mode)| mode);
        if at.is_some_and(|(sha256, _)| sha256 != &entry.before)
            || known.is_some_and(|mode| entry.before_mode.is_some_and(|found| found != mode))
        {
            return false;
        }
        let mode = match entry.written {
            true => entry.after_mode,
            false => known.or(entry.after_mode),
        };
        at = Some((&entry.after, mode));
    }
    at.is_some_and(|(sha256, mode)| {
        sha256 == &node_sha256(current) && !dir_mode_changed(current.as_ref(), mode)
    })
}

/// Landings that standing write-back alerts pause.
pub(super) fn paused_by(alerts: &[WritebackAlert]) -> BTreeSet<String> {
    alerts.iter().flat_map(|a| a.targets.clone()).collect()
}

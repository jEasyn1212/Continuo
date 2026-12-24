//! A3 · transactional native writer (`docs/m1-interfaces.md` § A3).
//!
//! The only code in v2 that writes native files. Order (AGENTS.md, matches `native.rs`):
//! lock held by caller (`&TxLock`, refused when taken for other `LocalPaths`) and re-verify
//! every `before` → back up and persist a write-ahead journal with before and after nodes →
//! per node: same-directory temp file with the exact mode, fsync, rename, read back → baselines
//! and receipt → clear the journal. Unchanged nodes are not written. A change set that changes
//! neither bytes nor ownership produces no receipt and no state write at all; one that only
//! changes ownership produces an ownership-only receipt (`writes: 0`). Recovery only touches
//! nodes whose bytes match a journaled state; anything else is kept and reported.
//! Rollback is a reviewed write: `rollback_plan` (read-only) builds the inverse change set,
//! the service authorizes it and `apply` writes it with `reverts` set.
//!
//! The service holds the one TxLock across validation, publication and recovery.
//! Each node is atomic. A durable journal compensates across nodes on restart.
//!
//! A directory and a link take each other's place in the same transaction: the directory's own
//! nodes are ordinary changes (removed before it, created after it), and for the swap itself the
//! old node goes just before the staged new one is renamed in. "Nothing there" is therefore a
//! state of that path recovery knows and undoes. While the path is a link, what the change set
//! lists below it does not exist and is never looked up through the link.
//! Transaction order and recovery extracted from K/native.rs @ fb30d4a.
#[cfg(unix)]
mod nodes;
#[cfg(not(unix))]
#[path = "unsupported.rs"]
mod nodes;
mod places;
mod state;
mod switch;

pub use switch::{Switch, SwitchLink, SwitchNode, SwitchOutcome, SwitchReceipt};

use crate::{
    v2::contract::{
        plan::Fragment, receipt::tightened, Changeset, Code, DirLink, FileChange, LocalPaths,
        NodeState, Ownership, Receipt, ReceiptEntry, Recovery, RecoveryReport, TxLock,
    },
    Result,
};
use places::Places;
use state::{make_receipt, receipt_name, temp_path, Journal};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn changed() -> crate::Error {
    Code::ExternalChange
        .err("a native node changed; preserve the current files and review the plan")
}

// `NodeState` equality compares file modes and raw link target bytes (`demo` != `demo/`).
fn same(left: &Option<NodeState>, right: &Option<NodeState>) -> bool {
    left == right
}

/// Said by whatever cannot go on before an interrupted write is dealt with. Every operation that
/// writes does that first.
pub(crate) const UNFINISHED: &str = "上一次写入中途停了，还没有处理完；先运行一次同步";

#[derive(Debug, Clone)]
pub struct Writer {
    dir: PathBuf,
    fault: Option<fn(&str, &str) -> bool>,
}

impl Writer {
    /// Never touches the file system.
    pub fn new(paths: &LocalPaths) -> Self {
        Self {
            dir: paths.writer_state(),
            fault: None,
        }
    }

    /// State directory (journals, backups, baselines, receipts).
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Fault injection for contract tests. No environment or request toggles.
    #[doc(hidden)]
    pub fn with_fault(mut self, inject: fn(&str, &str) -> bool) -> Self {
        self.fault = Some(inject);
        self
    }

    fn checkpoint(&self, phase: &str, step: &str) -> Result<()> {
        if self.fault.is_some_and(|inject| inject(phase, step)) {
            return Err(Code::Io
                .err("injected writer interruption")
                .details(serde_json::json!({ "step": step })));
        }
        Ok(())
    }

    /// The lock must have been taken for the same `LocalPaths` as this writer (A3 · A6).
    fn check_lock(&self, lock: &TxLock) -> Result<()> {
        if lock.paths().writer_state() != self.dir {
            return Err(Code::Internal.err("the transaction lock belongs to other local paths"));
        }
        Ok(())
    }

    /// Shape and overlap checks that need no lock (also used by `rollback_plan`).
    fn validate_shape(&self, path: &Path) -> Result<()> {
        nodes::validate(path)?;
        let state = self
            .dir
            .parent()
            .ok_or_else(|| Code::OutOfScope.err("missing state directory"))?;
        if path.starts_with(state) || state.starts_with(path) {
            return Err(Code::OutOfScope.err("native nodes must not overlap transaction state"));
        }
        Ok(())
    }

    /// Full check under the lock through the service's `PathGuard` (`verify_node`: unapproved
    /// links on the way, 0.7 directories by name and identity; the leaf may be a link this
    /// writer manages).
    ///
    /// A path below a link or file of the same change set (`managed`) is not on disk and only
    /// gets the lexical checks: the node above it is checked itself, and no write reaches the
    /// path before a real directory is there.
    fn validate_path(&self, lock: &TxLock, managed: &BTreeSet<&Path>, path: &Path) -> Result<()> {
        self.validate_shape(path)?;
        if nodes::detached(managed, path) {
            return lock.guard().refuse(path);
        }
        lock.guard().verify_node(path)
    }

    /// Re-verify the whole batch, including unchanged nodes, before the first backup.
    /// `None` when neither bytes nor ownership change; an ownership-only change set stores a
    /// receipt with `writes: 0` and touches no native file.
    pub fn apply(&self, lock: &TxLock, changes: &Changeset) -> Result<Option<Receipt>> {
        self.check_lock(lock)?;
        self.check_pending()?;
        self.checkpoint("apply", "locked")?;
        changes.links.iter().try_for_each(DirLink::verify)?;
        let mut paths = BTreeSet::new();
        let managed = managed(changes);
        for c in &changes.changes {
            self.validate_path(lock, &managed, &c.path)
                .map_err(|e| at_node(&c.path, e))?;
            if !paths.insert(&c.path) {
                return Err(Code::Blocked.err("multiple changes for one native path"));
            }
            let now = nodes::read_among(&managed, &c.path).map_err(|e| at_node(&c.path, e))?;
            if !same(&now, &c.before) {
                return Err(changed());
            }
            if let Some(NodeState::File { mode, .. } | NodeState::DirMode { mode }) = &c.after {
                if mode & 0o7000 != 0 {
                    return Err(Code::Blocked.err("setuid, setgid and sticky bits are not written"));
                }
            }
            for node in [&c.before, &c.after] {
                if let Some(NodeState::Symlink { target }) = node {
                    if target.to_str().is_none()
                        || target.as_os_str().is_empty()
                        || target.as_os_str().as_encoded_bytes().contains(&0)
                    {
                        return Err(Code::OutOfScope.err("invalid link target"));
                    }
                }
            }
            check_directory(c)?;
        }
        validate_tree(changes)?;
        self.checkpoint("apply", "verified")?;

        if changes.is_noop() {
            if !changes.ownership_changed(&self.ownership()?) {
                return Ok(None);
            }
            let receipt =
                make_receipt(Uuid::new_v4().to_string(), changes, changes.reverts.clone())?;
            let seq = self.next_seq()?;
            nodes::private_dir(&self.dir)?;
            self.save_baselines(&receipt, changes)?;
            self.save("receipt", &receipt_name(seq, &receipt.id), &receipt)?;
            return Ok(Some(receipt));
        }
        let receipt = make_receipt(Uuid::new_v4().to_string(), changes, changes.reverts.clone())?;
        let seq = self.next_seq()?;
        nodes::private_dir(&self.dir)?;
        let places = Places::of(&self.dir, changes)?;
        let j = Journal {
            seq,
            receipt,
            changes: changes.clone(),
            places: Some(places.clone()),
        };
        self.prepare(&j)?;
        for i in execution_order(changes) {
            self.write_node(&j, i, None, &places)
                .map_err(|e| at_node(&changes.changes[i].path, e))?;
        }
        verify(changes, false)?;
        self.checkpoint("apply", "readback")?;
        self.finish(&j, true)?;
        Ok(Some(j.receipt))
    }

    fn next_seq(&self) -> Result<u64> {
        self.receipt_files()?
            .last()
            .map_or(0, |(seq, _)| *seq)
            .checked_add(1)
            .ok_or_else(|| Code::Internal.err("receipt sequence exhausted"))
    }

    /// Bring node `index` to its new state, or back from what recovery found there (`undo`).
    fn write_node(
        &self,
        j: &Journal,
        index: usize,
        undo: Option<&Option<NodeState>>,
        places: &Places,
    ) -> Result<()> {
        let c = &j.changes.changes[index];
        let (phase, from, to) = match undo {
            Some(current) => ("undo", current, &c.before),
            None => ("node", &c.before, &c.after),
        };
        let tmp = temp_path(j, index);
        let name = tmp
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Code::Internal.err("invalid staging name"))?;
        self.replace(phase, &c.path, from, to, name, Some(places))
    }

    /// Read-only inverse of receipt `id`. Every node it wrote must still be at the receipt's
    /// `after` (else `external_change`; permissions a later receipt only took from other accounts
    /// are no such change) and goes back to its backed-up `before`; an entry it
    /// did not write only gets its ownership back and keeps whatever bytes it has now. Each
    /// listed path gets the fragments it had before `id` (empty when none). A rollback is
    /// applied (and can itself be rolled back) like any other change set; `apply` re-verifies
    /// the bytes under the lock.
    pub fn rollback_plan(&self, id: &str) -> Result<Changeset> {
        self.rollback_plan_except(id, &|_| false)
    }

    /// [`Self::rollback_plan`] without the nodes `skip` names: they are neither checked nor
    /// restored, and keep their bytes and ownership. For bookkeeping a later write rebuilt
    /// (the effective ledger after a C4 round), which the caller rebases on its own.
    pub fn rollback_plan_except(
        &self,
        id: &str,
        skip: &dyn Fn(&Path) -> bool,
    ) -> Result<Changeset> {
        self.check_pending()?;
        let receipt = self
            .receipt(id)?
            .ok_or_else(|| Code::NotFound.err("receipt not found"))?;
        let earlier = self.ownership_until(Some(id))?;
        let mut changes = Changeset {
            changes: Vec::new(),
            reverts: Some(id.to_owned()),
            links: Vec::new(),
        };
        let managed = receipt.entries.iter().map(|e| e.path.as_path()).collect();
        for (index, entry) in receipt.entries.iter().enumerate().rev() {
            if skip(&entry.path) {
                continue;
            }
            self.validate_shape(&entry.path)?;
            let fragments = earlier.get(&entry.path).cloned().unwrap_or_default();
            if !entry.written && fragments == entry.fragments {
                continue;
            }
            let current = nodes::read_among(&managed, &entry.path)?;
            let after = if entry.written {
                if !entry.left(&current) && !self.only_tightened(id, entry, &current)? {
                    return Err(changed());
                }
                self.backup(id, index, entry)?
            } else {
                current.clone()
            };
            changes.changes.push(FileChange {
                path: entry.path.clone(),
                before: current,
                after,
                fragments,
            });
        }
        Ok(changes)
    }

    /// `current` is the file receipt `id` left, except that others lost permissions on it since
    /// ([`Receipt::tightens`]).
    fn only_tightened(
        &self,
        id: &str,
        entry: &ReceiptEntry,
        current: &Option<NodeState>,
    ) -> Result<bool> {
        let Some(file @ NodeState::File { .. }) = current else {
            return Ok(false);
        };
        let receipts = self.receipts()?;
        let later = receipts.iter().skip_while(|r| r.id != id).skip(1);
        let later: Vec<Receipt> = later.cloned().collect();
        Ok(tightened(&later, &entry.path, &entry.after) == Some(file.sha256()))
    }

    /// The node receipt `id` backed up before it wrote `path` (`None` when it created the
    /// node), re-verified against the receipt. `not_found` when the receipt did not write it.
    pub fn backed_up(&self, id: &str, path: &Path) -> Result<Option<NodeState>> {
        self.check_pending()?;
        let receipt = self
            .receipt(id)?
            .ok_or_else(|| Code::NotFound.err("receipt not found"))?;
        let (index, entry) = receipt
            .entries
            .iter()
            .enumerate()
            .find(|(_, e)| e.written && e.path == path)
            .ok_or_else(|| Code::NotFound.err("the receipt did not write this node"))?;
        self.backup(id, index, entry)
    }

    /// Refused while a native transaction or an apply round is unfinished: a read cannot
    /// recover it, and would judge half-written files.
    pub fn settled(&self) -> Result<()> {
        self.check_pending()?;
        if self.switch_pending()?.is_some() {
            return Err(Code::JournalPending.err(UNFINISHED));
        }
        Ok(())
    }

    /// When receipt `id` was stored, in seconds since the epoch, for display only.
    pub fn stored_at(&self, id: &str) -> Result<Option<u64>> {
        for (_, name) in self.receipt_files()? {
            if name.ends_with(&format!("-{id}.json")) {
                let written = std::fs::symlink_metadata(self.dir.join(&name))?.modified();
                return Ok(written
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()));
            }
        }
        Ok(None)
    }

    /// The node receipt `id` left at `path`, as stored when it was written: what a later hand
    /// edit is compared with. `None` when the receipt kept no copy (a link, a directory or a
    /// removed file).
    pub fn baseline(&self, id: &str, path: &Path) -> Result<Option<NodeState>> {
        let Some(receipt) = self.receipt(id)? else {
            return Ok(None);
        };
        match receipt.entries.iter().find(|e| e.path == path) {
            Some(entry) => self.stored_baseline(entry),
            None => Ok(None),
        }
    }

    /// Current ownership: for each path, the fragments of the newest receipt that lists it.
    pub fn ownership(&self) -> Result<Ownership> {
        self.ownership_until(None)
    }

    /// Ownership from receipts older than `stop` (all receipts when `None`).
    fn ownership_until(&self, stop: Option<&str>) -> Result<Ownership> {
        let mut owned = Ownership::new();
        for receipt in self.receipts()? {
            if stop == Some(receipt.id.as_str()) {
                break;
            }
            for mut entry in receipt.entries {
                // What a hand edit made of a directory is not its record: only a write, or the
                // first record of it, says what its permissions are.
                let recorded = owned.get(&entry.path).and_then(|f| whole(f)?.mode);
                let mode = match entry.written {
                    true => entry.after_mode,
                    false => recorded.or(entry.after_mode),
                };
                for f in &mut entry.fragments {
                    f.mode = mode.filter(|_| f.locator.is_none() && f.sha256.is_some());
                }
                owned.insert(entry.path, entry.fragments);
            }
        }
        Ok(owned)
    }

    /// The directories of an unfinished transaction, and those that are not where they were.
    fn places(&self, j: &Journal) -> (Places, Vec<PathBuf>) {
        j.places
            .as_ref()
            .map(|p| p.resume(&self.dir))
            .unwrap_or_default()
    }

    /// Directories an unfinished transaction wrote in that were moved or replaced since. What it
    /// wrote may be wherever they went, so it can be neither finished nor taken back.
    pub fn displaced(&self) -> Result<Vec<PathBuf>> {
        Ok(self.journal()?.map_or_else(Vec::new, |j| self.places(&j).1))
    }

    /// For a read, what keeps an unfinished transaction from being recovered: the directories
    /// of [`Self::displaced`], and the links and files somebody changed since.
    /// [`Self::recover`] looks again, and closer.
    pub fn stuck(&self) -> Result<Vec<PathBuf>> {
        let Some(j) = self.journal()? else {
            return Ok(Vec::new());
        };
        let mut paths = self.places(&j).1;
        let away = j.changes.links.iter().filter(|l| !l.leads());
        paths.extend(away.map(|l| l.link.clone()));
        let managed = managed(&j.changes);
        for c in &j.changes.changes {
            if paths.iter().any(|dir| c.path.starts_with(dir)) {
                continue;
            }
            let known = nodes::read_among(&managed, &c.path).is_ok_and(|now| {
                same(&now, &c.before) || same(&now, &c.after) || now.is_none() && c.swaps_kind()
            });
            if !known {
                paths.push(c.path.clone());
            }
        }
        Ok(paths)
    }

    /// Classify every node first. A single unknown state freezes the whole batch.
    pub fn recover(&self, lock: &TxLock) -> Result<RecoveryReport> {
        self.check_lock(lock)?;
        let Some(j) = self.journal()? else {
            return Ok(RecoveryReport {
                journal: None,
                action: Recovery::None,
            });
        };
        // Files under a directory that is not the one written in say nothing about it.
        let (places, displaced) = self.places(&j);
        let mut paths = displaced.clone();
        // Nor does what a landing read through a link that leads elsewhere by now.
        let away = j.changes.links.iter().filter(|l| !l.leads());
        paths.extend(away.map(|l| l.link.clone()));
        let mut complete = true;
        // What is at each node that has to go back.
        let mut undo: BTreeMap<usize, Option<NodeState>> = BTreeMap::new();
        let mut temps = Vec::new();
        let managed = managed(&j.changes);
        for (i, c) in j.changes.changes.iter().enumerate() {
            if displaced.iter().any(|dir| c.path.starts_with(dir)) {
                continue;
            }
            // A link that appeared on the way freezes the batch like any unknown state.
            match self.validate_path(lock, &managed, &c.path) {
                Ok(()) => {}
                Err(e) if Code::OutOfScope.is(&e) => {
                    paths.push(c.path.clone());
                    continue;
                }
                Err(e) => return Err(e),
            }
            match nodes::read_among(&managed, &c.path) {
                Ok(current) if same(&current, &c.after) => {
                    if !c.is_noop() {
                        undo.insert(i, current);
                    }
                }
                Ok(current) if same(&current, &c.before) => complete = false,
                // Between the two halves of a swap: the old node is gone, the new one not there.
                Ok(None) if c.swaps_kind() => {
                    complete = false;
                    undo.insert(i, None);
                }
                Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                _ => {
                    paths.push(c.path.clone());
                    continue;
                }
            }
            if !c.is_noop() && !nodes::detached(&managed, &c.path) {
                let tmp = temp_path(&j, i);
                match nodes::read(&tmp) {
                    Ok(None) => {}
                    Ok(node)
                        if same(&node, &c.before)
                            || same(&node, &c.after)
                            || partial(&node, &c.before)
                            || partial(&node, &c.after) =>
                    {
                        temps.push((tmp, node))
                    }
                    Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                    _ => paths.push(tmp),
                }
            }
        }
        if !complete {
            let mut removing = BTreeSet::new();
            for &i in undo.keys() {
                let c = &j.changes.changes[i];
                if c.before.is_none() {
                    removing.insert(c.path.as_path());
                }
            }
            removing.extend(temps.iter().map(|(path, _)| path.as_path()));
            for (&i, current) in &undo {
                let c = &j.changes.changes[i];
                if is_dir(current) && !is_dir(&c.before) && !others(&c.path, &removing)?.is_empty()
                {
                    paths.push(c.path.clone());
                }
            }
        }
        let journal = Some(j.receipt.id.clone());
        if !paths.is_empty() {
            return Ok(RecoveryReport {
                journal,
                action: Recovery::Blocked { paths },
            });
        }
        self.checkpoint("recover", "verified")?;
        for (tmp, node) in temps {
            self.replace("cleanup", &tmp, &node, &None, "", Some(&places))?;
        }
        let action = if complete {
            self.verify_backups(&j)?;
            Recovery::Completed {
                receipt: j.receipt.id.clone(),
            }
        } else {
            for i in execution_order(&j.changes).into_iter().rev() {
                if let Some(current) = undo.get(&i) {
                    self.write_node(&j, i, Some(current), &places)?;
                }
            }
            Recovery::RolledBack
        };
        // A crash in either direction could have followed rename but preceded fsync.
        for c in j.changes.effective() {
            if !nodes::detached(&managed, &c.path) {
                nodes::sync_parent(&c.path)?;
            }
        }
        verify(&j.changes, !complete)?;
        self.finish(&j, complete)?;
        Ok(RecoveryReport { journal, action })
    }

    /// One stored receipt. An untrusted ID is never used as a path.
    pub fn receipt(&self, id: &str) -> Result<Option<Receipt>> {
        for (_, name) in self.receipt_files()? {
            if name.ends_with(&format!("-{id}.json")) {
                let r = self.stored(&name)?;
                if r.id == id {
                    return Ok(Some(r));
                }
            }
        }
        Ok(None)
    }

    /// All stored receipts, oldest first.
    pub fn receipts(&self) -> Result<Vec<Receipt>> {
        self.receipt_files()?
            .into_iter()
            .map(|(_, name)| self.stored(&name))
            .collect()
    }
}

/// Whether `e` is about what is at one place, and not about the change set.
fn one_place(e: &crate::Error) -> bool {
    Code::Io.is(e) || Code::OutOfScope.is(e)
}

/// `e` with the node it is about.
fn at_node(path: &Path, e: crate::Error) -> crate::Error {
    if !one_place(&e) || e.details.is_some() {
        return e;
    }
    e.details(serde_json::json!({ "node": path }))
}

/// The node [`Writer::apply`] could not read or write, when it was just that one.
pub fn refused_node(e: &crate::Error) -> Option<PathBuf> {
    let node = e.details.as_ref()?.get("node")?.as_str()?;
    one_place(e).then(|| PathBuf::from(node))
}

/// A temporary file this transaction was still filling when the process ended: created
/// private (at most 0600) or already at the final mode, holding a prefix of the journaled
/// bytes. Its bytes are known, so recovery may remove it; anything else stays and blocks.
fn partial(temp: &Option<NodeState>, journaled: &Option<NodeState>) -> bool {
    match (temp, journaled) {
        (
            Some(NodeState::File { content, mode }),
            Some(NodeState::File {
                content: full,
                mode: target,
            }),
        ) => full.starts_with(content) && (mode == target || mode & !0o600 == 0),
        // Created private, not yet at the final permissions, and nothing is put in it.
        (Some(NodeState::DirMode { mode }), Some(NodeState::DirMode { .. })) => mode & !0o700 == 0,
        _ => false,
    }
}

/// The record of a node as a whole, when there is one.
fn whole(fragments: &[Fragment]) -> Option<&Fragment> {
    fragments.iter().find(|f| f.locator.is_none())
}

fn managed(changes: &Changeset) -> BTreeSet<&Path> {
    changes.changes.iter().map(|c| c.path.as_path()).collect()
}

fn is_dir(node: &Option<NodeState>) -> bool {
    node.as_ref().is_some_and(NodeState::is_dir)
}

/// What the writer can do with a directory: create it, remove it when it is empty, give it other
/// permissions, and let it and a link take each other's place when its permissions are known. It
/// can only come back when its owner may write into it.
fn check_directory(c: &FileChange) -> Result<()> {
    if c.swaps_kind() && !c.checked_swap() {
        return Err(Code::Blocked.err("cannot replace a directory with another node kind"));
    }
    match &c.before {
        Some(NodeState::DirMode { mode })
            if !c.is_noop() && (mode & 0o700 != 0o700 || mode & 0o7000 != 0) =>
        {
            Err(Code::Blocked
                .err("the permissions of a directory this would change cannot be restored")
                .details(serde_json::json!({ "path": c.path })))
        }
        _ => Ok(()),
    }
}

fn verify(changes: &Changeset, before: bool) -> Result<()> {
    let managed = managed(changes);
    for c in &changes.changes {
        let expected = if before { &c.before } else { &c.after };
        if !same(&nodes::read_among(&managed, &c.path)?, expected) {
            return Err(changed());
        }
    }
    Ok(())
}

/// What directory `path` holds besides the nodes in `removing`.
fn others(path: &Path, removing: &BTreeSet<&Path>) -> Result<Vec<PathBuf>> {
    Ok(nodes::names(path)?
        .iter()
        .map(|name| path.join(name))
        .filter(|child| !removing.contains(child.as_path()))
        .collect())
}

fn validate_tree(changes: &Changeset) -> Result<()> {
    let non_directories: BTreeSet<_> = changes
        .changes
        .iter()
        .filter(|c| !is_dir(&c.after))
        .map(|c| c.path.as_path())
        .collect();
    let removing = changes
        .effective()
        .filter(|c| c.after.is_none())
        .map(|c| c.path.as_path())
        .collect();
    for c in &changes.changes {
        if is_dir(&c.before) && !is_dir(&c.after) {
            let kept = others(&c.path, &removing)?;
            if !kept.is_empty() {
                return Err(changed().details(serde_json::json!({ "paths": kept })));
            }
        }
        if c.after.is_some()
            && c.path
                .ancestors()
                .skip(1)
                .any(|p| non_directories.contains(p))
        {
            return Err(Code::OutOfScope.err("planned parent is not a directory"));
        }
    }
    Ok(())
}

// Preserve plan order within each depth, but create parents before children
// and remove empty directories last. A link that becomes a directory counts as a parent, a
// directory that becomes a link as a removed one. Compensation uses the exact reverse.
fn execution_order(changes: &Changeset) -> Vec<usize> {
    let mut order: Vec<_> = changes
        .changes
        .iter()
        .enumerate()
        .filter_map(|(i, c)| (!c.is_noop()).then_some(i))
        .collect();
    order.sort_by_key(|&i| {
        let c = &changes.changes[i];
        match (is_dir(&c.before), is_dir(&c.after)) {
            (_, true) => (0, c.path.components().count()),
            (true, false) => (2, usize::MAX - c.path.components().count()),
            (false, false) => (1, 0),
        }
    });
    order
}

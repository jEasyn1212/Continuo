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
mod progress;
mod state;
mod switch;

pub use state::Earlier;
pub use switch::{Switch, SwitchLink, SwitchNode, SwitchOutcome, SwitchReceipt};

use crate::{
    v2::contract::{
        plan::Fragment, receipt::tightened, Changeset, Code, DirLink, FileChange, LocalPaths,
        NodeState, Ownership, Receipt, ReceiptEntry, Recovery, RecoveryReport, TxLock,
    },
    Result,
};
use places::Places;
use progress::LEFT;
use state::{make_receipt, receipt_name, temp_path, Journal};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// What a simulated interruption says: unlike a write that failed, nothing runs after it.
const INTERRUPTED: &str = "injected writer interruption";

fn changed() -> crate::Error {
    Code::ExternalChange
        .err("a native node changed; preserve the current files and review the plan")
}

// `NodeState` equality compares file modes and raw link target bytes (`demo` != `demo/`).
fn same(left: &Option<NodeState>, right: &Option<NodeState>) -> bool {
    left == right
}

/// One node of the pending transaction, as [`Writer::replace`] has to know it.
struct Step<'a> {
    /// Where the transaction writes.
    places: &'a Places,
    /// The node its write is recorded for ([`progress`]); `None` on the way back.
    begins: Option<usize>,
}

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
                .err(INTERRUPTED)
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
            // What plans a write names what is in the way there (see `transforms::check_owned`).
            if c.swaps_kind() && !c.checked_swap() {
                return Err(Code::Blocked.err("cannot replace a directory with another node kind"));
            }
            check_permissions(c)?;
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
            places: None,
        };
        self.prepare(&j, &places)?;
        let order = execution_order(changes);
        // The directories to be made or kept come first.
        let dirs = order.partition_point(|&i| is_dir(&changes.changes[i].after));
        for &i in &order[..dirs] {
            self.write_node(&j, i, None, &places)
                .map_err(|e| at_node(&changes.changes[i].path, e))?;
        }
        for &i in &order[dirs..] {
            let c = &changes.changes[i];
            if c.before.is_none() && c.after.is_some() {
                nodes::make_parent(&c.path).map_err(|e| at_node(&c.path, e))?;
            }
        }
        self.checkpoint("apply", "directories")?;
        let made = places.with_made(changes)?;
        if made != places {
            self.save_places(&j, &made)?;
        }
        for &i in &order[dirs..] {
            self.write_node(&j, i, None, &made)
                .map_err(|e| at_node(&changes.changes[i].path, e))?;
        }
        verify(changes, false, &[])?;
        self.checkpoint("apply", "readback")?;
        self.finish(&j, true)?;
        Ok(Some(j.receipt))
    }

    /// The first node of an unfinished write that is not at its new state. `None` when none is
    /// unfinished, or all of them are written.
    pub fn stopped_at(&self) -> Result<Option<PathBuf>> {
        let Some(j) = self.journal()? else {
            return Ok(None);
        };
        let managed = managed(&j.changes);
        for i in execution_order(&j.changes) {
            let c = &j.changes.changes[i];
            if !same(&nodes::read_among(&managed, &c.path)?, &c.after) {
                return Ok(Some(c.path.clone()));
            }
        }
        Ok(None)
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
        let step = Step {
            places,
            begins: undo.is_none().then_some(index),
        };
        self.replace(phase, &c.path, from, to, name, Some(step))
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
            return Err(Code::JournalPending.err("an earlier apply round is still pending"));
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

    /// The files an unfinished transaction has changed and not put back, and what it staged next
    /// to its nodes and did not take away.
    pub fn unfinished(&self) -> Result<Vec<PathBuf>> {
        let Some(j) = self.journal()? else {
            return Ok(Vec::new());
        };
        let managed = managed(&j.changes);
        let back = |c: &&FileChange| {
            nodes::read_among(&managed, &c.path).is_ok_and(|now| same(&now, &c.before))
        };
        let mut left: Vec<PathBuf> = (j.changes.effective())
            .filter(|c| !back(c))
            .map(|c| c.path.clone())
            .collect();
        let staged = |(i, c): (usize, &FileChange)| {
            let its = !c.is_noop() && !nodes::detached(&managed, &c.path);
            its.then(|| temp_path(&j, i))
        };
        let staged = j.changes.changes.iter().enumerate().filter_map(staged);
        left.extend(staged.filter(|tmp| tmp.symlink_metadata().is_ok()));
        Ok(left)
    }

    /// Classify every node first. A single unknown state freezes the whole batch, unless it is in
    /// a file this transaction has certainly not written: that one stays as it is and the others
    /// go back. When some cannot, the rest still do, and the error (`journal_pending`) names them.
    pub fn recover(&self, lock: &TxLock) -> Result<RecoveryReport> {
        self.check_lock(lock)?;
        let Some(j) = self.journal()? else {
            return Ok(RecoveryReport {
                journal: None,
                action: Recovery::None,
                kept: Vec::new(),
            });
        };
        // Files under a directory that is not the one written in say nothing about it.
        let (places, displaced) = self.places(&j)?;
        let mut paths = displaced.clone();
        // Nor does what a landing read through a link that leads elsewhere by now.
        let away = j.changes.links.iter().filter(|l| !l.leads());
        paths.extend(away.map(|l| l.link.clone()));
        let mut complete = true;
        // What is at each node that has to go back.
        let mut undo: BTreeMap<usize, Option<NodeState>> = BTreeMap::new();
        // What somebody else made of a node, and the nodes this transaction certainly did not
        // write: it never came to them, or the new one is still staged next to them.
        let mut theirs: BTreeMap<usize, Option<NodeState>> = BTreeMap::new();
        let progress = self.progress(&j)?;
        let order = execution_order(&j.changes);
        let mut unwritten: BTreeSet<usize> = order.iter().copied().collect();
        unwritten.retain(|i| progress.untouched(*i));
        let mut kept: Vec<usize> = Vec::new();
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
                // Somebody else did the same.
                Ok(current) if unwritten.contains(&i) && same(&current, &c.after) => {
                    complete = false;
                    kept.push(i);
                }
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
                Ok(current) => {
                    complete = false;
                    theirs.insert(i, current);
                }
                Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                Err(_) => {
                    paths.push(c.path.clone());
                    continue;
                }
            }
            if !c.is_noop() && !nodes::detached(&managed, &c.path) {
                let tmp = temp_path(&j, i);
                if let Some(most) = size(&c.before).max(size(&c.after)) {
                    if nodes::unfinished(&tmp, most).unwrap_or(false) {
                        temps.push((tmp, Left::Unfinished(most)));
                        continue;
                    }
                }
                // One that cannot be read is as unknown as one with other bytes.
                match nodes::read(&tmp) {
                    Ok(None) => {}
                    Ok(node)
                        if same(&node, &c.before)
                            || same(&node, &c.after)
                            || partial(&node, &c.before)
                            || partial(&node, &c.after) =>
                    {
                        if same(&node, &c.after) {
                            unwritten.insert(i);
                        }
                        temps.push((tmp, Left::Known(node)))
                    }
                    _ => paths.push(tmp),
                }
            }
        }
        for (i, current) in &theirs {
            let c = &j.changes.changes[*i];
            if left_alone(c, current, *i, &order, &undo, &unwritten) {
                kept.push(*i);
            } else {
                paths.push(c.path.clone());
            }
        }
        let path = |i: usize| &j.changes.changes[i].path;
        if !complete {
            let mut removing: BTreeSet<&Path> = undo
                .keys()
                .map(|&i| &j.changes.changes[i])
                .filter(|c| c.before.is_none())
                .map(|c| c.path.as_path())
                .collect();
            removing.extend(temps.iter().map(|(path, _)| path.as_path()));
            // The deepest first: a directory that stays keeps the one it is in.
            for i in order.iter().rev() {
                let c = &j.changes.changes[*i];
                if !undo.get(i).is_some_and(is_dir) || is_dir(&c.before) {
                    continue;
                }
                let left = others(&c.path, &removing)?;
                if left.is_empty() {
                    continue;
                }
                // A new directory that somebody else's file is in stays with it.
                let stays = |left: &PathBuf| kept.iter().any(|i| path(*i) == left);
                if c.before.is_none() && left.iter().all(stays) {
                    undo.remove(i);
                    removing.remove(c.path.as_path());
                    kept.push(*i);
                } else {
                    paths.push(c.path.clone());
                }
            }
        }
        let journal = Some(j.receipt.id.clone());
        if !paths.is_empty() {
            return Ok(RecoveryReport {
                journal,
                action: Recovery::Blocked { paths },
                kept: Vec::new(),
            });
        }
        self.checkpoint("recover", "verified")?;
        // Once what is staged is gone, the next recovery could not tell any more.
        for i in kept.iter().filter(|_| progress.known()) {
            self.note(LEFT, *i)?;
        }
        let kept: Vec<PathBuf> = kept.into_iter().map(|i| path(i).clone()).collect();
        // One that cannot go back, or go away, does not keep the others from it.
        let mut stuck: Vec<(PathBuf, crate::Error)> = Vec::new();
        for (tmp, left) in temps {
            let step = Step {
                places: &places,
                begins: None,
            };
            let gone = match left {
                Left::Known(node) => self.replace("cleanup", &tmp, &node, &None, "", Some(step)),
                Left::Unfinished(most) => self.discard(&tmp, most, &places),
            };
            match gone {
                Err(e) if e.message == INTERRUPTED => return Err(e),
                Err(e) => stuck.push((tmp, e)),
                Ok(()) => {}
            }
        }
        let action = if complete {
            if !stuck.is_empty() {
                return Err(not_back(&j.receipt.id, &stuck));
            }
            self.verify_backups(&j)?;
            Recovery::Completed {
                receipt: j.receipt.id.clone(),
            }
        } else {
            let mut recorded = self.saved_places(&j)?;
            for i in order.into_iter().rev() {
                let Some(current) = undo.get(&i) else {
                    continue;
                };
                let c = &j.changes.changes[i];
                // Directories go last. Once nothing of ours is left in one it made, that it is
                // missing says nothing any more.
                let empty = !stuck.iter().any(|(left, _)| left.starts_with(&c.path));
                let mut forgotten = Ok(());
                if let Some(recorded) = &mut recorded {
                    if empty && !is_dir(&c.before) && recorded.forget(&c.path) {
                        forgotten = self.save_places(&j, recorded);
                    }
                }
                match forgotten.and_then(|()| self.write_node(&j, i, Some(current), &places)) {
                    Err(e) if e.message == INTERRUPTED => return Err(e),
                    Err(e) => {
                        stuck.push((c.path.clone(), e));
                        // What is at the paths below a moved directory is not what was written.
                        if !self.places(&j)?.1.is_empty() {
                            break;
                        }
                    }
                    Ok(()) => {}
                }
            }
            if !stuck.is_empty() {
                return Err(not_back(&j.receipt.id, &stuck));
            }
            Recovery::RolledBack
        };
        // A crash in either direction could have followed rename but preceded fsync.
        for c in j.changes.effective() {
            if !nodes::detached(&managed, &c.path) {
                nodes::sync_parent(&c.path)?;
            }
        }
        verify(&j.changes, !complete, &kept)?;
        self.finish(&j, complete)?;
        Ok(RecoveryReport {
            journal,
            action,
            kept,
        })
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

/// What an interrupted write left at the name of a temporary file.
enum Left {
    /// A node of the journal.
    Known(Option<NodeState>),
    /// Something nobody could open so far ([`nodes::unfinished`]), of at most this many bytes.
    Unfinished(usize),
}

/// How much a file is to hold; `None` for anything else.
fn size(node: &Option<NodeState>) -> Option<usize> {
    match node {
        Some(NodeState::File { content, .. }) => Some(content.len()),
        _ => None,
    }
}

/// A temporary file an earlier version was still filling when the process ended: created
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

/// Whether the writer can put these permissions there and bring back the ones it finds: it can
/// create a directory, remove it when it is empty, give it other permissions, and let it and a
/// link take each other's place, but it only comes back when its owner may write into it. What
/// plans a write asks too, so that a preview does not promise what `apply` refuses.
pub fn check_permissions(c: &FileChange) -> Result<()> {
    if c.is_noop() {
        return Ok(());
    }
    let special = |node: &Option<NodeState>| match node {
        Some(NodeState::File { mode, .. }) => mode & 0o7000 != 0,
        _ => false,
    };
    let after_dir = matches!(&c.after, Some(NodeState::DirMode { mode }) if mode & 0o7000 != 0);
    if special(&c.before) || special(&c.after) || after_dir {
        return Err(special_permissions(
            c,
            "setuid, setgid and sticky bits are neither written nor brought back",
        ));
    }
    match &c.before {
        Some(NodeState::DirMode { mode }) if mode & 0o700 != 0o700 || mode & 0o7000 != 0 => {
            Err(special_permissions(
                c,
                "the permissions of a directory this would change cannot be brought back",
            ))
        }
        _ => Ok(()),
    }
}

fn special_permissions(c: &FileChange, message: &str) -> crate::Error {
    Code::Blocked.err(message).details(serde_json::json!({
        "path": c.path,
        "reason": "special_permissions",
    }))
}

/// Every node but those in `kept` is at its old (`before`) or new state.
fn verify(changes: &Changeset, before: bool, kept: &[PathBuf]) -> Result<()> {
    let managed = managed(changes);
    for c in &changes.changes {
        let expected = if before { &c.before } else { &c.after };
        if !kept.contains(&c.path) && !same(&nodes::read_among(&managed, &c.path)?, expected) {
            return Err(changed().details(serde_json::json!({ "paths": [c.path] })));
        }
    }
    Ok(())
}

/// Whether node `i`, which holds `current` and neither of its two states, can stay as it is while
/// the others go back: one that is `unwritten`, or that was to be removed as the last one so far,
/// whether or not it was. Any other node may have been written and changed since, so it cannot,
/// nor can a directory or what one took the place of.
fn left_alone(
    c: &FileChange,
    current: &Option<NodeState>,
    i: usize,
    order: &[usize],
    undo: &BTreeMap<usize, Option<NodeState>>,
    unwritten: &BTreeSet<usize>,
) -> bool {
    let Some(at) = order.iter().position(|o| *o == i) else {
        // It was not to be written at all.
        return is_dir(current) == is_dir(&c.before);
    };
    let last = || order.iter().rposition(|o| undo.contains_key(o));
    !c.swaps_kind()
        && !is_dir(current)
        && !is_dir(&c.before)
        && (unwritten.contains(&i) || c.after.is_none() && last().is_none_or(|w| w < at))
}

/// What could not be put back. The journal stays, so the next recovery tries again.
fn not_back(journal: &str, stuck: &[(PathBuf, crate::Error)]) -> crate::Error {
    let paths: Vec<_> = stuck.iter().map(|(path, _)| path).collect();
    let why: Vec<_> = stuck
        .iter()
        .map(|(path, e)| serde_json::json!({"path": path, "code": e.code, "reason": e.message}))
        .collect();
    Code::JournalPending
        .err("a write stopped halfway and some of its files could not be put back")
        .details(serde_json::json!({ "journal": journal, "paths": paths, "stuck": why }))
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

//! A3 · transactional native writer (docs/m1-interfaces.md).
//!
//! The service holds the one TxLock across validation, publication and recovery.
//! Each node is atomic. A durable journal compensates across nodes on restart.
//! Transaction order and recovery extracted from K/native.rs @ fb30d4a.
#[cfg(unix)]
mod nodes;
#[cfg(not(unix))]
#[path = "unsupported.rs"]
mod nodes;
mod state;

use crate::{
    v2::contract::{
        plan::node_sha256, Changeset, Code, FileChange, LegacyDirs, LocalPaths, NodeState, Receipt,
        Recovery, RecoveryReport, TxLock,
    },
    Result,
};
use state::{make_receipt, temp_path, Journal};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

fn changed() -> crate::Error {
    Code::ExternalChange
        .err("a native node changed; preserve the current files and review the plan")
}

// Path equality normalizes separators, but a symlink's stored target is raw data.
fn same(left: &Option<NodeState>, right: &Option<NodeState>) -> bool {
    match (left, right) {
        (Some(NodeState::Symlink { target: a }), Some(NodeState::Symlink { target: b })) => {
            a.as_os_str() == b.as_os_str()
        }
        _ => left == right,
    }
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

    /// State directory (journals, backups, receipts).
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
            return Err(Code::Io.err("injected writer interruption"));
        }
        Ok(())
    }

    fn validate_path(&self, path: &Path) -> Result<()> {
        nodes::validate(path)?;
        let state = self
            .dir
            .parent()
            .ok_or_else(|| Code::OutOfScope.err("missing state directory"))?;
        if path.starts_with(state) || state.starts_with(path) {
            return Err(Code::OutOfScope.err("native nodes must not overlap transaction state"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            LegacyDirs::from_env(Path::new(&home)).refuse(path)?;
        }
        Ok(())
    }

    /// Re-verify the whole batch, including unchanged nodes, before the first backup.
    pub fn apply(&self, lock: &TxLock, changes: &Changeset) -> Result<Receipt> {
        self.transact(lock, changes, None)
    }

    fn transact(
        &self,
        _lock: &TxLock,
        changes: &Changeset,
        reverts: Option<String>,
    ) -> Result<Receipt> {
        self.check_pending()?;
        self.checkpoint("apply", "locked")?;
        let mut paths = BTreeSet::new();
        for c in &changes.changes {
            self.validate_path(&c.path)?;
            if !paths.insert(&c.path) {
                return Err(Code::Blocked.err("multiple changes for one native path"));
            }
            if !same(&nodes::read(&c.path)?, &c.before) {
                return Err(changed());
            }
            if c.is_noop() && !same(&c.before, &c.after) {
                return Err(Code::Blocked.err("link targets differ in raw spelling"));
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
            // rename cannot switch a directory and a non-directory atomically.
            if c.before.is_some()
                && c.after.is_some()
                && matches!(c.before, Some(NodeState::Dir))
                    != matches!(c.after, Some(NodeState::Dir))
            {
                return Err(Code::Blocked
                    .err("cannot atomically replace a directory with another node kind"));
            }
        }
        validate_tree(changes)?;
        self.checkpoint("apply", "verified")?;

        let receipt = make_receipt(Uuid::new_v4().to_string(), changes, reverts);
        if changes.is_noop() {
            return Ok(receipt);
        }
        let seq = self
            .receipt_files()?
            .last()
            .map_or(0, |(seq, _)| *seq)
            .checked_add(1)
            .ok_or_else(|| Code::Internal.err("receipt sequence exhausted"))?;
        let j = Journal {
            seq,
            receipt,
            changes: changes.clone(),
        };
        self.prepare(&j)?;
        for i in execution_order(changes) {
            self.write_node(&j, i, false)?;
        }
        verify(changes, false)?;
        self.checkpoint("apply", "readback")?;
        self.finish(&j, true)?;
        Ok(j.receipt)
    }

    fn write_node(&self, j: &Journal, index: usize, undo: bool) -> Result<()> {
        let c = &j.changes.changes[index];
        let (phase, from, to) = if undo {
            ("undo", &c.after, &c.before)
        } else {
            ("node", &c.before, &c.after)
        };
        let tmp = temp_path(j, index);
        let name = tmp
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Code::Internal.err("invalid staging name"))?;
        self.replace(phase, &c.path, from, to, name)
    }

    /// Revert only nodes the original transaction actually wrote. A rollback
    /// gets its own backups, journal and receipt, and can itself be reverted.
    pub fn rollback(&self, lock: &TxLock, id: &str) -> Result<Receipt> {
        self.check_pending()?;
        let receipt = self
            .receipt(id)?
            .ok_or_else(|| Code::NotFound.err("receipt not found"))?;
        let mut changes = Changeset::default();
        for (index, entry) in receipt.entries.iter().enumerate().rev() {
            if !entry.written {
                continue;
            }
            self.validate_path(&entry.path)?;
            let current = nodes::read(&entry.path)?;
            if node_sha256(&current) != entry.after {
                return Err(changed());
            }
            changes.changes.push(FileChange {
                path: entry.path.clone(),
                locator: entry.locator.clone(),
                readers: entry.readers.clone(),
                before: current,
                after: self.backup(id, index, entry)?,
            });
        }
        self.transact(lock, &changes, Some(id.to_owned()))
    }

    /// Classify every node first. A single unknown state freezes the whole batch.
    pub fn recover(&self, _lock: &TxLock) -> Result<RecoveryReport> {
        let Some(j) = self.journal()? else {
            return Ok(RecoveryReport {
                journal: None,
                action: Recovery::None,
            });
        };
        let mut paths = Vec::new();
        let mut complete = true;
        let mut undo = BTreeSet::new();
        let mut temps = Vec::new();
        for (i, c) in j.changes.changes.iter().enumerate() {
            self.validate_path(&c.path)?;
            match nodes::read(&c.path) {
                Ok(current) if same(&current, &c.after) => {
                    if !c.is_noop() {
                        undo.insert(i);
                    }
                }
                Ok(current) if same(&current, &c.before) => complete = false,
                Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                _ => {
                    paths.push(c.path.clone());
                    continue;
                }
            }
            if !c.is_noop()
                && !matches!(
                    (&c.before, &c.after),
                    (Some(NodeState::Dir), _) | (_, Some(NodeState::Dir))
                )
            {
                let tmp = temp_path(&j, i);
                match nodes::read(&tmp) {
                    Ok(None) => {}
                    Ok(node) if same(&node, &c.before) || same(&node, &c.after) => {
                        temps.push((tmp, node))
                    }
                    Err(e) if !Code::OutOfScope.is(&e) => return Err(e),
                    _ => paths.push(tmp),
                }
            }
        }
        if !complete {
            let mut removing = BTreeSet::new();
            for &i in &undo {
                let c = &j.changes.changes[i];
                if c.before.is_none() {
                    removing.insert(c.path.as_path());
                }
            }
            removing.extend(temps.iter().map(|(path, _)| path.as_path()));
            for &i in &undo {
                let c = &j.changes.changes[i];
                if c.before.is_none()
                    && c.after == Some(NodeState::Dir)
                    && !can_remove(&c.path, &removing)?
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
            self.replace("cleanup", &tmp, &node, &None, "")?;
        }
        let action = if complete {
            self.verify_backups(&j)?;
            Recovery::Completed {
                receipt: j.receipt.id.clone(),
            }
        } else {
            for i in execution_order(&j.changes).into_iter().rev() {
                if undo.contains(&i) {
                    self.write_node(&j, i, true)?;
                }
            }
            Recovery::RolledBack
        };
        // A crash in either direction could have followed rename but preceded fsync.
        for c in j.changes.effective() {
            nodes::sync_parent(&c.path)?;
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

fn verify(changes: &Changeset, before: bool) -> Result<()> {
    for c in &changes.changes {
        let expected = if before { &c.before } else { &c.after };
        if node_sha256(&nodes::read(&c.path)?) != node_sha256(expected) {
            return Err(changed());
        }
    }
    Ok(())
}

fn can_remove(path: &Path, removing: &BTreeSet<&Path>) -> Result<bool> {
    Ok(nodes::names(path)?
        .iter()
        .all(|name| removing.contains(path.join(name).as_path())))
}

fn validate_tree(changes: &Changeset) -> Result<()> {
    let non_directories: BTreeSet<_> = changes
        .changes
        .iter()
        .filter(|c| c.after != Some(NodeState::Dir))
        .map(|c| c.path.as_path())
        .collect();
    let removing = changes
        .effective()
        .filter(|c| c.after.is_none())
        .map(|c| c.path.as_path())
        .collect();
    for c in &changes.changes {
        if c.before == Some(NodeState::Dir) && c.after.is_none() && !can_remove(&c.path, &removing)?
        {
            return Err(changed());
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
// and remove empty directories last. Compensation uses the exact reverse.
fn execution_order(changes: &Changeset) -> Vec<usize> {
    let mut order: Vec<_> = changes
        .changes
        .iter()
        .enumerate()
        .filter_map(|(i, c)| (!c.is_noop()).then_some(i))
        .collect();
    order.sort_by_key(|&i| {
        let c = &changes.changes[i];
        match (&c.before, &c.after) {
            (_, Some(NodeState::Dir)) => (0, c.path.components().count()),
            (Some(NodeState::Dir), _) => (2, usize::MAX - c.path.components().count()),
            _ => (1, 0),
        }
    });
    order
}

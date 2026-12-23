//! Stored copies past their retention (`docs/sync.md`: at least the 50 newest and at least 30
//! days). Every write keeps what was there before it (`backup-*`) and what it left
//! (`baseline-*`); this is the only code that removes them.
//!
//! Receipts and switch receipts stay. They hold paths and digests, no content, and are the
//! ownership record: which fragments are Continuo's, what a person released, the chain a
//! takeover is given back along, and which receipts belong to an apply record.
//!
//! The service decides what is still needed (`service/retention.rs`). Here only files a receipt
//! lists and whose bytes match its digests are removed, one by one under the lock. Every one of
//! them was already unneeded, so stopping anywhere in between leaves nothing half done.
use super::{
    nodes,
    state::{backup_name, baseline_name, copy_of, receipt_id},
    Receipt, Result, Writer,
};
use crate::v2::{
    contract::{plan::node_sha256, NodeState, TxLock},
    effective::{KEEP_RECORDS, KEEP_SECS},
};
use std::collections::BTreeSet;

/// One stored copy of entry `index` of a receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    /// What the write replaced: a rollback puts it back.
    Before,
    /// What the write left: a hand edit is compared with it.
    After,
}

impl Writer {
    /// Whether a receipt of [`Self::aged`] has copies left: a directory listing and, as a rule,
    /// the date of one file.
    pub fn any_aged(&self, now: u64) -> Result<bool> {
        let names = nodes::names(&self.dir)?;
        let copies: BTreeSet<&str> = names
            .iter()
            .filter_map(|name| copy_of(name.to_str()?))
            .collect();
        for name in self.behind()? {
            if receipt_id(&name).is_some_and(|id| copies.contains(id)) && self.old(&name, now)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Receipts stored at least 30 days before `now` and followed by at least 50 others.
    pub fn aged(&self, now: u64) -> Result<BTreeSet<String>> {
        let mut aged = BTreeSet::new();
        for name in self.behind()? {
            if self.old(&name, now)? {
                aged.extend(receipt_id(&name).map(str::to_owned));
            }
        }
        Ok(aged)
    }

    /// Receipt files behind the 50 newest, oldest first.
    fn behind(&self) -> Result<Vec<String>> {
        let mut files = self.receipt_files()?;
        files.truncate(files.len().saturating_sub(KEEP_RECORDS));
        Ok(files.into_iter().map(|(_, name)| name).collect())
    }

    fn old(&self, name: &str, now: u64) -> Result<bool> {
        let at = self.written_at(name)?;
        Ok(at.is_some_and(|at| now.saturating_sub(at) >= KEEP_SECS))
    }

    /// Whether every copy that rolling `receipt` back needs is still stored.
    pub fn restorable(&self, receipt: &Receipt) -> bool {
        receipt.entries.iter().all(|e| {
            e.backup
                .as_ref()
                .is_none_or(|name| std::fs::symlink_metadata(self.dir.join(name)).is_ok())
        })
    }

    /// Remove up to `limit` of `copies` that are still stored; the count says how many went.
    /// A copy that is not what its receipt recorded, or that is no plain file, is left alone.
    pub fn discard<'a>(
        &self,
        lock: &TxLock,
        copies: impl IntoIterator<Item = (&'a Receipt, usize, Side)>,
        limit: usize,
    ) -> Result<usize> {
        self.check_lock(lock)?;
        self.settled()?;
        let stored: BTreeSet<_> = nodes::names(&self.dir)?.into_iter().collect();
        let mut removed = 0;
        for (receipt, index, side) in copies {
            if removed == limit {
                break;
            }
            let entry = &receipt.entries[index];
            let (name, digest) = match side {
                Side::Before => (backup_name(&receipt.id, index), &entry.before),
                Side::After => (baseline_name(&receipt.id, index), &entry.after),
            };
            if !stored.contains(std::ffi::OsStr::new(&name)) {
                continue;
            }
            let node: Option<NodeState> = match self.load(&name) {
                Ok(node) => node,
                Err(_) => continue,
            };
            if node.is_none() || node_sha256(&node) != *digest {
                continue;
            }
            if nodes::remove(&self.dir.join(&name)).is_ok() {
                removed += 1;
                self.checkpoint("discard", "remove")?;
            }
        }
        if removed > 0 {
            nodes::sync_parent(&self.dir.join("journal.json"))?;
        }
        Ok(removed)
    }
}

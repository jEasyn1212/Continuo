//! Stored copies past their retention (`docs/sync.md`). Every write keeps what was there before
//! it (`backup-*`) and what it left (`baseline-*`); this is the only code that removes them.
//!
//! Receipts and switch receipts stay. They hold paths and digests, no content, and are the
//! ownership record: which fragments are Continuo's, what a person released, the chain a
//! takeover is given back along, and which receipts belong to an apply record.
//!
//! The service decides what is still needed (`service/retention.rs`). Here only files a receipt
//! lists under their exact names are removed, and what a write that never got a
//! receipt left behind; one by one under the lock. Every one of them was already unneeded, so
//! stopping anywhere in between leaves nothing half done.
use super::{
    nodes,
    state::{backup_name, baseline_name, copy_of, receipt_id, staged},
    Receipt, Result, Writer,
};
use crate::v2::{
    contract::{NodeState, ReceiptEntry, TxLock},
    effective::KEEP_SECS,
};
use std::{collections::BTreeSet, ffi::OsStr};

/// One stored copy of entry `index` of a receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    /// What the write replaced: a rollback puts it back.
    Before,
    /// What the write left: a hand edit is compared with it.
    After,
}

/// Unknown nodes are not expired descriptors. The writer rechecks both
/// kind and link count in the parent directory when removing a file.
fn removable(path: &std::path::Path) -> Result<bool> {
    let meta = std::fs::symlink_metadata(path)?;
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Ok(false);
    }
    Ok(meta.is_file())
}

impl Writer {
    /// Whether anything stored is 30 days old: a copy of a receipt of [`Self::aged`], or what
    /// [`Self::discard_leftovers`] removes. A directory listing and the dates of a few files.
    pub fn any_aged(&self, now: u64) -> Result<bool> {
        let names = nodes::names(&self.dir)?;
        let copies: BTreeSet<&str> = names
            .iter()
            .filter_map(|name| copy_of(name.to_str()?))
            .collect();
        for (_, name) in self.receipt_files()? {
            if receipt_id(&name).is_some_and(|id| copies.contains(id)) && self.old(&name, now)? {
                return Ok(true);
            }
        }
        Ok(!self.leftovers(now)?.is_empty())
    }

    /// Receipts stored at least 30 days before `now`.
    pub fn aged(&self, now: u64) -> Result<BTreeSet<String>> {
        let mut aged = BTreeSet::new();
        for (at, (seq, name)) in self.receipt_files()?.into_iter().enumerate() {
            // Receipts are never pruned. A gap makes later copies unsafe to classify.
            if seq != at as u64 + 1 {
                return Err(super::state::corrupt());
            }
            if self.old(&name, now)? {
                aged.extend(receipt_id(&name).map(str::to_owned));
            }
        }
        Ok(aged)
    }

    /// Files of writes that ended without a receipt, 30 days old: copies made for a write that
    /// was taken back or stopped before its journal, and files that were never moved into place.
    fn leftovers(&self, now: u64) -> Result<Vec<String>> {
        let receipts = self.receipt_files()?;
        let known: BTreeSet<&str> = (receipts.iter())
            .filter_map(|(_, name)| receipt_id(name))
            .collect();
        let mut out = Vec::new();
        for name in nodes::names(&self.dir)? {
            let Some(name) = name.to_str() else { continue };
            let left = copy_of(name).map_or_else(|| staged(name), |id| !known.contains(id));
            if left && self.old(name, now)? {
                out.push(name.to_owned());
            }
        }
        Ok(out)
    }

    fn old(&self, name: &str, now: u64) -> Result<bool> {
        let at = self.written_at(name)?;
        Ok(at.is_some_and(|at| now.saturating_sub(at) >= KEEP_SECS))
    }

    /// Names of the copies that are still stored.
    pub fn copies(&self) -> Result<BTreeSet<String>> {
        let names = nodes::names(&self.dir)?;
        let names = names.iter().filter_map(|name| name.to_str());
        Ok(names
            .filter(|name| copy_of(name).is_some())
            .map(str::to_owned)
            .collect())
    }

    /// Whether what `entry` replaced is still stored; nothing is missing when it was new.
    pub fn has_backup(&self, entry: &ReceiptEntry) -> bool {
        (entry.backup.as_ref())
            .is_none_or(|name| std::fs::symlink_metadata(self.dir.join(name)).is_ok())
    }

    /// Whether every copy that rolling `receipt` back needs is still stored.
    pub fn restorable(&self, receipt: &Receipt) -> bool {
        receipt.entries.iter().all(|e| self.has_backup(e))
    }

    /// One copy a receipt lists, when it is still stored and still what the receipt recorded.
    pub fn copy(&self, receipt: &Receipt, index: usize, side: Side) -> Option<NodeState> {
        let entry = &receipt.entries[index];
        let (name, digest) = match side {
            Side::Before => (backup_name(&receipt.id, index), &entry.before),
            Side::After => (baseline_name(&receipt.id, index), &entry.after),
        };
        let node = self.load_copy(&name).ok()?;
        node.filter(|n| Some(n.sha256()) == *digest)
    }

    /// Remove up to `limit` of `copies` that are still stored; the count says how many went.
    /// Without proof of expiry, leave unreadable or replaced descriptors alone.
    pub fn discard<'a>(
        &self,
        lock: &TxLock,
        copies: impl IntoIterator<Item = (&'a Receipt, usize, Side)>,
        limit: usize,
    ) -> Result<usize> {
        let known =
            copies.into_iter().filter(|&(r, i, side)| {
                let name = match side {
                    Side::Before => backup_name(&r.id, i),
                    Side::After => baseline_name(&r.id, i),
                };
                self.copy(r, i, side).is_some()
                    || self.retained_text(&name).ok().flatten().is_some_and(|id| {
                        crate::v2::effective::texts::read(&self.paths, &id).is_err()
                    })
            });
        self.discard_expired(lock, known, limit)
    }

    /// Retention already checked the age, ownership and live references.
    /// The receipt identifies the descriptor even when it is truncated.
    pub(crate) fn discard_expired<'a>(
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
            let name = match side {
                Side::Before => backup_name(&receipt.id, index),
                Side::After => baseline_name(&receipt.id, index),
            };
            let entry = &receipt.entries[index];
            let recorded = match side {
                Side::Before => &entry.backup,
                Side::After => &entry.baseline,
            };
            if recorded.as_ref() != Some(&name) || !stored.contains(OsStr::new(&name)) {
                continue;
            }
            let file = self.dir.join(&name);
            if removable(&file)? {
                nodes::remove(&file)?;
                removed += 1;
                self.checkpoint("discard", "remove")?;
            }
        }
        self.removed(removed)
    }

    /// Remove up to `limit` files of writes that ended without a receipt, 30 days old. With the
    /// lock held and no journal nothing can come back for them.
    pub fn discard_leftovers(&self, lock: &TxLock, now: u64, limit: usize) -> Result<usize> {
        self.check_lock(lock)?;
        self.settled()?;
        let mut removed = 0;
        for name in self.leftovers(now)? {
            if removed == limit {
                break;
            }
            let path = self.dir.join(name);
            if removable(&path)? {
                nodes::remove(&path)?;
                removed += 1;
                self.checkpoint("discard", "leftover")?;
            }
        }
        self.removed(removed)
    }

    fn removed(&self, count: usize) -> Result<usize> {
        if count > 0 {
            nodes::sync_parent(&self.dir.join("journal.json"))?;
        }
        Ok(count)
    }
}

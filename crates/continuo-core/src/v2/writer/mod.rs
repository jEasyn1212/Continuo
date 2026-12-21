//! A3 · unified transactional writer (`docs/m1-interfaces.md` § A3).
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
//! Extract the applicable logic from `native.rs` and `mcp/install.rs` by copying, never by
//! editing or calling those 0.7 modules. State lives only under `LocalPaths::writer_state()`.
//! Stub: every operation returns `not_implemented` before touching the file system.
use crate::{
    v2::contract::{
        not_implemented, Changeset, LocalPaths, Ownership, Receipt, RecoveryReport, TxLock,
    },
    Result,
};
use std::path::PathBuf;

const OWNER: &str = "A3";

#[derive(Debug, Clone)]
pub struct Writer {
    dir: PathBuf,
}

impl Writer {
    /// Never touches the file system.
    pub fn new(paths: &LocalPaths) -> Self {
        Self {
            dir: paths.writer_state(),
        }
    }

    /// State directory (journals, backups, baselines, receipts).
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Apply a change set (or a rollback plan, when `changes.reverts` is set). Returns the
    /// stored receipt, or `None` when neither bytes nor ownership changed. Errors:
    /// `journal_pending` (run `recover` first), `external_change` (a `before` no longer
    /// matches; nothing written), `out_of_scope` (symlinked parent, hard link, special file,
    /// legacy path), `internal_error` (lock from other `LocalPaths`), `io_error`.
    pub fn apply(&self, lock: &TxLock, changes: &Changeset) -> Result<Option<Receipt>> {
        let _ = (lock, changes);
        Err(not_implemented("writer::Writer::apply", OWNER))
    }

    /// Read-only inverse of receipt `id`: for every node it wrote, `before` = its recorded
    /// `after`, `after` = the backed-up `before`, fragments = the ownership recorded for that
    /// path before receipt `id` (empty when none). `reverts = Some(id)`. The current bytes are
    /// checked again by `apply` under the lock.
    pub fn rollback_plan(&self, id: &str) -> Result<Changeset> {
        let _ = id;
        Err(not_implemented("writer::Writer::rollback_plan", OWNER))
    }

    /// Finish or revert an interrupted transaction from its journal.
    pub fn recover(&self, lock: &TxLock) -> Result<RecoveryReport> {
        let _ = lock;
        Err(not_implemented("writer::Writer::recover", OWNER))
    }

    /// One stored receipt.
    pub fn receipt(&self, id: &str) -> Result<Option<Receipt>> {
        let _ = id;
        Err(not_implemented("writer::Writer::receipt", OWNER))
    }

    /// All stored receipts, oldest first.
    pub fn receipts(&self) -> Result<Vec<Receipt>> {
        Err(not_implemented("writer::Writer::receipts", OWNER))
    }

    /// Current ownership: for each path, the fragments of the newest receipt that lists it.
    pub fn ownership(&self) -> Result<Ownership> {
        Err(not_implemented("writer::Writer::ownership", OWNER))
    }
}

//! A3 · unified transactional writer (`docs/m1-interfaces.md` § A3).
//!
//! The only code in v2 that writes native files. Order (AGENTS.md, matches `native.rs`):
//! lock held by caller (`&TxLock`) and re-verify every `before` → back up and persist a
//! write-ahead journal with before and after bytes → per node: same-directory temp file, fsync,
//! rename, read back → receipt → clear the journal. Unchanged nodes are not written; a second
//! apply of the same change set reports `writes: 0`. Recovery only touches nodes whose bytes
//! match a journaled state; anything else is kept and reported (`external_change`).
//! Extract the applicable logic from `native.rs` and `mcp/install.rs` by copying, never by
//! editing or calling those 0.7 modules. State lives only under `LocalPaths::writer_state()`.
//! Stub: every operation returns `not_implemented` before touching the file system.
use crate::{
    v2::contract::{not_implemented, Changeset, LocalPaths, Receipt, RecoveryReport, TxLock},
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

    /// State directory (journals, backups, receipts).
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Apply a change set. Errors: `journal_pending` (run `recover` first),
    /// `external_change` (a `before` no longer matches; nothing written), `out_of_scope`
    /// (symlinked parent, hard link or special file on the way), `io_error`.
    pub fn apply(&self, lock: &TxLock, changes: &Changeset) -> Result<Receipt> {
        let _ = (lock, changes);
        Err(not_implemented("writer::Writer::apply", OWNER))
    }

    /// Restore every node of receipt `id` to its `before` state when it still matches `after`;
    /// otherwise `external_change` and nothing is touched. Returns the rollback's own receipt
    /// (`reverts = Some(id)`).
    pub fn rollback(&self, lock: &TxLock, id: &str) -> Result<Receipt> {
        let _ = (lock, id);
        Err(not_implemented("writer::Writer::rollback", OWNER))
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
}

//! `Receipt` (core-model 6.2): what the writer actually did, kept in local state and never in Git.
//! A receipt is written only after every node read back correctly; then the journal is cleared.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    /// UUIDv4 chosen by the writer.
    pub id: String,
    /// `Changeset::digest()` of the input.
    pub changeset: String,
    /// Nodes actually written. Re-applying the same change set yields 0.
    pub writes: usize,
    pub entries: Vec<ReceiptEntry>,
    /// For a rollback receipt, the receipt it reverted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverts: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptEntry {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// Ownership: expanded target IDs that read this resource.
    #[serde(default)]
    pub readers: Vec<String>,
    /// `NodeState::sha256()` before and after; `None` = absent.
    pub before: Option<String>,
    pub after: Option<String>,
    /// Writer-internal backup reference holding the `before` bytes, when there were any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// False when the node already matched `after`.
    pub written: bool,
}

/// Outcome of startup recovery from an unfinished journal (A3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    /// Journal ID that was found, if any.
    pub journal: Option<String>,
    pub action: Recovery,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Recovery {
    /// No journal.
    None,
    /// Every node was at its journaled `after` state; the receipt was completed.
    Completed { receipt: String },
    /// Nodes were returned to their journaled `before` state.
    RolledBack,
    /// Some node matches neither state; nothing was touched and the journal stays.
    Blocked { paths: Vec<PathBuf> },
}

/// What an adapter reads back from its own managed regions (`Adapter::read_owned`), for drift.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedState {
    pub regions: Vec<OwnedRegion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedRegion {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// Digest recorded in the receipt.
    pub recorded: Option<String>,
    /// Current text of the managed region (block body or key value), `None` when missing.
    pub current: Option<String>,
}

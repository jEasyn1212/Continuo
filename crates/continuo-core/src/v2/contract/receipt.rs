//! `Receipt` (core-model 6.2): what the writer actually did, kept in local state and never in Git.
//! A receipt is written only after every node read back correctly; then the journal is cleared.
//! Receipts also carry the ownership record (fragments per node). A change set that writes no
//! native bytes but changes ownership (for example a new reader of an existing block) gets an
//! ownership-only receipt with `writes: 0`; one that changes neither gets no receipt at all.
use super::plan::{dir_mode_changed, node_sha256, Fragment, NodeState};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    /// UUIDv4 chosen by the writer. Every returned receipt is stored and can be rolled back.
    pub id: String,
    /// `Changeset::digest()` of the input.
    pub changeset: String,
    /// Native nodes actually written. Re-applying the same change set yields no receipt.
    pub writes: usize,
    pub entries: Vec<ReceiptEntry>,
    /// The landing the owner rebuilt. Its inverse restores files, never the
    /// damaged effective record it superseded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebuilt: Option<String>,
    /// For a rollback receipt, the receipt it reverted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverts: Option<String>,
    /// All this did was take permissions on files from other accounts. A rollback never gives
    /// them back, and one of an earlier receipt looks past this one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tightens: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptEntry {
    pub path: PathBuf,
    /// `NodeState::sha256()` before and after; `None` = absent.
    pub before: Option<String>,
    pub after: Option<String>,
    /// Permissions of a directory before and after, which its digest does not cover. Receipts of
    /// earlier versions do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_mode: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_mode: Option<u32>,
    /// Writer-internal reference to the stored `before` node, when it was written over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// Writer-internal reference to the stored `after` node: the baseline B8 compares hand
    /// edits against and C4 restores fragments from. Present whenever `after` is a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    /// False when the node already matched `after`.
    pub written: bool,
    /// Ownership after this receipt: one record per managed region.
    #[serde(default)]
    pub fragments: Vec<Fragment>,
}

/// The digest at `path` once the `later` receipts that only took permissions from other accounts
/// followed the one that left it at `digest`.
pub fn tightened(later: &[Receipt], path: &Path, digest: &Option<String>) -> Option<String> {
    let mut at = digest.clone();
    for entry in later.iter().filter(|r| r.tightens).flat_map(|r| &r.entries) {
        if entry.path == path && entry.before == at {
            at.clone_from(&entry.after);
        }
    }
    at
}

impl ReceiptEntry {
    /// `node` is what this entry left at its path.
    pub fn left(&self, node: &Option<NodeState>) -> bool {
        node_sha256(node) == self.after && !dir_mode_changed(node.as_ref(), self.after_mode)
    }
}

/// Outcome of startup recovery from an unfinished journal (A3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    /// Journal ID that was found, if any.
    pub journal: Option<String>,
    pub action: Recovery,
    /// With `RolledBack`: nodes the transaction had not written yet and somebody else changed,
    /// and new directories those are in. They were left as they are; everything else is back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<PathBuf>,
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
    /// A node that was written, or may have been, matches neither state; nothing was touched and
    /// the journal stays.
    Blocked { paths: Vec<PathBuf> },
}

/// What an adapter reads back from its own managed regions (`Adapter::read_owned`), for drift.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedState {
    pub regions: Vec<OwnedRegion>,
}

/// One fragment as recorded and as found now. Both digests use the fragment rule of
/// `plan::Fragment::sha256`, so `recorded == current` means no hand edit inside the region.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedRegion {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// Fragment digest recorded in the receipt.
    pub recorded: Option<String>,
    /// Fragment digest now; `None` when the region is missing.
    pub current: Option<String>,
    /// Current text of the region, for review. Never shown when it matches a credential rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

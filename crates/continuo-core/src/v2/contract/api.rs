//! Response bodies (`data` in the envelope) of the batch-1 operations. Every interface returns
//! `{"api_version": "2", "ok": true, "data": <one of these>}` or
//! `{"api_version": "2", "ok": false, "error": {"code", "message", "details"?}}`.
//! Request parameters are the catalog schemas. Later packages add their response types here
//! through the integrator.
use super::{
    adapter::Instance,
    effects::{Effects, Tier},
    import::{Column, EntryKind, Skipped, SourceRef},
    plan::{Budget, Degradation},
    receipt::Recovery,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const API_VERSION: &str = "2";

/// `system.version`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub version: String,
    pub api_version: String,
    /// Data repository format (`continuo.toml` `format`).
    pub format: u32,
    /// How this build verifies the device owner for high-risk confirmations: `macos`,
    /// `unavailable` (not macOS), or `test-double` for a test build that must never be shipped
    /// (`contract::owner::mode`, review B M3 recheck F6).
    #[serde(default)]
    pub owner_auth: String,
}

/// One row of `system.describe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationView {
    pub method: String,
    pub tool: String,
    pub description: String,
    pub owner: String,
    pub write: bool,
    pub network: bool,
    pub admin: bool,
    /// `never`, `if_high_risk` or `always`.
    pub confirm: String,
    /// False until a handler is registered; calling it returns `not_implemented`.
    pub implemented: bool,
    pub input_schema: serde_json::Value,
}

/// `system.describe`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Describe {
    pub api_version: String,
    /// Only operations the caller's policy enables.
    pub operations: Vec<OperationView>,
}

/// `repo.init`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Init {
    pub repo_id: String,
    /// Active worktree.
    pub repo: PathBuf,
    pub staging: PathBuf,
    pub commit: String,
}

/// `local.scan`. An instance whose agent did not say its version this time also carries
/// `no_answer: true`; for a page that does not wait it may be `asking: true` first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scan {
    pub instances: Vec<Instance>,
}

/// One importable item as shown in the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreviewItem {
    pub kind: EntryKind,
    pub id: String,
    pub source: SourceRef,
    /// Repository path the item becomes, e.g. `notes/guardrails.md`.
    pub target: String,
    /// `sha256_hex` of the exact bytes that will be committed.
    pub sha256: String,
    pub column: Column,
}

/// Summary of one repository file in a change set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoFileSummary {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// `import.preview`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPreview {
    /// Pass back as `preview` to `import.commit`; changes whenever sources, the selection, the
    /// library or `parent` change.
    pub digest: String,
    pub agent: String,
    pub root: PathBuf,
    /// Staging `main` the change set applies to (`RepoChangeset::parent`).
    pub parent: Option<String>,
    pub items: Vec<ImportPreviewItem>,
    /// Effects of everything offered for import; batch 1 imports nothing with effects.
    pub effects: Effects,
    pub skipped: Vec<Skipped>,
    /// Exactly the repository files the commit will write.
    pub changes: Vec<RepoFileSummary>,
}

/// `import.commit`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCommit {
    pub commit: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Create,
    Modify,
    Remove,
    Unchanged,
}

impl Change {
    /// From whether the node exists before and after, and whether nothing changes.
    pub fn between(before: bool, after: bool, noop: bool) -> Self {
        match (before, after) {
            _ if noop => Self::Unchanged,
            (false, _) => Self::Create,
            (_, false) => Self::Remove,
            _ => Self::Modify,
        }
    }
}

/// One native node in a plan or apply result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSummary {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    pub change: Change,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Unified diff for text files; changed key names only for structured files. Screened and
    /// bounded by `v2::diff`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    /// `diff` was cut, or left out, because of its size.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

/// The folder of a skill nothing uses any more that stays as a whole, because something in it
/// is not as Continuo wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptPackage {
    pub path: PathBuf,
    /// The skill it was installed for.
    pub entry: String,
    /// Targets that no longer use it.
    pub targets: Vec<String>,
    /// What keeps it. A folder Continuo did not write is named without what it holds.
    pub files: Vec<KeptFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptFile {
    pub path: PathBuf,
    pub reason: KeptReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptReason {
    /// Continuo did not write it.
    Foreign,
    /// Continuo wrote it, and it changed since.
    Edited,
}

/// `local.plan`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanPreview {
    pub layout: String,
    pub targets: Vec<String>,
    /// `ConfirmationBinding::digest()`; pass as `plan` to `local.apply`, or pre-approve it in
    /// the App. Any change to inputs or native bytes changes it.
    pub binding: String,
    pub tier: Tier,
    pub effects: Effects,
    pub degradations: Vec<Degradation>,
    pub budget: Budget,
    pub manual_steps: Vec<String>,
    #[serde(default)]
    pub kept_packages: Vec<KeptPackage>,
    pub files: Vec<FileSummary>,
}

/// `local.apply`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Apply {
    /// Original native file to verified backup of its bytes, both relative to home.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub backups: std::collections::BTreeMap<String, String>,
    /// Stored receipt; `None` when neither native bytes nor ownership changed (nothing was
    /// written or recorded, so there is nothing to roll back).
    pub receipt: Option<String>,
    /// Native nodes written; 0 for an ownership-only receipt or no receipt.
    pub writes: usize,
    pub files: Vec<FileSummary>,
    /// What startup recovery did before applying, if a journal was pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Recovery>,
    /// What that recovery left as somebody else changed it, as `~/…`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
}

/// `local.rollback`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rollback {
    pub receipt: String,
    pub reverted: String,
    pub writes: usize,
    pub files: Vec<FileSummary>,
    /// What stays in the files, or did not come back with them, and what to do about it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_steps: Vec<String>,
}

/// `sync.run`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRun {
    /// Local `main` after the run.
    pub head: String,
    /// Remote `main` after the run; `None` when no remote is configured.
    pub remote: Option<String>,
    pub pushed: bool,
}

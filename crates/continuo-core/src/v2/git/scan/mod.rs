//! A5 · pre-commit and pre-push checks (`docs/m1-interfaces.md` § A5).
//!
//! Refuse secret values, absolute local paths, symlinks, unreviewed binaries and paths outside
//! the format-1 whitelist (`format_v1::validate` covers the whole-tree rules). Findings name the
//! path, rule and commit only, never the matched bytes. Stub: both checks return
//! `not_implemented`.
use crate::{
    v2::{
        contract::{not_implemented, RepoChangeset},
        git::control::Git,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

const OWNER: &str = "A5";

/// One reason a commit or push was refused (`scan_rejected` details carry a list of these).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub path: String,
    /// `secret_value`, `absolute_path`, `symlink`, `unreviewed_binary`, `unknown_path`, …
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// Check the exact bytes about to be committed on top of `base` (the staging tree root, or
/// `None` for the first commit). Err `scan_rejected` with `details.findings`.
pub fn precommit(changes: &RepoChangeset, base: Option<&Path>) -> Result<()> {
    let _ = (changes, base);
    Err(not_implemented("git::scan::precommit", OWNER))
}

/// Check every commit reachable from `head` and not from `remote` (all outgoing history).
pub fn outgoing(git: &Git, repo: &Path, remote: Option<&str>, head: &str) -> Result<()> {
    let _ = (git, repo, remote, head);
    Err(not_implemented("git::scan::outgoing", OWNER))
}

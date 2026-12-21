//! A1 · minimal library read and write over a format-1 tree (`docs/m1-interfaces.md` § A1).
//!
//! Reads come from a checked-out tree (the active worktree); writes are returned as
//! `RepoFileChange`s for A5 to commit, never written into the active worktree directly.
//! `materialize` writes a change set into a plain directory for tests and fresh trees.
//! Reuse `crate::format_v1` for parsing and validation (A1 owns `format_v1/` in batch 1).
//! Stub: every function returns `not_implemented` before touching the file system.
use crate::{
    format_v1::Set,
    v2::contract::{not_implemented, RepoChangeset, RepoFileChange},
    Result,
};
use std::path::{Path, PathBuf};

const OWNER: &str = "A1";

/// An opened format-1 library. Private fields are A1's to change.
#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    repo_id: String,
    common: String,
}

impl Library {
    /// Open a tree: read `continuo.toml`, require `format = 1` and a UUIDv4 `repo_id`.
    /// Errors: `invalid_format_v1`, `not_found`, `legacy_path_refused` is checked by the caller.
    pub fn open(root: &Path) -> Result<Self> {
        let _ = root;
        Err(not_implemented("library::Library::open", OWNER))
    }

    /// Change set of a new empty library: `continuo.toml` (format 1, `repo_id`, `common`),
    /// an empty `sets/<common>.toml` and the fixed `.gitattributes` (`format_v1::GITATTRIBUTES`).
    pub fn init_changeset(repo_id: &str, common: &str) -> Result<RepoChangeset> {
        let _ = (repo_id, common);
        Err(not_implemented("library::Library::init_changeset", OWNER))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn repo_id(&self) -> &str {
        &self.repo_id
    }

    /// ID of the common set.
    pub fn common(&self) -> &str {
        &self.common
    }

    /// Full Markdown of `notes/<id>.md`, `None` when absent. Encrypted notes → `blocked` in M1 batch 1.
    pub fn note(&self, id: &str) -> Result<Option<String>> {
        let _ = id;
        Err(not_implemented("library::Library::note", OWNER))
    }

    /// Parsed `sets/<id>.toml`, `None` when absent. Order of every array is kept.
    pub fn set(&self, id: &str) -> Result<Option<Set>> {
        let _ = id;
        Err(not_implemented("library::Library::set", OWNER))
    }

    /// Change that writes `notes/<id>.md` with exactly `markdown`; `before` is the current digest.
    pub fn put_note(&self, id: &str, markdown: &str) -> Result<RepoFileChange> {
        let _ = (id, markdown);
        Err(not_implemented("library::Library::put_note", OWNER))
    }

    /// Change that writes `sets/<id>.toml` in the canonical form of format v1 section 3.
    pub fn put_set(&self, id: &str, set: &Set) -> Result<RepoFileChange> {
        let _ = (id, set);
        Err(not_implemented("library::Library::put_set", OWNER))
    }

    /// Whole-tree format-1 validation (`format_v1::validate`).
    pub fn validate(&self) -> Result<()> {
        Err(not_implemented("library::Library::validate", OWNER))
    }
}

/// Write a change set into a plain directory (tests, fresh trees). Verifies each `before`
/// digest, refuses paths that are absolute, contain `..` or leave `root`.
pub fn materialize(root: &Path, changes: &RepoChangeset) -> Result<()> {
    let _ = (root, changes);
    Err(not_implemented("library::materialize", OWNER))
}

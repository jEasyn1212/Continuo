//! A5 · staging repository, commits from confirmed bytes and fast-forward push
//! (`docs/m1-interfaces.md` § A5).
//!
//! The staging repository (`LocalPaths::staging()`) is a bare repository holding `main`; the
//! active worktree is its linked worktree, a detached checkout (`git worktree add --detach`,
//! so the worktree root has a `.git` file). Commits are built with an isolated index from exactly the bytes in a
//! `RepoChangeset` (never `git add -A`), after `scan::precommit`. Push runs `scan::outgoing`
//! first, only fast-forwards `main`, never forces, and stops on a race (`push_rejected`).
//! Every mutating method takes `&TxLock` and refuses one taken for other `LocalPaths`.
//! Bookkeeping, including a journal for commit-then-checkout, lives under
//! `LocalPaths::git_state()`; `recover` finishes or reverts an interrupted step and runs before
//! every mutating operation.
//! Stub: every method returns `not_implemented` before touching the file system.
use crate::{
    v2::{
        contract::{not_implemented, LocalPaths, RepoChangeset, TxLock},
        git::control::Git,
    },
    Result,
};
use std::path::{Path, PathBuf};

const OWNER: &str = "A5";

#[derive(Debug, Clone)]
pub struct Staging {
    dir: PathBuf,
    git: Git,
}

/// Result of a push attempt that did not fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pushed {
    /// Remote `main` after the push.
    pub remote: String,
    /// False when the remote already had `head`.
    pub updated: bool,
}

impl Staging {
    /// Never touches the file system.
    pub fn new(paths: &LocalPaths, git: Git) -> Self {
        Self {
            dir: paths.staging(),
            git,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Create the staging repository with branch `main`, fixed config and no hooks.
    pub fn init(&self, lock: &TxLock) -> Result<()> {
        let _ = (lock, &self.git);
        Err(not_implemented("git::publish::Staging::init", OWNER))
    }

    /// Current `main`, `None` before the first commit.
    pub fn head(&self) -> Result<Option<String>> {
        Err(not_implemented("git::publish::Staging::head", OWNER))
    }

    /// Commit exactly `changes` on top of `changes.parent`: `main` must still be that commit
    /// (`plan_changed` otherwise), every `before` must match the parent tree in bytes and mode,
    /// the index is built from the parent tree plus these blobs only, and `main` moves with an
    /// old-value check (`update-ref main <new> <parent>`).
    pub fn commit(&self, lock: &TxLock, changes: &RepoChangeset) -> Result<String> {
        let _ = (lock, changes);
        Err(not_implemented("git::publish::Staging::commit", OWNER))
    }

    /// Point the active worktree at `commit` as a detached checkout, creating it if needed.
    pub fn checkout(&self, lock: &TxLock, worktree: &Path, commit: &str) -> Result<()> {
        let _ = (lock, worktree, commit);
        Err(not_implemented("git::publish::Staging::checkout", OWNER))
    }

    /// Set the remote URL (no credentials in it). Batch 1: only a local bare repository
    /// (absolute path or `file://`); anything else is `blocked` until C1 verifies privacy.
    pub fn set_remote(&self, lock: &TxLock, url: &str) -> Result<()> {
        let _ = (lock, url);
        Err(not_implemented("git::publish::Staging::set_remote", OWNER))
    }

    /// Configured remote URL, `None` when no remote is set. Read-only; `sync.run` skips the
    /// push when this is `None`.
    pub fn remote(&self) -> Result<Option<String>> {
        Err(not_implemented("git::publish::Staging::remote", OWNER))
    }

    /// Scan outgoing history, then fast-forward push `main`. No remote → `not_found`.
    pub fn push(&self, lock: &TxLock) -> Result<Pushed> {
        let _ = lock;
        Err(not_implemented("git::publish::Staging::push", OWNER))
    }

    /// Finish or revert an interrupted commit, checkout or push bookkeeping step from the
    /// Git journal. Only touches refs and worktrees that match a journaled state.
    pub fn recover(&self, lock: &TxLock) -> Result<()> {
        let _ = lock;
        Err(not_implemented("git::publish::Staging::recover", OWNER))
    }
}

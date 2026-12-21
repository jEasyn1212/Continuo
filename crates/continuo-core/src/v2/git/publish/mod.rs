//! A5 · staging repository, commits from confirmed bytes and fast-forward push
//! (`docs/m1-interfaces.md` § A5).
//!
//! The staging repository (`LocalPaths::staging()`) holds `main`; the active worktree is a
//! detached checkout. Commits are built with an isolated index from exactly the bytes in a
//! `RepoChangeset` (never `git add -A`), after `scan::precommit`. Push runs `scan::outgoing`
//! first, only fast-forwards `main`, never forces, and stops on a race (`push_rejected`).
//! Every mutating method takes `&TxLock`. Bookkeeping lives under `LocalPaths::git_state()`.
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

    /// Commit exactly `changes` on top of `main` (each `before` must match) and advance `main`.
    pub fn commit(&self, lock: &TxLock, changes: &RepoChangeset) -> Result<String> {
        let _ = (lock, changes);
        Err(not_implemented("git::publish::Staging::commit", OWNER))
    }

    /// Point the active worktree at `commit` as a detached checkout, creating it if needed.
    pub fn checkout(&self, lock: &TxLock, worktree: &Path, commit: &str) -> Result<()> {
        let _ = (lock, worktree, commit);
        Err(not_implemented("git::publish::Staging::checkout", OWNER))
    }

    /// Set the remote URL (no credentials in it).
    pub fn set_remote(&self, lock: &TxLock, url: &str) -> Result<()> {
        let _ = (lock, url);
        Err(not_implemented("git::publish::Staging::set_remote", OWNER))
    }

    /// Scan outgoing history, then fast-forward push `main`.
    pub fn push(&self, lock: &TxLock) -> Result<Pushed> {
        let _ = lock;
        Err(not_implemented("git::publish::Staging::push", OWNER))
    }
}

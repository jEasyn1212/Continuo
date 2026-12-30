//! A5/C1 · isolated history, validated incoming trees and fast-forward publication
//! (`docs/m1-interfaces.md` § A5).
//!
//! The staging repository (`LocalPaths::staging()`) holds `main`; the active worktree is a
//! detached checkout. Commits are built with an isolated index from exactly the bytes in a
//! `RepoChangeset` (never `git add -A`), on top of the change set's `parent`, after
//! `scan::precommit`. Push runs `scan::outgoing` first, only fast-forwards `main`, never
//! forces, and stops on a race (`push_rejected`). Remote approval and the trusted history anchor
//! are checked independently. Receiving never switches a worktree.
//! Every mutating method takes `&TxLock` and refuses one taken for other `LocalPaths`. The
//! network steps of a sync round (`observe`, `send`, `arrived`) take `&RoundLock` instead: they
//! add objects and move `refs/continuo/fetched`, nothing any other operation reads.
//! Bookkeeping lives under `LocalPaths::git_state()`; `recover` clears scratch files an
//! interrupted call left there (each commit, checkout and push is otherwise atomic on its own).
//!
//! Layout: `staging/` is a bare repository (`--template=` so no hooks are copied) with branch
//! `main` and fixed configuration. The active worktree is a linked worktree of it
//! (`git worktree add --detach`), so its root `.git` is a file pointing at
//! `staging/worktrees/<name>`. Each commit reads `main` into a fresh index file
//! `state/git/tree-<uuid>/index`, feeds the confirmed blobs with `hash-object -w --no-filters` and
//! `update-index --index-info` (removals as mode 0), re-reads the index and blobs to prove nothing else was staged
//! and no byte was converted, then `write-tree`, `commit-tree` and `update-ref` with the old
//! value. The last commit known to be on the remote is `state/git/remote.json`.
mod leftover;

use crate::{
    format_v1::{self, Fault, Set, Slip},
    v2::{
        contract::{
            cancel, digest_json, sha256_hex, Code, Confirmation, ConfirmationBinding, EntryKind,
            LocalPaths, PathGuard, RepoBlob, RepoChangeset, RepoEntry, RepoFileChange, RoundLock,
            TxLock,
        },
        git::{
            control::{
                self, export_tree, failure, ls_tree, read, read_blobs, safe_relative, Entry, Git,
            },
            scan,
        },
        secrets::sealed::{self, Opener},
        service::ServiceEnv,
        writer::begun,
    },
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

/// Largest blob read back from the staging repository (matches the scan limit).
const MAX_BLOB: u64 = 50 * 1024 * 1024;
const MAIN: &str = "refs/heads/main";

/// An isolated export of one commit (`Staging::export`), removed on drop.
pub struct Export(Scratch);

impl Export {
    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

#[derive(Debug, Clone)]
pub struct Staging {
    dir: PathBuf,
    state: PathBuf,
    git: Git,
    /// This machine's roots and trusted `repo_id` for the commit and push checks (A6).
    host: scan::Host,
    /// Physical check of the staging and state directories for calls without a lock.
    guard: Option<PathGuard>,
    /// Opens encrypted entries in memory for `clear`; nothing else in here decrypts.
    opener: Option<std::sync::Arc<Opener>>,
    /// Test synchronization point, called with the staging directory and a step name.
    hook: Option<fn(&Path, &str)>,
    visibility: fn(&str) -> Result<Visibility>,
}

/// See [`Staging::last_change`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct LastChange {
    pub commit: String,
    /// Seconds since the epoch.
    pub at: u64,
    /// Made with something else than Continuo: on the web, or with Git.
    pub outside: bool,
}

/// Result of a push attempt that did not fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pushed {
    /// Remote `main` after the push.
    pub remote: String,
    /// False when the remote already had `head`.
    pub updated: bool,
}

/// What a sync round decided to publish: `head`, by its ID, onto `base` of one approved
/// destination.
#[derive(Debug)]
pub(crate) struct Outgoing {
    url: String,
    destination: Destination,
    base: Option<String>,
    head: String,
    count: usize,
}

impl Outgoing {
    pub(crate) fn head(&self) -> &str {
        &self.head
    }

    /// How many commits that is.
    pub(crate) fn count(&self) -> usize {
        self.count
    }
}

// These extensions share Staging's private index, scanner and transaction checks.
include!("remote.rs");
include!("cleanup.rs");
include!("../history/recovery.rs");
include!("../history/normalize.rs");
include!("../conflict/entries.rs");
include!("../conflict/kept.rs");
include!("../incoming/receive.rs");
include!("../incoming/slips.rs");

/// `paths` have contents from none of the commits.
fn in_the_way(paths: &[String]) -> crate::Error {
    Code::ExternalChange
        .err("the worktree has unreviewed edits on files this checkout changes")
        .details(json!({ "paths": paths }))
}

fn trim(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes)
        .map(|s| s.trim().to_owned())
        .map_err(|_| Code::GitFailed.err("unexpected non-UTF-8 Git output"))
}

#[cfg(unix)]
fn private(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn private(_: &Path, _: u32) -> Result<()> {
    Ok(())
}

/// Remote URLs Continuo pushes to: an absolute local path or `file://` URL (bare repositories,
/// tests), `https://host/path`, `ssh://[user@]host/path` or `user@host:path`. No credentials,
/// query, fragment, whitespace, option-like prefix or `transport::` helper syntax.
fn check_remote(url: &str) -> Result<()> {
    let bad = || {
        Code::InvalidParams.err(
            "remote must be a local path, an https:// or ssh:// URL, or user@host:path, without credentials",
        )
    };
    if url.is_empty()
        || url.starts_with('-')
        || url.contains("::")
        || url.contains(['?', '#'])
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(bad());
    }
    if url.starts_with('/') {
        return Ok(());
    }
    if let Some(rest) = url.strip_prefix("file://") {
        return if rest.starts_with('/') && !rest.contains('%') {
            Ok(())
        } else {
            Err(bad())
        };
    }
    match url::Url::parse(url) {
        Ok(parsed) => {
            let ok = parsed.host_str().is_some_and(|h| !h.is_empty())
                && parsed.password().is_none()
                && !parsed.path().trim_matches('/').is_empty()
                && match parsed.scheme() {
                    "https" => parsed.username().is_empty(),
                    "ssh" => true,
                    _ => false,
                };
            if ok {
                Ok(())
            } else {
                Err(bad())
            }
        }
        // scp-like `user@host:path`.
        Err(_) => {
            let ok = url
                .split_once('@')
                .and_then(|(user, rest)| Some((user, rest.split_once(':')?)))
                .is_some_and(|(user, (host, path))| {
                    !user.is_empty()
                        && !user.contains(':')
                        && !host.is_empty()
                        && !host.contains(['/', '@'])
                        && !path.is_empty()
                        && !path.contains('@')
                });
            if ok {
                Ok(())
            } else {
                Err(bad())
            }
        }
    }
}

/// Path of a local remote (`/abs` or `file:///abs`), `None` for network remotes.
fn local_remote(url: &str) -> Option<&Path> {
    if url.starts_with('/') {
        Some(Path::new(url))
    } else {
        url.strip_prefix("file://").map(Path::new)
    }
}

/// The remote `set_remote` accepts, checked without a repository: the same rules before and
/// after a confirmation, so a remote refused later never reaches a confirmation prompt.
pub fn check_remote_url(url: &str) -> Result<()> {
    check_remote(url)?;
    check_local_bare(url)
}

/// Physical path of a local remote, `None` for network remotes.
pub fn local_remote_path(url: &str) -> Option<PathBuf> {
    local_remote(url).map(Path::to_path_buf)
}

/// Legacy local-only initialization. Hosted destinations go through preview_remote.
fn check_local_bare(url: &str) -> Result<()> {
    let blocked = || Code::Blocked.err("hosted repositories require a local privacy review");
    let path = local_remote(url).ok_or_else(blocked)?;
    let bare =
        path.join("HEAD").is_file() && path.join("objects").is_dir() && path.join("refs").is_dir();
    if !bare {
        return Err(Code::NotFound.err("the remote is not an existing bare repository"));
    }
    Ok(())
}

impl Staging {
    /// Never touches the file system.
    pub fn new(paths: &LocalPaths, git: Git) -> Self {
        Self {
            dir: paths.staging(),
            state: paths.git_state(),
            git,
            host: scan::Host::default(),
            guard: None,
            opener: None,
            hook: None,
            visibility: github_visibility,
        }
    }

    /// Commit and push checks also refuse this machine's roots and any commit that holds
    /// another `repo_id` (A6).
    pub fn with_host(mut self, host: scan::Host) -> Self {
        self.host = host;
        self
    }

    /// Calls without a lock verify the staging and state directories through `guard` too
    /// (calls with a lock use the lock's guard).
    pub fn with_guard(mut self, guard: PathGuard) -> Self {
        self.guard = Some(guard);
        self
    }

    /// Let [`Self::clear`] open encrypted entries with this device's key.
    pub(crate) fn with_opener(mut self, opener: std::sync::Arc<Opener>) -> Self {
        self.opener = Some(opener);
        self
    }

    /// The machine this repository is on, where encrypted entries may be opened.
    pub(crate) fn env(&self) -> Option<&ServiceEnv> {
        self.opener.as_deref().map(Opener::env)
    }

    /// Test synchronization point (`push:scanned`). No environment or request toggles.
    #[doc(hidden)]
    pub fn with_hook(mut self, hook: fn(&Path, &str)) -> Self {
        self.hook = Some(hook);
        self
    }

    fn host_with_roots(&self, lock: &TxLock) -> scan::Host {
        let mut host = scan::Host::with_roots(
            &[lock.guard().home(), lock.paths().config_dir()],
            self.host.repo_id.as_deref(),
        );
        host.roots.extend(self.host.roots.clone());
        host
    }

    fn at(&self, step: &str) {
        if let Some(hook) = self.hook {
            hook(&self.dir, step);
        }
    }

    /// Physical check of the staging repository and its state directory: no unapproved link on
    /// the way, no 0.7 directory by name or identity.
    fn verify_dirs(&self, guard: Option<&PathGuard>) -> Result<()> {
        if let Some(guard) = guard.or(self.guard.as_ref()) {
            guard.verify(&self.dir)?;
            guard.verify(&self.state)?;
        }
        Ok(())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A bare repository on disk (shape only; no Git call).
    fn exists(&self) -> bool {
        self.dir.join("HEAD").is_file()
            && self.dir.join("objects").is_dir()
            && self.dir.join("refs").is_dir()
    }

    /// The lock must have been taken for the same `LocalPaths` as this repository; the
    /// directories are verified through the lock's guard.
    fn check_lock(&self, lock: &TxLock) -> Result<()> {
        if lock.paths().staging() != self.dir || lock.paths().git_state() != self.state {
            return Err(Code::Internal.err("the transaction lock belongs to other local paths"));
        }
        self.verify_dirs(Some(lock.guard()))
    }

    fn require(&self) -> Result<()> {
        self.verify_dirs(None)?;
        if self.exists() {
            Ok(())
        } else {
            Err(Code::NotFound.err("the staging repository is not initialized"))
        }
    }

    /// Create the state directory through the lock's guard (0700, one level at a time, no
    /// link on the way) and only then repair its mode.
    fn state_dir(&self, lock: &TxLock) -> Result<&Path> {
        lock.guard().create_dir_all(&self.state)?;
        let meta = fs::symlink_metadata(&self.state)?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(Code::OutOfScope.err("the Git state directory is not a directory"));
        }
        private(&self.state, 0o700)?;
        Ok(&self.state)
    }

    fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
        self.git.run(&self.dir, args, stdin)
    }

    fn configure(&self) -> Result<()> {
        for (key, value) in [
            ("core.autocrlf", "false"),
            ("core.hooksPath", "/dev/null"),
            ("core.fsmonitor", "false"),
            ("core.logAllRefUpdates", "true"),
            ("commit.gpgsign", "false"),
        ] {
            self.run(&["config", key, value], None)?;
        }
        self.run(&["symbolic-ref", "HEAD", MAIN], None)?;
        Ok(())
    }

    /// Create the staging repository with branch `main`, fixed config and no hooks.
    /// Idempotent on an existing bare repository; any other non-empty directory is
    /// `already_exists`.
    pub fn init(&self, lock: &TxLock) -> Result<()> {
        self.check_lock(lock)?;
        if self.exists() {
            if trim(self.run(&["rev-parse", "--is-bare-repository"], None)?)? != "true" {
                return Err(Code::AlreadyExists.err("staging directory is not a bare repository"));
            }
            return self.configure();
        }
        match fs::read_dir(&self.dir) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err(Code::AlreadyExists
                        .err("staging directory exists and is not a Continuo repository"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir_all(&self.dir)?,
            Err(e) => return Err(e.into()),
        }
        private(&self.dir, 0o700)?;
        self.run(
            &[
                "init",
                "--bare",
                "--quiet",
                "--template=",
                "--initial-branch=main",
            ],
            None,
        )?;
        self.configure()
    }

    /// Current `main`, `None` before the first commit.
    pub fn head(&self) -> Result<Option<String>> {
        self.require()?;
        read(&self.git, &self.dir, |r| r.commit_id(MAIN))
    }

    fn resolve(&self, commit: &str) -> Result<String> {
        if commit.is_empty() || commit.starts_with('-') || commit.contains(char::is_whitespace) {
            return Err(Code::InvalidParams.err("invalid commit"));
        }
        read(&self.git, &self.dir, |r| r.commit_id(commit))?
            .ok_or_else(|| Code::NotFound.err("commit not found in the staging repository"))
    }

    /// Commit exactly `changes` on top of `changes.parent`: `main` must still be that commit
    /// (`plan_changed` otherwise), every `before` must match the parent tree in bytes and
    /// executable bit, the index is built from the parent tree plus these blobs only, and
    /// `main` moves with an old-value check (`update-ref main <new> <parent>`).
    ///
    /// `before` mismatch → `plan_changed`; scan findings → `scan_rejected`; an invalid
    /// resulting tree → `invalid_format_v1`. Nothing is written to the object store before the
    /// checks pass. A change set that leaves the tree as it is returns the current `main`.
    pub fn commit(&self, lock: &TxLock, changes: &RepoChangeset) -> Result<String> {
        self.commit_with_local(lock, changes, None)
    }

    /// `commit`, where the resulting tree must also accept `local` as this machine's
    /// `local.toml` (checked in isolation before any object is written).
    pub fn commit_with_local(
        &self,
        lock: &TxLock,
        changes: &RepoChangeset,
        local: Option<&str>,
    ) -> Result<String> {
        self.check_lock(lock)?;
        self.require()?;
        let head = self.head()?;
        if changes.parent != head {
            return Err(Code::PlanChanged.err("main moved since the preview; preview again"));
        }
        let commit = self.build_commit(lock, changes, local, None)?;
        if head.as_ref() == Some(&commit) {
            return Ok(commit);
        }
        let old = head.as_deref().unwrap_or("");
        let update = ["update-ref", "-m", "continuo: commit", MAIN, &commit, old];
        let out = self.git.output(&self.dir, &update, None, &[])?;
        if !out.status.success() {
            if self.head()? != head {
                return Err(Code::PlanChanged.err("main moved while committing; preview again"));
            }
            return Err(failure(&update, &out));
        }
        Ok(commit)
    }

    /// `commit` for a source change this machine confirmed against its live library (a
    /// reclaim). When the parent was itself recognized (the live checkout at `worktree`, the
    /// reviewed tip or the trusted remote tip), the child is recorded as reviewed in the same
    /// ref transaction, so sync does not mistake this machine's own confirmed commit for an
    /// unrecognized tip (review B M2). An unrecognized parent stays unrecognized: a reclaim
    /// never vouches for history it did not review.
    pub fn commit_confirmed(
        &self,
        lock: &TxLock,
        changes: &RepoChangeset,
        worktree: &Path,
    ) -> Result<String> {
        self.check_lock(lock)?;
        self.require()?;
        let head = self.head()?;
        let Some(parent) = head.clone() else {
            return self.commit(lock, changes);
        };
        if changes.parent.as_deref() != Some(parent.as_str()) {
            return Err(Code::PlanChanged.err("main moved since the preview; preview again"));
        }
        let recognized = self.worktree_head(worktree)?.as_deref() == Some(parent.as_str())
            || self.reviewed(&parent)
            || self.is_trusted_tip(&parent)?;
        if !recognized {
            return self.commit(lock, changes);
        }
        let commit = self.build_commit(lock, changes, None, None)?;
        if commit == parent {
            return Ok(commit);
        }
        self.reviewed_update(&parent, &commit)
            .map_err(|_| Code::PlanChanged.err("main moved while committing; preview again"))?;
        Ok(commit)
    }

    // Build an unreachable commit. Callers validate it before the compare-and-swap on main.
    fn build_commit(
        &self,
        lock: &TxLock,
        changes: &RepoChangeset,
        local: Option<&str>,
        second: Option<&str>,
    ) -> Result<String> {
        let head = changes.parent.clone();
        if second.is_none() && changes.changes.is_empty() {
            return head.ok_or_else(|| Code::Internal.err("the first commit needs files"));
        }
        let base = self.scratch(lock)?;
        let (tree, special) = match &head {
            Some(head) => {
                let tree: BTreeMap<String, Entry> = ls_tree(&self.git, &self.dir, head)?
                    .into_iter()
                    .map(|e| (e.path.clone(), e))
                    .collect();
                let special = export_tree(&self.git, &self.dir, head, base.path(), MAX_BLOB)?;
                (tree, special)
            }
            None => (BTreeMap::new(), Vec::new()),
        };
        self.check_before(changes, &tree, base.path())?;
        // Every `before` matched; if every `after` equals it too, nothing is written at all.
        let unchanged = changes.changes.iter().all(|c| match &c.after {
            None => c.before.is_none(),
            Some(blob) => {
                let mode = if blob.executable { "100755" } else { "100644" };
                c.before.as_ref() == Some(&blob.entry())
                    && tree.get(&c.path).is_some_and(|e| e.mode == mode)
            }
        });
        if let (true, Some(head)) = (unchanged && second.is_none(), &head) {
            return Ok(head.clone());
        }
        // A symlink or submodule already on `main` blocks every commit that does not remove it.
        let removed: BTreeSet<&str> = changes
            .changes
            .iter()
            .filter(|c| c.after.is_none())
            .map(|c| c.path.as_str())
            .collect();
        let leftovers: Vec<scan::Finding> = special
            .iter()
            .filter(|e| !removed.contains(e.path.as_str()))
            .map(|e| scan::Finding {
                path: e.path.clone(),
                rule: match e.mode.as_str() {
                    "120000" => "symlink",
                    "160000" => "submodule",
                    _ => "unknown_path",
                }
                .to_owned(),
                commit: head.clone(),
            })
            .collect();
        scan::rejected(leftovers, "commit")?;
        let mut host = self.host_with_roots(lock);
        // What a merge brings in was received. The scan of the finished commit, which knows both
        // its parents, still refuses what neither of them has.
        host.received = second.is_some();
        let files = head.as_ref().map(|_| base.path());
        scan::precommit_with(changes, files, &host, local)?;
        // The candidate export has already been consumed. Put the index in the
        // same private scratch directory so its lock shares the pinned cleanup.
        let index = base.path().join("index");
        let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
        let indexed =
            |args: &[&str], stdin: Option<&[u8]>| self.git.run_env(&self.dir, args, stdin, &env);
        match &head {
            Some(head) => indexed(&["read-tree", head], None)?,
            None => indexed(&["read-tree", "--empty"], None)?,
        };
        let mut expected: BTreeMap<String, (String, String)> = tree
            .values()
            .map(|e| (e.path.clone(), (e.mode.clone(), e.oid.clone())))
            .collect();
        // `--index-info` takes additions and removals (mode 0) and needs no work tree.
        let zero = "0".repeat(head.as_ref().map_or(40, String::len));
        let mut info = Vec::new();
        for change in &changes.changes {
            match &change.after {
                Some(blob) => {
                    let oid = trim(self.run(
                        &["hash-object", "-w", "--no-filters", "--stdin"],
                        Some(&blob.content),
                    )?)?;
                    let mode = if blob.executable { "100755" } else { "100644" };
                    write!(info, "{mode} {oid}\t{}\0", change.path)?;
                    expected.insert(change.path.clone(), (mode.to_owned(), oid));
                }
                None => {
                    write!(info, "0 {zero}\t{}\0", change.path)?;
                    expected.remove(&change.path);
                }
            }
        }
        indexed(&["update-index", "-z", "--index-info"], Some(&info))?;
        self.verify_index(&env, &expected, changes)?;
        let tree_oid = trim(indexed(&["write-tree"], None)?)?;
        if let Some(head) = &head {
            if second.is_none() && read(&self.git, &self.dir, |r| r.tree_id(head))? == tree_oid {
                return Ok(head.clone());
            }
        }
        let mut message = changes.message.clone();
        if !message.ends_with('\n') {
            message.push('\n');
        }
        let mut args = vec!["commit-tree", "--no-gpg-sign", tree_oid.as_str()];
        if let Some(head) = &head {
            args.extend(["-p", head.as_str()]);
        }
        if let Some(remote) = second {
            args.extend(["-p", remote]);
        }
        trim(self.run(&args, Some(message.as_bytes()))?)
    }

    /// Every `before` must equal the current file on `main` in bytes and executable bit
    /// (`base` holds its regular files). A link compares its target bytes as a non-executable
    /// entry; anything else never matches.
    fn check_before(
        &self,
        changes: &RepoChangeset,
        tree: &BTreeMap<String, Entry>,
        base: &Path,
    ) -> Result<()> {
        for change in &changes.changes {
            let current = match tree.get(&change.path) {
                None => None,
                Some(e) if e.regular() && safe_relative(&e.path) => Some(RepoEntry::of(
                    &fs::read(base.join(&e.path))?,
                    e.mode == "100755",
                )),
                // Symlink: its stored bytes are the link target.
                Some(e) if e.mode == "120000" => {
                    let blobs = read_blobs(&self.git, &self.dir, &[e.oid.as_str()], MAX_BLOB)?;
                    blobs.get(&e.oid).map(|b| RepoEntry::of(b, false))
                }
                Some(_) => Some(RepoEntry {
                    sha256: String::new(),
                    executable: false,
                }),
            };
            if current != change.before {
                return Err(Code::PlanChanged
                    .err(format!("{} changed since the preview", change.path))
                    .details(json!({ "path": change.path })));
            }
        }
        Ok(())
    }

    /// Re-read the isolated index: it must hold exactly `expected` (mode, oid) per path, and
    /// every new blob must read back as the confirmed bytes. This is what proves no other file
    /// was staged and no line-ending conversion happened, whatever the configuration.
    fn verify_index(
        &self,
        env: &[(&str, &OsStr)],
        expected: &BTreeMap<String, (String, String)>,
        changes: &RepoChangeset,
    ) -> Result<()> {
        let listing = self
            .git
            .run_env(&self.dir, &["ls-files", "-s", "-z"], None, env)?;
        let mut actual = BTreeMap::new();
        for record in listing.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            let record = String::from_utf8_lossy(record);
            let (meta, path) = record
                .split_once('\t')
                .ok_or_else(|| Code::GitFailed.err("unexpected ls-files output"))?;
            let fields: Vec<&str> = meta.split(' ').collect();
            let [mode, oid, "0"] = fields.as_slice() else {
                return Err(Code::Internal.err("isolated index has an unmerged entry"));
            };
            actual.insert(path.to_owned(), ((*mode).to_owned(), (*oid).to_owned()));
        }
        if &actual != expected {
            return Err(Code::Internal.err("isolated index differs from the confirmed change set"));
        }
        let new: Vec<(&str, &str, &[u8])> = changes
            .changes
            .iter()
            .filter_map(|c| {
                let blob = c.after.as_ref()?;
                Some((
                    c.path.as_str(),
                    expected[&c.path].1.as_str(),
                    &blob.content[..],
                ))
            })
            .collect();
        let oids: Vec<&str> = new.iter().map(|(_, oid, _)| *oid).collect();
        let blobs = read_blobs(&self.git, &self.dir, &oids, MAX_BLOB)?;
        for (path, oid, bytes) in new {
            if blobs.get(oid).map(Vec::as_slice) != Some(bytes) {
                return Err(Code::Internal.err(format!(
                    "{path}: staged bytes differ from the confirmed bytes"
                )));
            }
        }
        Ok(())
    }

    /// Bytes of `path` in `commit`, `None` when the commit has no regular file there.
    pub fn show(&self, commit: &str, path: &str) -> Result<Option<Vec<u8>>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        let Some(entry) = ls_tree(&self.git, &self.dir, &commit)?
            .into_iter()
            .find(|e| e.path == path && e.regular())
        else {
            return Ok(None);
        };
        Ok(read_blobs(&self.git, &self.dir, &[entry.oid.as_str()], MAX_BLOB)?.remove(&entry.oid))
    }

    /// [`Self::show`] for rendering on this machine: when `commit` holds the entry of `path`
    /// as a whole-file ciphertext, its text opened in memory with this device's key. Never use
    /// it for anything that is committed, pushed or returned to a caller.
    pub(crate) fn clear(&self, commit: &str, path: &str) -> Result<Option<Vec<u8>>> {
        sealed::read(self.opener.as_deref(), path, &|p| self.show(commit, p))
    }

    /// [`Self::clear`] for the files of one package, read together; one that is not in `commit`
    /// is left out.
    pub(crate) fn clear_all(
        &self,
        commit: &str,
        paths: &[String],
    ) -> Result<BTreeMap<String, Vec<u8>>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        let wanted: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
        let mut plain = ls_tree(&self.git, &self.dir, &commit)?;
        plain.retain(|e| e.regular() && wanted.contains(e.path.as_str()));
        let oids: Vec<&str> = plain.iter().map(|e| e.oid.as_str()).collect();
        let blobs = read_blobs(&self.git, &self.dir, &oids, MAX_BLOB)?;
        let mut out: BTreeMap<String, Vec<u8>> = plain
            .iter()
            .filter_map(|e| Some((e.path.clone(), blobs.get(&e.oid)?.clone())))
            .collect();
        for path in paths {
            if !out.contains_key(path) {
                if let Some(bytes) = self.clear(&commit, path)? {
                    out.insert(path.clone(), bytes);
                }
            }
        }
        Ok(out)
    }

    /// Ciphertext paths of every note and skill encrypted in any commit this repository has.
    pub(crate) fn ever_encrypted(&self) -> Result<BTreeSet<String>> {
        self.require()?;
        let out = self.run(
            &[
                "log",
                "--all",
                "--diff-merges=combined",
                "--format=",
                "--name-only",
                "--no-renames",
                "-z",
                "--",
                ":(glob)notes/*.md.age",
                ":(glob)skills/*.tar.age",
            ],
            None,
        )?;
        let out = String::from_utf8(out)
            .map_err(|_| Code::GitFailed.err("unexpected non-UTF-8 Git output"))?;
        Ok(out
            .split(['\0', '\n'])
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// Parents of `commit`, in order (empty for a root commit).
    pub fn parents(&self, commit: &str) -> Result<Vec<String>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        read(&self.git, &self.dir, |r| {
            Ok(r.commit(&commit)?.parents.clone())
        })
    }

    /// Paths whose entry differs between `from` and `to` (bytes, mode or presence).
    pub fn changed(&self, from: &str, to: &str) -> Result<BTreeSet<String>> {
        self.require()?;
        let (from, to) = (self.resolve(from)?, self.resolve(to)?);
        let (from, to) = (
            ls_tree(&self.git, &self.dir, &from)?,
            ls_tree(&self.git, &self.dir, &to)?,
        );
        let mut differ: BTreeMap<&str, &Entry> =
            from.iter().map(|e| (e.path.as_str(), e)).collect();
        for e in &to {
            if differ.insert(&e.path, e) == Some(e) {
                differ.remove(e.path.as_str());
            }
        }
        Ok(differ.into_keys().map(str::to_owned).collect())
    }

    /// Path, mode and blob of the entries of `commit` that `wanted` picks.
    pub fn picked(
        &self,
        commit: &str,
        wanted: impl Fn(&str) -> bool,
    ) -> Result<Vec<(String, String, String)>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        Ok(ls_tree(&self.git, &self.dir, &commit)?
            .into_iter()
            .filter(|e| wanted(&e.path))
            .map(|e| (e.path, e.mode, e.oid))
            .collect())
    }

    /// Regular files of `commit` as (path, executable).
    pub fn files(&self, commit: &str) -> Result<BTreeMap<String, bool>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        Ok(ls_tree(&self.git, &self.dir, &commit)?
            .into_iter()
            .filter(|e| e.regular())
            .map(|e| (e.path.clone(), e.mode == "100755"))
            .collect())
    }

    /// Regular files of `commit` with their blob IDs, for a comparison that reads only what
    /// differs.
    pub(crate) fn blob_ids(&self, commit: &str) -> Result<BTreeMap<String, String>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        Ok(ls_tree(&self.git, &self.dir, &commit)?
            .into_iter()
            .filter(|e| e.regular())
            .map(|e| (e.path, e.oid))
            .collect())
    }

    /// The last commit up to `commit` that changed something at one of `paths`, `None` where none
    /// did.
    pub(crate) fn last_change(&self, commit: &str, paths: &[&str]) -> Result<Option<LastChange>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        let format = "--format=%H%x09%ct%x09%ae";
        let args = [&["log", "-1", format, &commit, "--"], paths].concat();
        let out = self.run(&args, None)?;
        let line = String::from_utf8_lossy(&out);
        let mut fields = line.trim_end().splitn(3, '\t');
        let (Some(commit), Some(at)) = (fields.next(), fields.next()) else {
            return Ok(None);
        };
        Ok(Some(LastChange {
            commit: commit.to_owned(),
            at: at.parse().unwrap_or_default(),
            outside: fields.next() != Some(control::AUTHOR_EMAIL),
        }))
    }

    /// Every (path, blob ID) the regular files under `dir` had in `commit` or before it.
    pub(crate) fn past_blobs(&self, commit: &str, dir: &str) -> Result<BTreeSet<(String, String)>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        let args = [
            "log",
            "--full-history",
            "-m",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--format=",
            &commit,
            "--",
            dir,
        ];
        let out = self.run(&args, None)?;
        let mut found = BTreeSet::new();
        // `:<mode> <mode> <blob> <blob> <status>\t<path>`
        for line in String::from_utf8_lossy(&out).lines() {
            let Some((head, path)) = line.strip_prefix(':').and_then(|l| l.split_once('\t')) else {
                continue;
            };
            let fields: Vec<&str> = head.split(' ').collect();
            if let [old_mode, new_mode, old, new, _] = fields[..] {
                for (mode, oid) in [(old_mode, old), (new_mode, new)] {
                    if mode.starts_with("100") {
                        found.insert((path.to_owned(), oid.to_owned()));
                    }
                }
            }
        }
        Ok(found)
    }

    /// Every text note `id` had in `commit` or before it, without its metadata. One that was
    /// encrypted is not told.
    pub(crate) fn past_notes(&self, commit: &str, id: &str) -> Result<BTreeSet<String>> {
        let path = format!("notes/{id}.md");
        let past = self.past_blobs(commit, &path)?;
        let ids: Vec<&str> = past.iter().map(|(_, blob)| blob.as_str()).collect();
        let blobs = self.blobs(&ids, MAX_BLOB)?;
        Ok(blobs
            .into_values()
            .filter_map(|bytes| {
                let text = String::from_utf8(bytes).ok()?;
                let (_, body) = crate::format_v1::split_note(id, &text).ok()?;
                Some(body.to_owned())
            })
            .collect())
    }

    /// Blobs by ID, in one read. One larger than `max` is left out.
    pub(crate) fn blobs(&self, ids: &[&str], max: u64) -> Result<BTreeMap<String, Vec<u8>>> {
        read_blobs(&self.git, &self.dir, ids, max)
    }

    /// The approved inventory of `commit` for `Library::reviewed` (D1): every regular file's
    /// byte digest and executable bit, read from the commit's blobs, never from a worktree.
    /// A link or any other node kind makes the inventory unusable (`blocked`).
    pub fn approved_entries(&self, commit: &str) -> Result<BTreeMap<String, RepoEntry>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        let tree = ls_tree(&self.git, &self.dir, &commit)?;
        if tree.iter().any(|e| !e.regular() || !safe_relative(&e.path)) {
            return Err(Code::Blocked.err("the approved tree holds a link or a special entry"));
        }
        let oids: Vec<&str> = tree.iter().map(|e| e.oid.as_str()).collect();
        let blobs = read_blobs(&self.git, &self.dir, &oids, MAX_BLOB)?;
        tree.iter()
            .map(|e| {
                let bytes = blobs
                    .get(&e.oid)
                    .ok_or_else(|| Code::GitFailed.err("a blob of the approved tree is missing"))?;
                Ok((e.path.clone(), RepoEntry::of(bytes, e.mode == "100755")))
            })
            .collect()
    }

    /// What directory `dir` held at every commit up to `commit` that changed it, newest first:
    /// its regular files by their path inside it, as in [`Self::approved_entries`].
    pub fn past(&self, commit: &str, dir: &str) -> Result<Vec<BTreeMap<String, RepoEntry>>> {
        self.require()?;
        let commit = self.resolve(commit)?;
        let log = trim(self.run(
            &["log", "--full-history", "--format=%H", &commit, "--", dir],
            None,
        )?)?;
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let mut past = Vec::new();
        for commit in log.lines() {
            let tree = ls_tree(&self.git, &self.dir, commit)?;
            let files: Vec<_> = tree
                .iter()
                .filter(|e| e.regular())
                .filter_map(|e| Some((e.path.strip_prefix(&prefix)?, e)))
                .collect();
            let oids: Vec<&str> = files.iter().map(|(_, e)| e.oid.as_str()).collect();
            let blobs = read_blobs(&self.git, &self.dir, &oids, MAX_BLOB)?;
            // A version with a file too large to read cannot be compared.
            let version: Option<BTreeMap<String, RepoEntry>> = files
                .into_iter()
                .map(|(path, e)| {
                    let bytes = blobs.get(&e.oid)?;
                    Some((path.to_owned(), RepoEntry::of(bytes, e.mode == "100755")))
                })
                .collect();
            past.extend(version.filter(|v| !v.is_empty() && !past.contains(v)));
        }
        Ok(past)
    }

    /// Commit checked out in `worktree`, `None` when it is not a worktree of this repository, or
    /// the Git that was making it was stopped: it writes the index when all files are there.
    pub fn worktree_head(&self, worktree: &Path) -> Result<Option<String>> {
        self.require()?;
        let Some(name) = self.linked(worktree)? else {
            return Ok(None);
        };
        if !self
            .dir
            .join("worktrees")
            .join(&name)
            .join("index")
            .exists()
        {
            return Ok(None);
        }
        self.linked_head(&name).map(Some)
    }

    /// Of `paths`, those whose file in `worktree` differs from `commit` in bytes or executable
    /// bit, or exists on one side only. Bytes are hashed without filters.
    pub fn unreviewed(
        &self,
        worktree: &Path,
        commit: &str,
        paths: &[String],
    ) -> Result<Vec<String>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        self.require()?;
        let entries: BTreeMap<String, Entry> = ls_tree(&self.git, &self.dir, commit)?
            .into_iter()
            .filter(|e| e.regular())
            .map(|e| (e.path.clone(), e))
            .collect();
        let mut differ = Vec::new();
        // Present on both sides with the same executable bit: the bytes decide.
        let mut compare: Vec<&Entry> = Vec::new();
        for path in paths {
            if !safe_relative(path) {
                differ.push(path.clone());
                continue;
            }
            let local = worktree.join(path);
            let meta = match fs::symlink_metadata(&local) {
                Ok(meta) => Some(meta),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            let same = match (meta, entries.get(path)) {
                (None, None) => true,
                (Some(meta), Some(entry)) if meta.is_file() => {
                    #[cfg(unix)]
                    let executable = {
                        use std::os::unix::fs::PermissionsExt;
                        meta.permissions().mode() & 0o111 != 0
                    };
                    #[cfg(not(unix))]
                    let executable = false;
                    let same = executable == (entry.mode == "100755");
                    if same {
                        compare.push(entry);
                    }
                    same
                }
                _ => false,
            };
            if !same {
                differ.push(path.clone());
            }
        }
        let rewritten = self.rewritten(worktree, &compare)?;
        differ.extend(rewritten);
        // As they were asked for.
        let differ: BTreeSet<String> = differ.into_iter().collect();
        Ok((paths.iter().filter(|p| differ.contains(*p)).cloned()).collect())
    }

    /// Of `paths`, those with local edits or untracked files in `worktree`: a checkout that
    /// writes them would be refused (`external_change`).
    pub fn conflicts(&self, worktree: &Path, paths: &[String]) -> Result<Vec<String>> {
        self.require()?;
        if !self.owns(worktree)? {
            return Ok(Vec::new());
        }
        let mut dirty = self.dirty(worktree)?;
        // A file or a link where a folder of the edit is to be is in its way as well, and the
        // other way round.
        let within = |path: &str, dir: &str| {
            path.strip_prefix(dir)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        dirty.retain(|d| paths.iter().any(|p| within(p, d) || within(d, p)));
        Ok(dirty.into_iter().collect())
    }

    /// `local` must be a valid `local.toml` for the tree of `commit`, checked on an isolated
    /// export (never the active worktree, whose untracked neighbours do not count).
    pub fn validate_local(&self, lock: &TxLock, commit: &str, local: &str) -> Result<()> {
        self.check_lock(lock)?;
        self.require()?;
        let commit = self.resolve(commit)?;
        let base = self.scratch(lock)?;
        export_tree(&self.git, &self.dir, &commit, base.path(), MAX_BLOB)?;
        crate::format_v1::validate_found(base.path(), Some(local))?;
        Ok(())
    }

    /// The checks `commit` runs before anything is written, for a preview: content rules, the
    /// resulting tree's format and, when given, that `local` still fits it. `base` holds the
    /// parent's files (see `export`).
    pub fn precheck(
        &self,
        changes: &RepoChangeset,
        base: &Path,
        local: Option<&str>,
    ) -> Result<()> {
        scan::precommit_with(changes, Some(base), &self.host, local)
    }

    /// `commit`'s tree exported into a private scratch directory under the Git state, never
    /// the active worktree (D1: C4 resolves every landing of a commit on it). The directory
    /// is removed when the export is dropped.
    pub fn export(&self, lock: &TxLock, commit: &str) -> Result<Export> {
        self.check_lock(lock)?;
        self.require()?;
        let commit = self.resolve(commit)?;
        let base = self.scratch(lock)?;
        export_tree(&self.git, &self.dir, &commit, base.path(), MAX_BLOB)?;
        Ok(Export(base))
    }

    /// `HEAD` of the linked worktree Git calls `name`, as seen from this repository.
    fn linked_head(&self, name: &str) -> Result<String> {
        let head = format!("worktrees/{name}/HEAD");
        read(&self.git, &self.dir, |r| r.known(&head))
    }

    /// Bring `paths`, which hold nothing but what one commit or another has there, to `commit`,
    /// and `HEAD` with them. Every other file keeps its bytes.
    fn place(&self, worktree: &Path, commit: &str, paths: &[String]) -> Result<()> {
        self.unlock(worktree)?;
        self.git
            .run(worktree, &["reset", "--quiet", "--mixed", commit], None)?;
        let files = self.files(commit)?;
        let (write, remove): (Vec<_>, Vec<_>) = self
            .unreviewed(worktree, commit, paths)?
            .into_iter()
            .partition(|path| files.contains_key(path));
        // One file that cannot be changed does not keep the others from it.
        let mut failed: Option<crate::Error> = None;
        for path in &remove {
            let file = worktree.join(path);
            if let Err(e) = fs::remove_file(&file) {
                failed.get_or_insert(e.into());
                continue;
            }
            // As Git does, directories that are empty now go too.
            for dir in file.ancestors().skip(1).take_while(|dir| *dir != worktree) {
                if fs::remove_dir(dir).is_err() {
                    break;
                }
            }
        }
        if !write.is_empty() {
            let input: String = write.iter().map(|path| format!("{path}\0")).collect();
            let args = ["checkout-index", "--force", "--quiet", "-z", "--stdin"];
            if let Err(e) = self.git.run(worktree, &args, Some(input.as_bytes())) {
                failed.get_or_insert(e);
            }
        }
        let left = self.unreviewed(worktree, commit, paths)?;
        if !left.is_empty() {
            let reason = failed.map(|e| e.message);
            return Err(Code::GitFailed
                .err("files of the library checkout could not be written")
                .details(json!({ "paths": left, "reason": reason })));
        }
        Ok(())
    }

    /// Git stopped while it was writing `path` of `commit`: the old file is gone and nothing, or
    /// the new one only [`begun`], is there. The whole of it with other permissions is an edit.
    fn cut_short(&self, worktree: &Path, commit: &str, path: &str) -> bool {
        let file = worktree.join(path);
        let meta = match fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
        };
        let blob = format!("{commit}:{path}");
        meta.is_file()
            && fs::read(&file).is_ok_and(|now| {
                let whole = self.git.run(&self.dir, &["cat-file", "blob", &blob], None);
                whole.is_ok_and(|whole| now != whole && begun(&now, &whole))
            })
    }

    /// Whether `worktree` was made by this repository, all of it or a part.
    pub(crate) fn owns(&self, worktree: &Path) -> Result<bool> {
        Ok(self.linked(worktree)?.is_some())
    }

    /// Git's name for `worktree` when it is a linked worktree of this staging repository.
    fn linked(&self, worktree: &Path) -> Result<Option<String>> {
        let pointer = worktree.join(".git");
        if !fs::symlink_metadata(&pointer).is_ok_and(|meta| meta.is_file()) {
            return Ok(None);
        }
        let Ok(text) = fs::read_to_string(pointer) else {
            return Ok(None);
        };
        let Some(admin) = text.trim().strip_prefix("gitdir: ") else {
            return Ok(None);
        };
        let (Ok(admin), Ok(root)) = (
            fs::canonicalize(admin),
            fs::canonicalize(self.dir.join("worktrees")),
        ) else {
            return Ok(None);
        };
        if admin.parent() != Some(root.as_path()) {
            return Ok(None);
        }
        let back = fs::read_to_string(admin.join("gitdir"))?;
        if fs::canonicalize(back.trim())? != fs::canonicalize(worktree.join(".git"))? {
            return Ok(None);
        }
        Ok(admin.file_name().and_then(OsStr::to_str).map(str::to_owned))
    }

    /// Only the worktree root may hold Git metadata (its `.git` file).
    fn refuse_nested_metadata(worktree: &Path) -> Result<()> {
        let mut dirs = vec![(worktree.to_path_buf(), String::new())];
        while let Some((dir, prefix)) = dirs.pop() {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = format!("{prefix}{name}");
                if path == ".git" {
                    continue;
                }
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    ".git" | ".gitmodules" | ".gitignore" | ".lfsconfig"
                ) || (!prefix.is_empty() && name.eq_ignore_ascii_case(".gitattributes"))
                {
                    return Err(Code::InvalidFormat.err(format!(
                        "{path}: nested Git metadata is forbidden in the worktree"
                    )));
                }
                if entry.file_type()?.is_dir() {
                    dirs.push((entry.path(), format!("{path}/")));
                }
            }
        }
        Ok(())
    }

    /// Of `entries`, the paths whose file in `worktree` has other bytes. One process hashes all
    /// of them, without filters or line-ending conversion.
    fn rewritten(&self, worktree: &Path, entries: &[&Entry]) -> Result<Vec<String>> {
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        // One path per line: a quote at the start would mean a quoted path.
        let input: String = entries.iter().map(|e| format!("./{}\n", e.path)).collect();
        let limit = entries.len() * 80 + 1024;
        let git = match limit > self.git.output_limit() {
            true => &self.git.with_output_limit(limit),
            false => &self.git,
        };
        let args = ["hash-object", "--no-filters", "--stdin-paths"];
        let out = git.run(worktree, &args, Some(input.as_bytes()))?;
        let hashes = String::from_utf8_lossy(&out);
        if hashes.lines().count() != entries.len() {
            return Err(Code::GitFailed.err("unexpected hash-object output"));
        }
        Ok((entries.iter().zip(hashes.lines()))
            .filter(|(e, hash)| e.oid != *hash)
            .map(|(e, _)| e.path.clone())
            .collect())
    }

    /// The worktree's files for `paths` must hash to the commit's blobs (no conversion).
    fn verify_worktree(
        &self,
        worktree: &Path,
        commit: &str,
        paths: Option<&BTreeSet<String>>,
    ) -> Result<()> {
        let entries: Vec<Entry> = ls_tree(&self.git, &self.dir, commit)?
            .into_iter()
            .filter(|e| e.regular() && !e.path.contains('\n'))
            .filter(|e| paths.is_none_or(|p| p.contains(&e.path)))
            .collect();
        let differ = self.rewritten(worktree, &entries.iter().collect::<Vec<_>>())?;
        if !differ.is_empty() {
            return Err(Code::GitFailed
                .err("files of the library checkout are not as the commit has them: they could not be replaced (permissions, a lock), or a line-ending or filter setting converted them")
                .details(json!({ "paths": differ })));
        }
        Ok(())
    }

    /// Paths with local edits or untracked files in the worktree (`status --porcelain -z`).
    fn dirty(&self, worktree: &Path) -> Result<BTreeSet<String>> {
        let out = self.git.run(
            worktree,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
            ],
            None,
        )?;
        let mut paths = BTreeSet::new();
        let mut records = out.split(|&b| b == 0).filter(|r| !r.is_empty());
        while let Some(record) = records.next() {
            let record = String::from_utf8_lossy(record);
            if record.len() < 4 {
                continue;
            }
            let (xy, path) = record.split_at(3);
            paths.insert(path.to_owned());
            if xy.starts_with(['R', 'C']) {
                if let Some(source) = records.next() {
                    paths.insert(String::from_utf8_lossy(source).into_owned());
                }
            }
        }
        Ok(paths)
    }

    /// Point the active worktree at `commit` as a detached checkout, creating it if needed.
    ///
    /// A missing or empty directory becomes a linked worktree. An existing one must be this
    /// repository's worktree (otherwise `already_exists`), must hold no nested Git metadata
    /// (`invalid_format_v1`), and must not have local edits or untracked files on a path the
    /// checkout changes (`external_change`, nothing touched). Checked-out bytes are re-hashed
    /// against the commit. When Git stops halfway, or moves on without a file it could not
    /// write, the worktree is back at the commit it was at before the error is returned; what
    /// somebody else wrote meanwhile stays and is named in `kept`. When it cannot go back either,
    /// the error names the files, and [`Self::resume`] ends it.
    pub fn checkout(&self, lock: &TxLock, worktree: &Path, commit: &str) -> Result<()> {
        self.check_lock(lock)?;
        lock.guard().verify(worktree)?;
        self.require()?;
        if !worktree.is_absolute() {
            return Err(Code::OutOfScope.err("the worktree path must be absolute"));
        }
        let location = worktree
            .to_str()
            .ok_or_else(|| Code::OutOfScope.err("the worktree path must be UTF-8"))?;
        let target = self.resolve(commit)?;
        let main = self
            .head()?
            .ok_or_else(|| Code::Blocked.err("integrate a verified branch before checkout"))?;
        if !self.ancestor(&target, &main)? {
            return Err(Code::Blocked.err("unintegrated commits cannot enter the active checkout"));
        }
        let fresh = match fs::symlink_metadata(worktree) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(Code::OutOfScope.err("the worktree must not be a symlink"))
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(Code::AlreadyExists.err("the worktree path is a file"))
            }
            Ok(_) => {
                if fs::read_dir(worktree)?.next().is_none() {
                    true
                } else if self.owns(worktree)? {
                    false
                } else {
                    return Err(Code::AlreadyExists.err(
                        "the worktree directory is not empty and is not a Continuo worktree",
                    ));
                }
            }
        };
        if fresh {
            self.run(&["worktree", "prune"], None)?;
            if let Some(parent) = worktree.parent() {
                fs::create_dir_all(parent)?;
            }
            self.run(&["worktree", "add", "--detach", location, &target], None)?;
            self.verify_worktree(worktree, &target, None)?;
        } else {
            Self::refuse_nested_metadata(worktree)?;
            let Some(current) = self.worktree_head(worktree)? else {
                return self.complete(worktree, &target);
            };
            if current != target {
                let changed = self.changed(&current, &target)?;
                let paths: Vec<String> = changed.iter().cloned().collect();
                let mut edited: BTreeSet<String> = self
                    .dirty(worktree)?
                    .into_iter()
                    .filter(|p| changed.contains(p))
                    .collect();
                // The Git index can hide ignored neighbours and assume-unchanged files.
                // Verify actual bytes and modes even when status says clean.
                for path in &changed {
                    lock.guard().verify_node(&worktree.join(path))?;
                }
                edited.extend(self.unreviewed(worktree, &current, &paths)?);
                let edited: Vec<String> = edited.into_iter().collect();
                let conflicts = self.unreviewed(worktree, &target, &edited)?;
                if !conflicts.is_empty() {
                    return Err(in_the_way(&conflicts));
                }
                self.unlock(worktree)?;
                let moved = match edited.is_empty() {
                    true => self
                        .git
                        .run(
                            worktree,
                            &[
                                "checkout",
                                "--detach",
                                "--quiet",
                                "--no-overwrite-ignore",
                                &target,
                            ],
                            None,
                        )
                        .and_then(|_| self.verify_worktree(worktree, &target, Some(&changed))),
                    // The process ended during an earlier one: some files are there already.
                    false => self.place(worktree, &target, &paths),
                };
                if let Err(e) = moved {
                    // Whoever wrote something else there meanwhile keeps it; the rest goes back.
                    let odd = self.unreviewed(worktree, &current, &paths)?;
                    let mut kept = self.unreviewed(worktree, &target, &odd)?;
                    kept.retain(|path| !self.cut_short(worktree, &target, path));
                    let mut ours = paths;
                    ours.retain(|path| !kept.contains(path));
                    self.place(worktree, &current, &ours)?;
                    if kept.is_empty() {
                        return Err(e);
                    }
                    let mut details = e.details.clone().unwrap_or_else(|| json!({}));
                    let kept: Vec<_> = kept.iter().map(|path| worktree.join(path)).collect();
                    details["kept"] = json!(kept);
                    return Err(e.details(details));
                }
            }
        }
        if self.worktree_head(worktree)?.as_ref() != Some(&target) {
            return Err(Code::Internal.err("worktree HEAD did not move to the commit"));
        }
        Ok(())
    }

    /// Make the rest of a worktree whose Git was stopped while it made it. `HEAD` is the commit
    /// that one was for.
    fn complete(&self, worktree: &Path, commit: &str) -> Result<()> {
        let Some(name) = self.linked(worktree)? else {
            return Err(Code::GitFailed.err("the worktree has no commit"));
        };
        let begun = (self.linked_head(&name)).unwrap_or_else(|_| commit.to_owned());
        let files: BTreeSet<String> = (self.files(commit)?.into_keys())
            .chain(self.files(&begun)?.into_keys())
            .collect();
        let files: Vec<String> = files.into_iter().collect();
        let theirs = self.theirs(worktree, [commit, &begun], &files)?.1;
        if !theirs.is_empty() {
            return Err(in_the_way(&theirs));
        }
        self.place(worktree, commit, &files)?;
        // Until it is done, Git does not let anybody remove it.
        match fs::remove_file(self.dir.join("worktrees").join(&name).join("locked")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Of `paths`, those that are not as the first of `ends` has them, and of these the ones that
    /// somebody else made what they are. One that is missing, or has only the beginning of what
    /// either commit has, is where Git was stopped and no edit.
    fn theirs(
        &self,
        worktree: &Path,
        ends: [&str; 2],
        paths: &[String],
    ) -> Result<(Vec<String>, Vec<String>)> {
        let odd = self.unreviewed(worktree, ends[0], paths)?;
        let mut theirs = self.unreviewed(worktree, ends[1], &odd)?;
        theirs.retain(|path| !ends.iter().any(|end| self.cut_short(worktree, end, path)));
        Ok((odd, theirs))
    }

    /// Bring the worktree to `commit` when an apply round that moved it between `commit` and
    /// `other` is still open, to finish the round or to take it back. `HEAD` does not say how far
    /// Git came, so every file the two differ in is looked at.
    pub fn resume(
        &self,
        lock: &TxLock,
        worktree: &Path,
        commit: &str,
        other: Option<&str>,
    ) -> Result<()> {
        let head = self.worktree_head(worktree)?;
        let ends = match other {
            Some(other) => [self.resolve(commit)?, self.resolve(other)?],
            None => [self.resolve(commit)?, self.resolve(commit)?],
        };
        let there = head.as_ref() == Some(&ends[0]);
        if !head.is_some_and(|head| ends.contains(&head)) {
            return self.checkout(lock, worktree, commit);
        }
        self.check_lock(lock)?;
        lock.guard().verify(worktree)?;
        let mut paths: Vec<_> = self.changed(&ends[1], &ends[0])?.into_iter().collect();
        for path in &paths {
            lock.guard().verify_node(&worktree.join(path))?;
        }
        let (odd, theirs) = self.theirs(worktree, [&ends[0], &ends[1]], &paths)?;
        if !there && !theirs.is_empty() {
            return Err(in_the_way(&theirs));
        }
        if there && odd.len() == theirs.len() {
            return Ok(());
        }
        // An edit made next to a checkout that is there already is one like any other.
        paths.retain(|path| !theirs.contains(path));
        self.place(worktree, &ends[0], &paths)
    }

    /// Batch-one local initialization, after Service has authorized repo.init. Changing
    /// an existing destination or using a hosted repository requires approve_remote.
    pub fn set_remote(&self, lock: &TxLock, url: &str) -> Result<()> {
        self.check_lock(lock)?;
        self.require()?;
        if let Some(path) = local_remote(url) {
            lock.guard().verify(path)?;
        }
        check_remote_url(url)?;
        let head = self
            .head()?
            .ok_or_else(|| Code::Blocked.err("initialize the library before setting a remote"))?;
        let approval = self.remote_identity(lock, url, &self.library_id(&head)?)?;
        if let Some(state) = self.remote_record()? {
            if state.approval.as_ref() != Some(&approval) {
                return Err(Code::NeedsLocalConfirmation
                    .err("approve the changed repository on this device"));
            }
        } else if self.remote_url()?.is_some() {
            return Err(Code::Blocked.err("remote approval is missing"));
        }
        self.install_remote(lock, url, approval, None)
    }

    /// Configured remote URL, `None` when no remote is set. Read-only; `sync.run` skips the
    /// push when this is `None`.
    pub fn remote(&self) -> Result<Option<String>> {
        self.require()?;
        self.remote_url()
    }

    /// Clear scratch files (isolated indexes, exported trees, temporary remote records) that
    /// an interrupted call left under `git_state()`. Called under the lock before every
    /// mutating operation, so nothing else can be using them.
    pub fn recover(&self, lock: &TxLock) -> Result<()> {
        self.check_lock(lock)?;
        self.clean_scratch(lock)
    }

    fn remote_url(&self) -> Result<Option<String>> {
        let args = ["config", "--get", "remote.origin.url"];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        match out.status.code() {
            Some(0) => Ok(Some(trim(out.stdout)?)),
            Some(1) => Ok(None),
            _ => Err(failure(&args, &out)),
        }
    }

    fn remote_state(&self) -> PathBuf {
        self.state.join("remote.json")
    }

    /// Scan outgoing history, then fast-forward push `main`.
    ///
    /// No remote or no commit → `not_found`; findings in any unpushed commit → `scan_rejected`
    /// (nothing is sent); remote ahead or a concurrent push → `push_rejected` (never forced,
    /// local `main` untouched). On success the remote commit is recorded in `state/git/`.
    pub fn push(&self, lock: &TxLock) -> Result<Pushed> {
        self.check_lock(lock)?;
        self.require()?;
        let head = self
            .head()?
            .ok_or_else(|| Code::NotFound.err("main has no commit to push"))?;
        self.push_exact(lock, &head, None)
    }

    /// Push exactly `expected`, the `main` the caller decided on under its lock: the scan and
    /// the push use that object ID, never the movable branch, and `main` must still be it
    /// before and after the scan (`plan_changed` otherwise, nothing sent). With `remote`, the
    /// configured URL must still be that one. Only the commit that was sent is recorded.
    pub fn push_exact(
        &self,
        lock: &TxLock,
        expected: &str,
        remote: Option<&str>,
    ) -> Result<Pushed> {
        self.push_checked(lock, expected, remote, &pause_on_recipient_change)
    }

    // A new device may have unpublished source commits from before it
    // joined the recipient list. Build only the enrollment child on the
    // verified remote. Never reset main or publish the pending sources.
    pub(crate) fn enrollment_child(
        &self,
        lock: &TxLock,
        local: &str,
        change: &RepoChangeset,
    ) -> Result<String> {
        self.check_lock(lock)?;
        let parent = change
            .parent
            .as_deref()
            .ok_or_else(|| Code::Blocked.err("missing enrollment parent"))?;
        if self.head()?.as_deref() != Some(local)
            || self.anchor()?.as_deref() != Some(parent)
            || change
                .changes
                .iter()
                .any(|c| !c.path.starts_with("secrets/") && !c.path.ends_with(".age"))
        {
            return Err(Code::PlanChanged.err("review enrollment again"));
        }
        self.build_commit(lock, change, None, None)
    }

    fn publication_plan(
        &self,
        lock: &TxLock,
        (approval, trusted): (Destination, Option<String>),
        expected: &str,
        main: &str,
        check: &RecipientCheck<'_>,
    ) -> Result<(Destination, Option<String>, String)> {
        let head = self.resolve(expected)?;
        let moved = || Code::PlanChanged.err("main moved while publishing; nothing was sent");
        if self.head()?.as_deref() != Some(main)
            || (main != head
                && (trusted.is_none()
                    || self.parents(&head)? != [trusted.as_deref().unwrap_or_default()]))
        {
            return Err(moved());
        }
        let host = self.scan_host(lock, &approval.repo_id);
        if let Err(error) =
            scan::outgoing_with(&self.git, &self.dir, trusted.as_deref(), &head, &host)
        {
            if Code::ScanRejected.is(&error) {
                self.quarantine(&head)?;
            }
            return Err(error);
        }
        if self
            .remote_record()?
            .is_some_and(|state| state.joining.is_some())
        {
            return Err(Code::Blocked.err("complete the verified join before publishing"));
        }
        self.check_publication(&head, trusted.as_deref(), check)?;
        self.validate_deletions(trusted.as_deref(), &head)?;
        Ok((approval, trusted, head))
    }

    /// C2 supplies the host-side check. It receives only digests, generations and OIDs.
    pub fn push_checked(
        &self,
        lock: &TxLock,
        expected: &str,
        remote: Option<&str>,
        check: &RecipientCheck<'_>,
    ) -> Result<Pushed> {
        self.push_candidate(lock, expected, expected, remote, check)
    }

    pub(crate) fn push_candidate(
        &self,
        lock: &TxLock,
        expected: &str,
        main: &str,
        remote: Option<&str>,
        check: &RecipientCheck<'_>,
    ) -> Result<Pushed> {
        self.check_lock(lock)?;
        self.require()?;
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::NotFound.err("no remote is configured"))?;
        if remote.is_some_and(|r| r != url) {
            return Err(
                Code::PlanChanged.err("the remote changed while publishing; nothing was sent")
            );
        }
        let approved = self.approved(lock, &url)?;
        let (approval, trusted, head) =
            self.publication_plan(lock, approved, expected, main, check)?;
        let moved = || Code::PlanChanged.err("main moved while publishing; nothing was sent");
        self.at("push:scanned");
        if self.head()?.as_deref() != Some(main) {
            return Err(moved());
        }
        // The remote must still be the one checked before the scan (and the one the caller
        // approved); the push itself is pinned to that URL either way.
        if self.remote_url()?.as_deref() != Some(url.as_str()) {
            return Err(
                Code::PlanChanged.err("the remote changed while publishing; nothing was sent")
            );
        }
        if self.approved(lock, &url)? != (approval, trusted.clone()) {
            return Err(moved());
        }
        let actual = self.advertised(lock.round(), &url)?;
        self.descends(actual.as_deref(), trusted.as_deref(), &head)?;
        self.root_commit(&head)?;
        let updated = self.push_ref(lock.round(), &url, actual.as_deref(), &head)?;
        self.record_trusted(lock, &url, &head)?;
        Ok(Pushed {
            remote: head,
            updated,
        })
    }

    /// The remote's `main` is still what `head` was checked against.
    fn descends(&self, actual: Option<&str>, trusted: Option<&str>, head: &str) -> Result<()> {
        if let Some(base) = trusted {
            if actual != Some(base) || !self.ancestor(base, head)? {
                return Err(
                    Code::PushRejected.err("the trusted remote changed; fetch before publishing")
                );
            }
        } else if let Some(base) = actual {
            if self.resolve(base).ok().as_deref() != Some(base) || !self.ancestor(base, head)? {
                return Err(Code::PushRejected.err("fetch the remote before publishing"));
            }
        }
        Ok(())
    }

    /// Decide under the lock exactly what a sync round publishes: this `main`, checked like
    /// every publication, onto the recorded baseline. `None`: the remote already has it.
    pub(crate) fn outgoing(
        &self,
        lock: &TxLock,
        url: &str,
        head: &str,
        check: &RecipientCheck<'_>,
    ) -> Result<Option<Outgoing>> {
        self.check_lock(lock)?;
        let recorded = self.recorded(url)?;
        if recorded.1.as_deref() == Some(head) {
            return Ok(None);
        }
        let (destination, base, head) = self.publication_plan(lock, recorded, head, head, check)?;
        self.at("push:scanned");
        if self.head()?.as_ref() != Some(&head) || self.remote_url()?.as_deref() != Some(url) {
            return Err(Code::PlanChanged
                .err("main or the remote moved while publishing; nothing was sent"));
        }
        self.root_commit(&head)?;
        let (count, _) = self.backlog(&head)?;
        Ok(Some(Outgoing {
            count,
            url: url.to_owned(),
            destination,
            base,
            head,
        }))
    }

    /// Publish without the transaction lock. The remote is asked for its `main` first; its
    /// identity is the last thing checked, right before the push. New commits on `main` are not
    /// part of it: only `out.head` is sent, by its ID. `false`: the remote already had it.
    pub(crate) fn send(&self, round: &RoundLock, out: &Outgoing) -> Result<bool> {
        let actual = self.advertised(Some(round), &out.url)?;
        self.descends(actual.as_deref(), out.base.as_deref(), &out.head)?;
        self.recognize(round.guard(), &out.url, &out.destination)?;
        self.push_ref(Some(round), &out.url, out.base.as_deref(), &out.head)
    }

    /// Whether a push without an answer arrived: only a look at the same remote, never a second
    /// push. `false` when it did not until now, or that cannot be found out.
    pub(crate) fn arrived(&self, round: &RoundLock, out: &Outgoing) -> bool {
        let look = || -> Result<bool> {
            self.recognize(round.guard(), &out.url, &out.destination)?;
            let Some(tip) = self.advertised(Some(round), &out.url)? else {
                return Ok(false);
            };
            if tip != out.head && self.resolve(&tip).ok().as_ref() != Some(&tip) {
                self.fetch_into(Some(round), &out.url, FETCHED, &tip)?;
            }
            self.ancestor(&out.head, &tip)
        };
        look().unwrap_or(false)
    }

    /// Record what was sent. Whatever this machine did meanwhile stays: only the baseline
    /// moves, only forward, and never past the commit that was sent.
    pub(crate) fn record_sent(&self, lock: &TxLock, out: &Outgoing) -> Result<()> {
        self.check_lock(lock)?;
        let (destination, trusted) = self.recorded(&out.url)?;
        if destination != out.destination {
            return Err(Code::PlanChanged.err("remote changed while recording its head"));
        }
        if let Some(trusted) = trusted {
            if self.ancestor(&out.head, &trusted)? {
                return Ok(());
            }
        }
        self.record_trusted(lock, &out.url, &out.head)
    }

    /// Move the remote's `main` from `base` to `head`, and only that. The caller validates
    /// history, recipients and the remote identity first, and decides when it may advance the
    /// anchor.
    ///
    /// Asking for `main` beforehand says nothing about the moment of the push: a plain push
    /// creates a deleted branch again and fast-forwards one that was reset. The push therefore
    /// names the value it replaces (nothing, for the first one), which Git compares with what
    /// the remote announces in that very session and the remote again when it moves the ref.
    /// `--force-with-lease` also drops Git's own check for a fast-forward, so that is made here:
    /// with both, history is never rewritten.
    ///
    /// An error for which `unanswered` holds is no refusal: the commit may still arrive.
    fn push_ref(
        &self,
        round: Option<&RoundLock>,
        url: &str,
        base: Option<&str>,
        head: &str,
    ) -> Result<bool> {
        // As close to the push as possible: where it goes, and that it only adds.
        self.check_transport(url)?;
        if let Some(base) = base {
            if !self.ancestor(base, head)? {
                return Err(Code::PushRejected.err("fetch the remote before publishing"));
            }
        }
        if cancel::cancelled() {
            return Err(Code::Cancelled.err("cancelled before the push"));
        }
        if cancel::time_left(Duration::MAX).is_zero() {
            return Err(Code::GitFailed.err("no network time was left for the push"));
        }
        let lease = format!("--force-with-lease={MAIN}:{}", base.unwrap_or_default());
        // A bare ID would also match a branch or tag of that name, and Git would send that.
        let refspec = format!("{head}^{{commit}}:{MAIN}");
        let args = [
            "-c",
            "push.followTags=false",
            "-c",
            "http.followRedirects=false",
            "push",
            "--porcelain",
            "--no-verify",
            "--no-follow-tags",
            "--recurse-submodules=no",
            &lease,
            "--",
            url,
            &refspec,
        ];
        let out = self
            .git
            .transfer(&self.dir, &args, &transport_env(), round)
            .map_err(no_answer)?;
        let result = push_result(&String::from_utf8_lossy(&out.stdout), &refspec);
        match result {
            Some(PushResult::Refused) => {
                Err(Code::PushRejected.err("remote main moved; fetch and merge before publishing"))
            }
            Some(result) if out.status.success() => Ok(result == PushResult::Updated),
            _ => Err(no_answer(
                Code::GitFailed.err("Git did not confirm the publication"),
            )),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PushResult {
    Updated,
    UpToDate,
    Refused,
}

/// A push that was started and ended without the remote's answer. The remote may have all of it
/// and move `main` later, so that nothing is there yet proves nothing.
pub(crate) fn no_answer(e: crate::Error) -> crate::Error {
    let error = match Code::Cancelled.is(&e) {
        true => Code::Cancelled.err("已取消；还不能确定有没有推上去，下次同步会核对"),
        false => Code::GitFailed.err("推送没有得到回答；还不能确定有没有推上去，下次同步会核对"),
    };
    let mut details = e.details.unwrap_or_else(|| json!({}));
    details["publication"] = json!("unknown");
    error.details(details)
}

/// Whether the push may still arrive.
pub(crate) fn unanswered(e: &crate::Error) -> bool {
    e.details
        .as_ref()
        .is_some_and(|d| d["publication"] == "unknown")
}

/// What `git push --porcelain` says about the one update it was asked for. `None` for
/// everything else, also another source, another target or more than one update: then only the
/// remote itself can tell what happened.
fn push_result(stdout: &str, refspec: &str) -> Option<PushResult> {
    let mut updates = stdout
        .lines()
        .filter(|line| line.get(1..2) == Some("\t"))
        .map(|line| line.splitn(3, '\t').collect::<Vec<_>>());
    let (Some(update), None) = (updates.next(), updates.next()) else {
        return None;
    };
    let [flag, spec, summary] = update[..] else {
        return None;
    };
    if spec != refspec || stdout.lines().filter(|l| l.starts_with("To ")).count() != 1 {
        return None;
    }
    match flag {
        " " | "*" => Some(PushResult::Updated),
        "=" => Some(PushResult::UpToDate),
        // The remote took the commits and never said what became of the ref.
        "!" if summary.starts_with("[remote failure]") => None,
        "!" => Some(PushResult::Refused),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{check_remote, push_result, PushResult};

    /// The lines Git 2.39 and 2.45 print.
    #[test]
    fn only_the_requested_update_counts_as_an_answer() {
        let spec = "1a0b^{commit}:refs/heads/main";
        let line = |flag: &str, spec: &str, summary: &str| {
            format!("To file:///paper.git\n{flag}\t{spec}\t{summary}\nDone\n")
        };
        for (text, expected) in [
            (line(" ", spec, "1fd0..1a0b"), Some(PushResult::Updated)),
            (line("*", spec, "[new branch]"), Some(PushResult::Updated)),
            (line("=", spec, "[up to date]"), Some(PushResult::UpToDate)),
            (
                line("!", spec, "[rejected] (stale info)"),
                Some(PushResult::Refused),
            ),
            (
                line("!", spec, "[remote rejected] (hook declined)"),
                Some(PushResult::Refused),
            ),
            (
                line(
                    "!",
                    spec,
                    "[remote failure] (remote failed to report status)",
                ),
                None,
            ),
            // Never asked for, so never taken for success.
            (line("+", spec, "1fd0...1a0b (forced update)"), None),
            (
                line(" ", "refs/heads/1a0b:refs/heads/main", "1fd0..2b3c"),
                None,
            ),
            (
                line(" ", "1a0b^{commit}:refs/heads/other", "1fd0..1a0b"),
                None,
            ),
            (line(" ", spec, "a..b") + &line(" ", spec, "a..b"), None),
            (
                format!("To file:///other.git\n{}", line(" ", spec, "a..b")),
                None,
            ),
            (String::new(), None),
        ] {
            assert_eq!(push_result(&text, spec), expected, "{text}");
        }
    }

    #[test]
    fn remotes_without_credentials_only() {
        for url in [
            "/tmp/remote.git",
            "file:///tmp/remote.git",
            "https://github.com/org/repo.git",
            "ssh://git@github.com/org/repo.git",
            "git@github.com:org/repo.git",
        ] {
            check_remote(url).unwrap();
        }
        for url in [
            "",
            "-uhttps://x/y",
            "https://user:pw@github.com/org/repo.git",
            "https://token@github.com/org/repo.git",
            "https://github.com/org/repo.git?token=abc",
            "ssh://git:pw@github.com/org/repo.git",
            "ext::sh -c touch% /tmp/pwned",
            "http://github.com/org/repo.git",
            "relative/path.git",
            "git@github.com:",
            "a b@host:path",
        ] {
            let err = check_remote(url).unwrap_err();
            assert_eq!(err.code, "invalid_params", "{url}");
            assert!(!err.message.contains("pw") || url.is_empty(), "{url}");
        }
    }
}

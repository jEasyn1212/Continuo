//! A5 · staging repository, commits from confirmed bytes and fast-forward push
//! (`docs/m1-interfaces.md` § A5).
//!
//! The staging repository (`LocalPaths::staging()`) holds `main`; the active worktree is a
//! detached checkout. Commits are built with an isolated index from exactly the bytes in a
//! `RepoChangeset` (never `git add -A`), on top of the change set's `parent`, after
//! `scan::precommit`. Push runs `scan::outgoing` first, only fast-forwards `main`, never
//! forces, and stops on a race (`push_rejected`). Batch 1 pushes only to a local bare
//! repository; other remotes are `blocked` until C1 verifies privacy.
//! Every mutating method takes `&TxLock` and refuses one taken for other `LocalPaths`.
//! Bookkeeping lives under `LocalPaths::git_state()`; `recover` clears scratch files an
//! interrupted call left there (each commit, checkout and push is otherwise atomic on its own).
//!
//! Layout: `staging/` is a bare repository (`--template=` so no hooks are copied) with branch
//! `main` and fixed configuration. The active worktree is a linked worktree of it
//! (`git worktree add --detach`), so its root `.git` is a file pointing at
//! `staging/worktrees/<name>`. Each commit reads `main` into a fresh index file
//! `state/git/index-<uuid>`, feeds the confirmed blobs with `hash-object -w --no-filters` and
//! `update-index --index-info` (removals as mode 0), re-reads the index and blobs to prove nothing else was staged
//! and no byte was converted, then `write-tree`, `commit-tree` and `update-ref` with the old
//! value. The last commit known to be on the remote is `state/git/remote.json`.
use crate::{
    v2::{
        contract::{sha256_hex, Code, LocalPaths, RepoChangeset, RepoEntry, TxLock},
        git::{
            control::{export_tree, failure, ls_tree, read_blobs, safe_relative, Entry, Git},
            scan,
        },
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
};

/// Largest blob read back from the staging repository (matches the scan limit).
const MAX_BLOB: u64 = 50 * 1024 * 1024;
const MAIN: &str = "refs/heads/main";
const REFSPEC: &str = "refs/heads/main:refs/heads/main";

#[derive(Debug, Clone)]
pub struct Staging {
    dir: PathBuf,
    state: PathBuf,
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

/// `state/git/remote.json`: the last commit this device saw on the remote, per remote URL.
#[derive(Serialize, Deserialize)]
struct Trusted {
    /// `sha256_hex` of the remote URL, so a changed remote starts over.
    remote: String,
    commit: String,
}

/// Removes scratch files (isolated index and its lock) on every exit path.
struct Scratch(Vec<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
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
        return if rest.starts_with('/') {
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

/// Batch 1 only sends to a local bare repository; anything else waits for C1's privacy check.
fn check_local_bare(url: &str) -> Result<()> {
    let blocked = || {
        Code::Blocked.err(
            "this version only pushes to a local bare repository; other remotes need the privacy check of a later release",
        )
    };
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
        }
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

    /// The lock must have been taken for the same `LocalPaths` as this repository.
    fn check_lock(&self, lock: &TxLock) -> Result<()> {
        if lock.paths().staging() != self.dir || lock.paths().git_state() != self.state {
            return Err(Code::Internal.err("the transaction lock belongs to other local paths"));
        }
        Ok(())
    }

    fn require(&self) -> Result<()> {
        if self.exists() {
            Ok(())
        } else {
            Err(Code::NotFound.err("the staging repository is not initialized"))
        }
    }

    fn state_dir(&self) -> Result<&Path> {
        fs::create_dir_all(&self.state)?;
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
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/heads/main^{commit}",
        ];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        if out.status.success() {
            Ok(Some(trim(out.stdout)?))
        } else if out.status.code() == Some(1) {
            Ok(None)
        } else {
            Err(failure(&args, &out))
        }
    }

    fn resolve(&self, commit: &str) -> Result<String> {
        if commit.is_empty() || commit.starts_with('-') || commit.contains(char::is_whitespace) {
            return Err(Code::InvalidParams.err("invalid commit"));
        }
        let spec = format!("{commit}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", spec.as_str()];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        if out.status.success() {
            trim(out.stdout)
        } else {
            Err(Code::NotFound.err("commit not found in the staging repository"))
        }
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
        self.check_lock(lock)?;
        self.require()?;
        let head = self.head()?;
        if changes.parent != head {
            return Err(Code::PlanChanged.err("main moved since the preview; preview again"));
        }
        if changes.changes.is_empty() {
            return head.ok_or_else(|| Code::Internal.err("the first commit needs files"));
        }
        let state = self.state_dir()?;
        let base = tempfile::Builder::new().prefix("tree-").tempdir_in(state)?;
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
        if let (true, Some(head)) = (unchanged, &head) {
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
        scan::precommit(changes, head.as_ref().map(|_| base.path()))?;
        drop(base);

        let index = state.join(format!("index-{}", uuid::Uuid::new_v4()));
        let _scratch = Scratch(vec![index.clone(), index.with_extension("lock")]);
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
            if trim(self.run(&["rev-parse", &format!("{head}^{{tree}}")], None)?)? == tree_oid {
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
        let commit = trim(self.run(&args, Some(message.as_bytes()))?)?;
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

    /// Is `worktree` a linked worktree of this staging repository?
    fn owns(&self, worktree: &Path) -> Result<bool> {
        let Ok(text) = fs::read_to_string(worktree.join(".git")) else {
            return Ok(false);
        };
        let Some(admin) = text.trim().strip_prefix("gitdir: ") else {
            return Ok(false);
        };
        let (Ok(admin), Ok(root)) = (
            fs::canonicalize(admin),
            fs::canonicalize(self.dir.join("worktrees")),
        ) else {
            return Ok(false);
        };
        Ok(admin.starts_with(root))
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
        if entries.is_empty() {
            return Ok(());
        }
        let input: String = entries.iter().map(|e| format!("{}\n", e.path)).collect();
        let out = self.git.run(
            worktree,
            &["hash-object", "--no-filters", "--stdin-paths"],
            Some(input.as_bytes()),
        )?;
        let hashes = String::from_utf8_lossy(&out);
        let differ: Vec<&str> = entries
            .iter()
            .zip(hashes.lines().chain(std::iter::repeat("")))
            .filter(|(e, h)| e.oid != *h)
            .map(|(e, _)| e.path.as_str())
            .collect();
        if !differ.is_empty() {
            return Err(Code::GitFailed
                .err("worktree bytes differ from the commit; a line-ending or filter setting converted them")
                .details(json!({ "paths": differ })));
        }
        Ok(())
    }

    /// Paths with local edits or untracked files in the worktree (`status --porcelain -z`).
    fn dirty(&self, worktree: &Path) -> Result<BTreeSet<String>> {
        let out = self.git.run(
            worktree,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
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
    /// against the commit.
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
            let current = trim(self.git.run(
                worktree,
                &["rev-parse", "--verify", "HEAD"],
                None,
            )?)?;
            if current != target {
                let out = self.run(
                    &[
                        "diff-tree",
                        "-r",
                        "-z",
                        "--name-only",
                        "--no-renames",
                        &current,
                        &target,
                    ],
                    None,
                )?;
                let changed: BTreeSet<String> = out
                    .split(|&b| b == 0)
                    .filter(|r| !r.is_empty())
                    .map(|r| String::from_utf8_lossy(r).into_owned())
                    .collect();
                let conflicts: Vec<String> = self
                    .dirty(worktree)?
                    .into_iter()
                    .filter(|p| changed.contains(p))
                    .collect();
                if !conflicts.is_empty() {
                    return Err(Code::ExternalChange
                        .err("the worktree has unreviewed edits on files this checkout changes")
                        .details(json!({ "paths": conflicts })));
                }
                self.git.run(
                    worktree,
                    &["checkout", "--detach", "--quiet", &target],
                    None,
                )?;
                self.verify_worktree(worktree, &target, Some(&changed))?;
            }
        }
        let now = trim(
            self.git
                .run(worktree, &["rev-parse", "--verify", "HEAD"], None)?,
        )?;
        if now != target {
            return Err(Code::Internal.err("worktree HEAD did not move to the commit"));
        }
        Ok(())
    }

    /// Set the remote URL (no credentials in it). Batch 1: only an existing local bare
    /// repository (absolute path or `file://`); any other remote is `blocked`. A different URL
    /// forgets nothing on disk, but the recorded remote commit only applies to the URL it was
    /// recorded for.
    pub fn set_remote(&self, lock: &TxLock, url: &str) -> Result<()> {
        self.check_lock(lock)?;
        self.require()?;
        check_remote(url)?;
        check_local_bare(url)?;
        if let Some(path) = local_remote(url) {
            lock.guard().verify(path)?;
        }
        self.run(&["config", "remote.origin.url", url], None)?;
        Ok(())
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
        let entries = match fs::read_dir(&self.state) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let kind = entry.file_type()?;
            if name.starts_with("tree-") && kind.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else if (name.starts_with("index-") || name.starts_with(".remote-")) && kind.is_file()
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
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

    /// Last commit recorded on `url`, if it still exists locally.
    fn trusted(&self, url: &str) -> Result<Option<String>> {
        let text = match fs::read(self.remote_state()) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let trusted: Trusted = serde_json::from_slice(&text)
            .map_err(|_| Code::Internal.err("state/git/remote.json is unreadable"))?;
        if trusted.remote != sha256_hex(url.as_bytes()) {
            return Ok(None);
        }
        let spec = format!("{}^{{commit}}", trusted.commit);
        let out = self
            .git
            .output(&self.dir, &["cat-file", "-e", &spec], None, &[])?;
        Ok(out.status.success().then_some(trusted.commit))
    }

    fn record_trusted(&self, url: &str, commit: &str) -> Result<()> {
        let state = self.state_dir()?;
        let body = serde_json::to_vec_pretty(&Trusted {
            remote: sha256_hex(url.as_bytes()),
            commit: commit.to_owned(),
        })?;
        let mut file = tempfile::Builder::new()
            .prefix(".remote-")
            .tempfile_in(state)?;
        file.write_all(&body)?;
        file.as_file().sync_all()?;
        private(file.path(), 0o600)?;
        file.persist(self.remote_state())
            .map_err(|e| crate::Error::from(e.error))?;
        Ok(())
    }

    /// Scan outgoing history, then fast-forward push `main`.
    ///
    /// No remote or no commit → `not_found`; findings in any unpushed commit → `scan_rejected`
    /// (nothing is sent); remote ahead or a concurrent push → `push_rejected` (never forced,
    /// local `main` untouched). On success the remote commit is recorded in `state/git/`.
    pub fn push(&self, lock: &TxLock) -> Result<Pushed> {
        self.check_lock(lock)?;
        self.require()?;
        let url = self
            .remote_url()?
            .ok_or_else(|| Code::NotFound.err("no remote is configured"))?;
        check_remote(&url)?;
        check_local_bare(&url)?;
        let head = self
            .head()?
            .ok_or_else(|| Code::NotFound.err("main has no commit to push"))?;
        let trusted = self.trusted(&url)?;
        scan::outgoing(&self.git, &self.dir, trusted.as_deref(), &head)?;
        let args = ["push", "--porcelain", "--no-verify", "--", &url, REFSPEC];
        let out = self.git.output(&self.dir, &args, None, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().find(|l| l.split('\t').nth(1) == Some(REFSPEC));
        let updated = match line.and_then(|l| l.chars().next()) {
            Some('=') => false,
            Some(' ' | '*') => true,
            Some('!') => {
                let reason = line.and_then(|l| l.split('\t').nth(2)).unwrap_or_default();
                return Err(Code::PushRejected
                    .err("the remote main has moved; nothing was forced. Fetch and merge, then sync again")
                    .details(json!({ "reason": reason })));
            }
            Some(flag) => {
                return Err(Code::Internal.err(format!("unexpected push result `{flag}`")))
            }
            None => return Err(failure(&args, &out)),
        };
        if !out.status.success() {
            return Err(failure(&args, &out));
        }
        self.record_trusted(&url, &head)?;
        Ok(Pushed {
            remote: head,
            updated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::check_remote;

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

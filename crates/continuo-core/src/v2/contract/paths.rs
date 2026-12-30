//! Local directory layout (format v1 section 8), 0.7 directory refusal and the one local
//! transaction lock.
//!
//! Construction never touches the file system. Before any I/O, `PathGuard::verify` checks the
//! physical path: no 0.7 data directory reached through an alias (symlinked parent, same
//! directory identity), and no user-owned symbolic link below the home directory. Reads, the
//! lock, the writer's state and Git all go through the same guard.
use super::{
    cancel,
    error::Code,
    limits::Limit,
    lock_line::{self, Place, Refused},
    NodeState,
};
use crate::Result;
use fs2::FileExt;
use serde_json::json;
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

/// `~/.config/continuo/` and its fixed subdirectories. Each package writes only below its own
/// state directory so parallel packages never collide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPaths {
    config: PathBuf,
}

impl LocalPaths {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            config: config_dir.into(),
        }
    }

    /// Default root for a given home: `<home>/.config/continuo`.
    pub fn for_home(home: &Path) -> Self {
        Self::new(home.join(".config").join("continuo"))
    }

    pub fn config_dir(&self) -> &Path {
        &self.config
    }

    /// Never pushed. Format v1 section 4. Written only once the selected layout exists.
    pub fn local_toml(&self) -> PathBuf {
        self.config.join("local.toml")
    }

    /// Staging repository holding `main` (A5).
    pub fn staging(&self) -> PathBuf {
        self.config.join("staging")
    }

    /// Required local state; never treated as a cache.
    pub fn state(&self) -> PathBuf {
        self.config.join("state")
    }

    /// Trusted repository identity recorded by `repo.init` / `repo.join` before `local.toml`
    /// can name a layout: worktree, `repo_id`, device (A6).
    pub fn repo_state(&self) -> PathBuf {
        self.state().join("repo.toml")
    }

    /// Writer journals, backups, baselines and receipts (A3 only).
    pub fn writer_state(&self) -> PathBuf {
        self.state().join("writer")
    }

    /// Trusted remote commit, Git journal and other Git bookkeeping (A5 only).
    pub fn git_state(&self) -> PathBuf {
        self.state().join("git")
    }

    /// Import bookkeeping, if any (A4 only).
    pub fn import_state(&self) -> PathBuf {
        self.state().join("import")
    }

    /// Permanent takeover backups, takeover state and its journal (C5 only).
    pub fn takeover_state(&self) -> PathBuf {
        self.state().join("takeover")
    }

    /// The single local transaction lock shared by App, CLI, Web and background runs.
    pub fn lock_file(&self) -> PathBuf {
        self.state().join("transaction.lock")
    }

    /// Held by the one operation that talks to the remote (`RoundLock`).
    pub fn round_file(&self) -> PathBuf {
        self.state().join("sync-round.lock")
    }

    /// Generated output, including `out/held/`.
    pub fn out(&self) -> PathBuf {
        self.config.join("out")
    }

    /// Isolated checkouts of third-party sources; a cache, safe to delete.
    pub fn vendor_cache(&self) -> PathBuf {
        self.config.join("cache").join("vendor")
    }

    /// Locally installed adapters.
    pub fn adapters(&self) -> PathBuf {
        self.config.join("adapters")
    }
}

/// Lexical normalization of an absolute path; `..` pops a component without touching disk.
fn lexical(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Some(out)
}

/// 0.7 data directories v2 must never open, write or reuse: `~/.continuo` and the directory
/// named by `CONTINUO_DATA_DIR`. A relative or `~/` value is expanded against every base it
/// could mean (the process directory and the home directory), and all of them are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyDirs {
    dirs: Vec<PathBuf>,
}

impl LegacyDirs {
    pub fn new(home: &Path, data_dir: Option<&Path>) -> Self {
        Self::with_cwd(home, data_dir, None)
    }

    /// `cwd` is the base 0.7 would have used for a relative `CONTINUO_DATA_DIR`.
    pub fn with_cwd(home: &Path, data_dir: Option<&Path>, cwd: Option<&Path>) -> Self {
        let mut candidates = vec![home.join(".continuo")];
        if let Some(data) = data_dir.filter(|d| !d.as_os_str().is_empty()) {
            if data.is_absolute() {
                candidates.push(data.to_path_buf());
            } else if let Ok(rest) = data.strip_prefix("~") {
                candidates.push(home.join(rest));
            } else {
                candidates.push(home.join(data));
                if let Some(cwd) = cwd {
                    candidates.push(cwd.join(data));
                }
            }
        }
        let mut dirs: Vec<PathBuf> = candidates.iter().filter_map(|d| lexical(d)).collect();
        dirs.sort();
        dirs.dedup();
        Self { dirs }
    }

    /// Reads `CONTINUO_DATA_DIR` only to refuse that directory; v2 never chooses a path from it.
    pub fn from_env(home: &Path) -> Self {
        let data_dir = std::env::var_os("CONTINUO_DATA_DIR").map(PathBuf::from);
        let cwd = std::env::current_dir().ok();
        Self::with_cwd(home, data_dir.as_deref(), cwd.as_deref())
    }

    pub fn dirs(&self) -> &[PathBuf] {
        &self.dirs
    }

    /// The same directories under their physical spelling as well (a home reached through a
    /// symbolic link), so the lexical refusal holds for either spelling. Read-only I/O.
    pub fn with_physical(mut self) -> Self {
        let physical: Vec<PathBuf> = self.dirs.iter().map(|d| physical_path(d)).collect();
        self.dirs.extend(physical);
        self.dirs.sort();
        self.dirs.dedup();
        self
    }

    /// Lexical refusal, no I/O: a relative path, or one that is, contains or lies inside a
    /// legacy directory.
    pub fn refuse(&self, path: &Path) -> Result<()> {
        let Some(path) = lexical(path) else {
            return Err(Code::OutOfScope.err("v2 paths must be absolute"));
        };
        if self
            .dirs
            .iter()
            .any(|d| path.starts_with(d) || d.starts_with(&path))
        {
            return Err(legacy_refused());
        }
        Ok(())
    }
}

/// Whether `home` is the home directory of the account this process runs as, and nobody said
/// otherwise. What belongs to the machine and not to HOME (the login keychain, programs every
/// account shares) is out of reach for a test, a redirected HOME or another user's home.
pub(crate) fn login_home(home: &Path) -> bool {
    !cfg!(test)
        && std::env::var_os("CONTINUO_TEST").is_none()
        && std::env::var_os("HOME").as_deref() == Some(home.as_os_str())
        && account_home().as_deref() == Some(home)
}

/// `path` with every symbolic link in its deepest existing prefix resolved (macOS `/var` →
/// `/private/var`, an automounted home); the part that does not exist yet is kept as written.
/// Relative paths are returned unchanged. Read-only I/O.
pub fn physical_path(path: &Path) -> PathBuf {
    if !path.is_absolute() {
        return path.to_path_buf();
    }
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while fs::symlink_metadata(&existing).is_err() {
        let Some(name) = existing.file_name().map(|n| n.to_os_string()) else {
            return path.to_path_buf();
        };
        missing.push(name);
        if !existing.pop() {
            return path.to_path_buf();
        }
    }
    let mut out = fs::canonicalize(&existing).unwrap_or(existing);
    for part in missing.into_iter().rev() {
        out.push(part);
    }
    out
}

fn legacy_refused() -> crate::Error {
    Code::LegacyPathRefused
        .err("v2 never opens or writes the 0.7 data directory; choose another location")
}

/// Physical identity of a directory.
#[cfg(unix)]
pub(crate) fn identity(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
pub(crate) fn identity(_: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(unix)]
fn owned_by_root(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.uid() == 0
}

#[cfg(not(unix))]
fn owned_by_root(_: &fs::Metadata) -> bool {
    false
}

/// `node` is a symbolic link nobody approved: not one at or above `home`, and not the system's.
fn unapproved(home: &Path, node: &Path, meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink() && !home.starts_with(node) && !owned_by_root(meta)
}

/// The first unapproved symbolic link on the way to `path`, or `path` itself: what is behind it
/// is not looked at ([`PathGuard::verify`]).
pub fn link_on_the_way(home: &Path, path: &Path) -> Option<PathBuf> {
    let mut nodes: Vec<&Path> = path.ancestors().collect();
    nodes.reverse();
    let link =
        |node: &&Path| fs::symlink_metadata(node).is_ok_and(|meta| unapproved(home, node, &meta));
    nodes.into_iter().find(link).map(Path::to_path_buf)
}

/// Why nothing is read or written at `path` as it is on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InTheWay {
    /// It, or a directory on the way, is a link.
    Link,
    /// The file has a second name.
    HardLink,
}

impl InTheWay {
    /// For `details.why`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::HardLink => "hard_link",
        }
    }

    /// Which place it is, and what the person can do about it.
    pub fn at(home: &Path, path: &Path) -> Option<(Self, String)> {
        if let Some(link) = link_on_the_way(home, path) {
            let to = fs::read_link(&link).ok();
            let words = a_link(&link.display(), to.as_deref());
            return Some((Self::Link, words));
        }
        let meta = fs::symlink_metadata(path).ok()?;
        (meta.is_file() && names_of(&meta) > 1)
            .then(|| (Self::HardLink, a_second_name(&path.display())))
    }

    /// The error for it, with what [`Self::at`] says; `e` when nothing is known.
    pub(crate) fn told(home: &Path, path: &Path, mut e: crate::Error) -> crate::Error {
        let Some((why, words)) = Self::at(home, path) else {
            return e;
        };
        e.message = words;
        e.details(json!({ "path": path, "why": why.code() }))
    }
}

fn a_link(shown: &impl std::fmt::Display, to: Option<&Path>) -> String {
    let to = to.map(|to| format!("，指到 {}", to.display()));
    format!(
        "{shown} 是一个链接{}。Continuo 不顺着链接读写：把它换成真的文件或文件夹，再试一次",
        to.unwrap_or_default()
    )
}

pub(crate) fn not_a_file(shown: &impl std::fmt::Display) -> String {
    format!("{shown} 不是一个文件。把它移走，再试一次")
}

/// For a place where a file has to be and `node` is something else.
pub(crate) fn no_file(path: &Path, node: &NodeState) -> crate::Error {
    let shown = path.display();
    match node {
        NodeState::Symlink { target } => Code::Blocked
            .err(a_link(&shown, Some(target)))
            .details(json!({ "path": path, "why": InTheWay::Link.code() })),
        _ => Code::Blocked
            .err(not_a_file(&shown))
            .details(json!({ "path": path })),
    }
}

/// What a file with a second name is told by, wherever one is in the way.
pub(crate) fn a_second_name(path: &impl std::fmt::Display) -> String {
    format!("{path} 在别处还有一个硬链接，只改这里，那边会停在旧内容，所以 Continuo 不改。把它另存一份，再放回原处，就能继续")
}

#[cfg(unix)]
pub(crate) fn names_of(meta: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(meta)
}

#[cfg(not(unix))]
pub(crate) fn names_of(_: &fs::Metadata) -> u64 {
    1
}

/// The one gate for every v2 local path: configuration, state, staging, worktree and
/// caller-supplied repository paths. `refuse` is lexical; `verify` and `create_dir_all` do I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathGuard {
    home: PathBuf,
    legacy: LegacyDirs,
}

impl PathGuard {
    /// No I/O. `home` must be absolute and normalized.
    pub fn new(home: PathBuf, legacy: LegacyDirs) -> Result<Self> {
        if lexical(&home).as_deref() != Some(home.as_path())
            || home.components().any(|c| c == Component::ParentDir)
        {
            return Err(Code::OutOfScope.err("home must be an absolute normalized path"));
        }
        Ok(Self { home, legacy })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn legacy(&self) -> &LegacyDirs {
        &self.legacy
    }

    /// Whether a place met by following somebody's links may be looked at: not a 0.7 directory,
    /// nor anything in one. The places have to be spelled without links.
    pub(crate) fn outside_legacy(&self) -> impl Fn(&Path) -> bool + '_ {
        let ids: Vec<_> = (self.legacy.dirs().iter())
            .filter_map(|dir| Some(identity(&fs::metadata(dir).ok()?)))
            .collect();
        move |path| {
            let legacy = |meta: fs::Metadata| ids.contains(&identity(&meta));
            !self.legacy.dirs().iter().any(|dir| path.starts_with(dir))
                && !fs::symlink_metadata(path).is_ok_and(legacy)
        }
    }

    /// Lexical check only, no I/O.
    pub fn refuse(&self, path: &Path) -> Result<()> {
        self.legacy.refuse(path)
    }

    /// Physical check of an existing or planned path, read-only:
    /// * lexical refusal first;
    /// * an existing component that is a symbolic link is allowed only at or above the home
    ///   directory or when owned by root (system links such as macOS `/var` and `/tmp`); any
    ///   other link is refused (`out_of_scope`) until a later package can approve one;
    /// * no existing component may be a 0.7 directory by identity, and the physical path must
    ///   neither lie inside nor contain one (`legacy_path_refused`).
    pub fn verify(&self, path: &Path) -> Result<()> {
        self.refuse(path)?;
        self.physical(path, false)
    }

    /// `verify` for a native node the writer replaces, e.g. `~/.claude.json`:
    /// * the node itself must neither be, lie inside nor contain a 0.7 directory;
    /// * its parent chain is checked like `verify`, except that the parent may hold a 0.7
    ///   directory as a sibling (the home directory holds both `.claude.json` and `.continuo`);
    /// * the last component may itself be a symbolic link: it is replaced, never followed.
    pub fn verify_node(&self, path: &Path) -> Result<()> {
        self.refuse(path)?;
        let path =
            lexical(path).ok_or_else(|| Code::OutOfScope.err("v2 paths must be absolute"))?;
        let (Some(parent), Some(leaf)) = (path.parent(), path.file_name()) else {
            return Err(Code::OutOfScope.err("a native node needs a parent directory"));
        };
        self.physical(parent, true)?;
        let legacy = self.existing_legacy()?;
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {}
            Ok(meta) => {
                if legacy.iter().any(|(_, id)| *id == identity(&meta)) {
                    return Err(legacy_refused());
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        if !legacy.is_empty() && parent.exists() {
            let physical = fs::canonicalize(parent)?.join(leaf);
            if legacy
                .iter()
                .any(|(real, _)| physical.starts_with(real) || real.starts_with(&physical))
            {
                return Err(legacy_refused());
            }
        }
        Ok(())
    }

    fn existing_legacy(&self) -> Result<Vec<(PathBuf, (u64, u64))>> {
        let mut legacy = Vec::new();
        for dir in self.legacy.dirs() {
            if let Ok(meta) = fs::metadata(dir) {
                legacy.push((fs::canonicalize(dir)?, identity(&meta)));
            }
        }
        Ok(legacy)
    }

    /// Link and identity checks along `path`; `siblings` allows `path` to contain a 0.7
    /// directory (it must still not be one or lie inside one).
    fn physical(&self, path: &Path, siblings: bool) -> Result<()> {
        let path =
            lexical(path).ok_or_else(|| Code::OutOfScope.err("v2 paths must be absolute"))?;
        let legacy = self.existing_legacy()?;
        let mut existing = PathBuf::new();
        let mut missing = PathBuf::new();
        let mut prefix = PathBuf::new();
        for c in path.components() {
            prefix.push(c);
            if !missing.as_os_str().is_empty() {
                missing.push(c);
                continue;
            }
            let meta = match fs::symlink_metadata(&prefix) {
                Ok(meta) => meta,
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    missing.push(c);
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            if unapproved(&self.home, &prefix, &meta) {
                let short = |path: &Path| match path.strip_prefix(&self.home) {
                    Ok(rest) => format!("~/{}", rest.display()),
                    Err(_) => path.display().to_string(),
                };
                let shown = short(&prefix);
                let to = fs::read_link(&prefix).ok().map(|to| short(&to));
                return Err(Code::OutOfScope.err(a_link(&shown, to.as_deref().map(Path::new))).details(
                    json!({ "path": shown, "reason": "它是一个链接，不顺着它读写", "why": "link" }),
                ));
            }
            if let Ok(target) = fs::metadata(&prefix) {
                if legacy.iter().any(|(_, id)| *id == identity(&target)) {
                    return Err(legacy_refused());
                }
            }
            existing = prefix.clone();
        }
        if !legacy.is_empty() && !existing.as_os_str().is_empty() {
            let physical = fs::canonicalize(&existing)?.join(&missing);
            if legacy.iter().any(|(real, _)| {
                physical.starts_with(real) || (!siblings && real.starts_with(&physical))
            }) {
                return Err(legacy_refused());
            }
        }
        Ok(())
    }

    /// `verify`, then create each missing directory with mode 0700, one level at a time,
    /// refusing a component that turns out to be a link or not a directory.
    pub fn create_dir_all(&self, path: &Path) -> Result<()> {
        self.verify(path)?;
        let path =
            lexical(path).ok_or_else(|| Code::OutOfScope.err("v2 paths must be absolute"))?;
        let mut prefix = PathBuf::new();
        for c in path.components() {
            prefix.push(c);
            match fs::symlink_metadata(&prefix) {
                // Links that exist were accepted by `verify` (at or above home, or system).
                Ok(meta) if meta.is_dir() || meta.file_type().is_symlink() => continue,
                Ok(_) => return Err(Code::OutOfScope.err("路径上有一级不是目录")),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&prefix) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            let meta = fs::symlink_metadata(&prefix)?;
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(Code::OutOfScope.err("a new directory was replaced while creating it"));
            }
        }
        Ok(())
    }
}

/// The home directory of the account this process runs as, whatever HOME says.
#[cfg(unix)]
pub(crate) fn account_home() -> Option<PathBuf> {
    use std::{
        ffi::{CStr, OsStr},
        os::unix::ffi::OsStrExt,
    };
    let mut buffer = vec![0; 16384];
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // SAFETY: getpwuid_r stores the returned strings in our live buffer.
    let home = unsafe {
        if libc::getpwuid_r(
            libc::geteuid(),
            pwd.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        ) != 0
            || found.is_null()
            || (*found).pw_dir.is_null()
        {
            return None;
        }
        PathBuf::from(OsStr::from_bytes(
            CStr::from_ptr((*found).pw_dir).to_bytes(),
        ))
    };
    home.is_absolute().then_some(home)
}

#[cfg(not(unix))]
pub(crate) fn account_home() -> Option<PathBuf> {
    None
}

/// A private state file as text, `None` when there is none. Never through a link.
pub(crate) fn read_private(
    guard: &PathGuard,
    path: &Path,
    limit: &Limit,
) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err(Code::OutOfScope.err("a local state file is not a regular file")),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    guard.verify_node(path)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut bytes = Vec::new();
    options
        .open(path)?
        .take(limit.most + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit.most {
        let size = fs::symlink_metadata(path)?.len();
        return Err(limit.unreadable(path, size));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Code::InvalidFormat.err("a local state file is not UTF-8 text"))
}

/// Letters or digits at the end of the name of a temporary file.
const RANDOM: usize = 6;

/// Take away the files in `dir` that a killed [`write_private`] with this `unfinished` left.
/// Only under its lock. What does not go stays for the next time.
pub(crate) fn sweep(dir: &Path, unfinished: &str) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = (name.to_str().and_then(|n| n.strip_prefix(unfinished)))
            .is_some_and(|n| n.len() == RANDOM && n.bytes().all(|b| b.is_ascii_alphanumeric()));
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Write `text` to `path` as a private file (0600) in a private directory (0700): same-directory
/// temporary file, fsync, rename, directory fsync. Only under a lock; `unfinished` begins the
/// name of the temporary file, another one for every lock, so that who holds it can [`sweep`].
pub(crate) fn write_private(
    guard: &PathGuard,
    path: &Path,
    text: &str,
    unfinished: &str,
    limit: &Limit,
) -> Result<()> {
    limit.room(path, text.len())?;
    let dir = path
        .parent()
        .ok_or_else(|| Code::Internal.err("a state file needs a directory"))?;
    guard.create_dir_all(dir)?;
    guard.verify_node(path)?;
    write_file(path, text.as_bytes(), unfinished)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// The file alone, as [`write_private`] writes it: its directory, which exists and was verified,
/// is still to be synced.
pub(crate) fn write_file(path: &Path, bytes: &[u8], unfinished: &str) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Code::Internal.err("a state file needs a directory"))?;
    let mut file = tempfile::Builder::new()
        .prefix(unfinished)
        .rand_bytes(RANDOM)
        .tempfile_in(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .map_err(|e| crate::Error::from(e.error))?;
    Ok(())
}

/// One exclusively locked file. Released on drop, before the place in line is given up, so the
/// next in line finds the file free.
#[derive(Debug)]
pub(super) struct Held {
    file: fs::File,
    _place: Place,
}

impl Held {
    /// Verifies the configuration root through `guard`, creates `state/` (0700) when missing,
    /// repairs its mode only when it differs, opens the lock file (created 0600) without
    /// following a link or waiting for a reader, and waits at most `wait` for another holder.
    /// Callers of this process are served in order; a thread that already holds the file is
    /// refused at once.
    pub(super) fn take(
        guard: &PathGuard,
        paths: &LocalPaths,
        path: &Path,
        wait: Duration,
        busy: impl FnOnce() -> crate::Error,
    ) -> Result<Self> {
        let state = paths.state();
        guard.create_dir_all(&state)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::symlink_metadata(&state)?;
            if meta.permissions().mode() & 0o7777 != 0o700 {
                fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
            }
        }
        let mut options = fs::OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Opening a pipe would wait for whoever reads it.
            let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
            options.mode(0o600).custom_flags(flags);
        }
        let file = options.open(path).map_err(|e| {
            if is_loop(&e) {
                Code::OutOfScope.err("the lock file is a symbolic link")
            } else {
                crate::Error::from(e)
            }
        })?;
        if !file.metadata()?.is_file() {
            return Err(Code::OutOfScope.err("the lock file is not a regular file"));
        }
        let place = lock_line::take(path, wait, cancel::cancelled, || {
            file.try_lock_exclusive().is_ok()
        })
        .map_err(|refused| match refused {
            Refused::Busy => busy(),
            Refused::Cancelled => {
                Code::Cancelled.err("the call was cancelled before anything was committed")
            }
        })?;
        Ok(Self {
            file,
            _place: place,
        })
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

/// One operation at a time talks to the remote: a sync round for its whole length, network
/// included, and every operation that publishes, rewrites unpublished history or changes the
/// remote. It protects no local state, so everything else goes on beside it. Always taken
/// before `TxLock`, never while holding it.
#[derive(Debug)]
pub struct RoundLock {
    _held: Held,
    guard: PathGuard,
}

impl RoundLock {
    /// Waits at most `wait` for another holder: `syncing` when it runs out, `cancelled` as soon
    /// as the current call is.
    pub fn acquire_within(guard: &PathGuard, paths: &LocalPaths, wait: Duration) -> Result<Self> {
        let held = Held::take(guard, paths, &paths.round_file(), wait, || {
            Code::Syncing.err("正在同步，另一轮取回或推送还没结束，请稍后再试")
        })?;
        Ok(Self {
            _held: held,
            guard: guard.clone(),
        })
    }

    pub fn guard(&self) -> &PathGuard {
        &self.guard
    }

    /// The locked file, for the one kind of process that may keep it open: a transfer with the
    /// remote. Should this process be killed, the round is not over before that transfer is.
    /// Otherwise the lock ends here as always, by the explicit unlock once the process was
    /// reaped, whoever still has the file open.
    pub(crate) fn file(&self) -> &fs::File {
        &self._held.file
    }
}

/// Held for the duration of one mutating operation. The writer and Git publishing take
/// `&TxLock` to prove the caller holds it and must refuse a lock taken for other `LocalPaths`;
/// the service acquires it once per call and never re-acquires it while held. Released on drop.
#[derive(Debug)]
pub struct TxLock {
    _held: Held,
    guard: PathGuard,
    paths: LocalPaths,
    /// Released after the transaction lock, by an operation that needed both.
    round: Option<Arc<RoundLock>>,
    /// The writer asks whether each landing may be written (`effective::standing`).
    asks_standing: bool,
    by_hand: AtomicBool,
}

/// While it lives, what is written under the lock is what the person confirmed for the landing
/// itself.
pub(in crate::v2) struct ByHand<'a>(&'a AtomicBool);

impl Drop for ByHand<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl TxLock {
    /// Takes the lock without waiting.
    pub fn acquire(guard: &PathGuard, paths: &LocalPaths) -> Result<Self> {
        Self::acquire_within(guard, paths, Duration::ZERO)
    }

    /// [`acquire`](Self::acquire), waiting at most `wait` for another holder: `busy` when it
    /// runs out, `cancelled` as soon as the current call is.
    pub fn acquire_within(guard: &PathGuard, paths: &LocalPaths, wait: Duration) -> Result<Self> {
        let held = Held::take(guard, paths, &paths.lock_file(), wait, || {
            Code::Busy.err("这台电脑上另一个 Continuo 操作还没做完，请稍后再试")
        })?;
        Ok(Self {
            _held: held,
            guard: guard.clone(),
            paths: paths.clone(),
            round: None,
            asks_standing: false,
            by_hand: AtomicBool::new(false),
        })
    }

    /// Keep `round` until this lock is released.
    pub fn with_round(mut self, round: impl Into<Arc<RoundLock>>) -> Self {
        self.round = Some(round.into());
        self
    }

    /// The lock of the service: no landing is written that the person did not start here.
    pub(in crate::v2) fn asking_standing(mut self) -> Self {
        self.asks_standing = true;
        self
    }

    pub(in crate::v2) fn asks_standing(&self) -> bool {
        self.asks_standing && !self.by_hand.load(Ordering::Relaxed)
    }

    /// Only `local.apply`, a takeover and its revert, around the write the person confirmed or
    /// the one that takes it back.
    pub(in crate::v2) fn by_hand(&self) -> ByHand<'_> {
        self.by_hand.store(true, Ordering::Relaxed);
        ByHand(&self.by_hand)
    }

    pub(crate) fn round(&self) -> Option<&RoundLock> {
        self.round.as_deref()
    }

    /// The guard the lock was taken under; packages use it for 0.7 refusal.
    pub fn guard(&self) -> &PathGuard {
        &self.guard
    }

    /// Local root the lock protects. A writer or staging repository built from other paths
    /// must refuse the lock (`internal_error`).
    pub fn paths(&self) -> &LocalPaths {
        &self.paths
    }
}

#[cfg(unix)]
fn is_loop(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::ELOOP)
}

#[cfg(not(unix))]
fn is_loop(_: &std::io::Error) -> bool {
    false
}

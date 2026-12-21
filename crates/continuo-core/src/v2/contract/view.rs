//! Restricted read view handed to adapters (core-model 6.3: "the core reads for the plugin, only
//! inside declared paths"). Read-only by construction: the trait has no write methods.
//!
//! A `PathScope` separates the trusted root (a directory) from the root-relative files and
//! subtrees that may be read. `ScopedView` opens every root once when it is built and then
//! resolves each request component by component from that directory handle, never following a
//! link implicitly: a symlink is followed only when its target is again allowed by some scope,
//! so crossing into another root needs a scope the person chose for it. Files that look like
//! they contain a credential are refused (`blocked`), and files with declared field rules wait
//! for host-side field filtering. `MemoryView` is the in-memory equivalent for pure adapter tests.
use super::{error::Code, plan::StructFormat, redact};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    File,
    Dir,
    Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stat {
    pub kind: NodeKind,
    /// File length in bytes (0 for directories and links).
    pub len: u64,
    /// Permission bits (`mode & 0o7777`); 0 for links.
    pub mode: u32,
    pub executable: bool,
    /// Link target as stored, for symlinks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PathBuf>,
}

pub trait ReadOnlyView {
    /// File bytes. A final symlink is followed only into an allowed location. `Ok(None)` when
    /// missing.
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>>;
    /// Node metadata without following a final symlink. `Ok(None)` when missing.
    fn stat(&self, path: &Path) -> Result<Option<Stat>>;
    /// Sorted entry names of a directory, excluded names left out. `Ok(vec![])` when missing.
    fn list(&self, dir: &Path) -> Result<Vec<String>>;
}

/// Where something may be read (or, for write scopes, written): one trusted root directory plus
/// root-relative entries. Entries are `/`-separated without `.` or `..`. `exclude` wins over
/// `files` and `trees`. An empty tree (`""`) is the whole root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathScope {
    /// Absolute, without `..`.
    pub root: PathBuf,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub trees: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

fn valid_entry(entry: &str, allow_empty: bool) -> bool {
    (allow_empty && entry.is_empty())
        || (!entry.is_empty()
            && entry
                .split('/')
                .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains('\0')))
}

fn under(rel: &str, entry: &str) -> bool {
    entry.is_empty()
        || rel == entry
        || rel
            .strip_prefix(entry)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl PathScope {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            ..Self::default()
        }
    }

    pub fn file(mut self, rel: impl Into<String>) -> Self {
        self.files.push(rel.into());
        self
    }

    pub fn tree(mut self, rel: impl Into<String>) -> Self {
        self.trees.push(rel.into());
        self
    }

    pub fn exclude(mut self, rel: impl Into<String>) -> Self {
        self.exclude.push(rel.into());
        self
    }

    /// Shape check without touching the file system.
    pub fn validate(&self) -> Result<()> {
        normal(&self.root)?;
        let ok = self.files.iter().all(|f| valid_entry(f, false))
            && self.trees.iter().all(|t| valid_entry(t, true))
            && self.exclude.iter().all(|e| valid_entry(e, false));
        if ok {
            Ok(())
        } else {
            Err(Code::InvalidParams.err("scope entries must be relative paths without . or .."))
        }
    }

    /// `/`-joined root-relative form of an absolute path, `None` outside the root or not UTF-8.
    pub fn relative(&self, path: &Path) -> Option<String> {
        let path = normal(path).ok()?;
        let rest = path.strip_prefix(&self.root).ok()?;
        let parts: Option<Vec<&str>> = rest.components().map(|c| c.as_os_str().to_str()).collect();
        Some(parts?.join("/"))
    }

    fn allows_rel(&self, rel: &str) -> bool {
        (self.files.iter().any(|f| f == rel) || self.trees.iter().any(|t| under(rel, t)))
            && !self.exclude.iter().any(|e| under(rel, e))
    }

    /// The path may be read (or written, for a write scope).
    pub fn allows(&self, path: &Path) -> bool {
        self.relative(path).is_some_and(|rel| self.allows_rel(&rel))
    }

    /// The path is allowed, or is the root or a directory on the way to an allowed entry;
    /// such directories may be `stat`ed, not listed.
    pub fn reaches(&self, path: &Path) -> bool {
        let Some(rel) = self.relative(path) else {
            return false;
        };
        if self.allows_rel(&rel) {
            return true;
        }
        if self.exclude.iter().any(|e| under(&rel, e)) {
            return false;
        }
        rel.is_empty()
            || self
                .files
                .iter()
                .chain(&self.trees)
                .any(|e| e.strip_prefix(&rel).is_some_and(|r| r.starts_with('/')))
    }
}

/// True when some scope allows `path`.
pub fn allowed(scopes: &[PathScope], path: &Path) -> bool {
    scopes.iter().any(|s| s.allows(path))
}

/// Lexical normalization; refuses relative paths and any `..`.
fn normal(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(Code::OutOfScope.err("view paths must be absolute"));
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                return Err(Code::OutOfScope.err("view paths must not contain .."))
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Ok(out)
}

/// Lexical resolution of a link target relative to the directory holding the link.
fn link_target(dir: &Path, target: &Path) -> PathBuf {
    let mut out = if target.is_absolute() {
        PathBuf::new()
    } else {
        dir.to_path_buf()
    };
    for c in target.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn out_of_scope() -> crate::Error {
    Code::OutOfScope.err("path is outside the declared scope")
}

fn screen(bytes: &[u8]) -> Result<()> {
    match redact::suspect(bytes) {
        Some(s) => Err(Code::Blocked
            .err("the file looks like it contains a credential; it is not read")
            .details(json!({"rule": s.rule}))),
        None => Ok(()),
    }
}

/// Structured native file whose fields the host filters before an adapter sees them: only
/// `portable` pointers pass, `secret` pointers become `SecretHandle`s, everything else stays in
/// the native file. Declared by the adapter in `InstanceScope::fields`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldRule {
    /// Absolute path inside a read scope.
    pub path: PathBuf,
    pub format: StructFormat,
    /// JSON pointers the manifest declares portable.
    pub portable: Vec<String>,
    /// JSON pointers holding credentials.
    #[serde(default)]
    pub secret: Vec<String>,
}

#[cfg(unix)]
pub use unix::ScopedView;

#[cfg(not(unix))]
pub use other::ScopedView;

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        ffi::{CStr, CString, OsStr, OsString},
        fs::{self, File},
        io::{self, Read},
        mem::MaybeUninit,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{ffi::OsStrExt, fs::MetadataExt},
        },
    };

    fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(rc)
        }
    }

    fn cname(s: &OsStr) -> Result<CString> {
        CString::new(s.as_bytes()).map_err(|_| out_of_scope())
    }

    /// `openat` relative to a live directory handle with one component; never follows a link.
    fn open_at(dir: &File, leaf: &CStr, flags: libc::c_int) -> io::Result<File> {
        let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        // SAFETY: the descriptor and the string outlive the call.
        let fd = check(unsafe { libc::openat(dir.as_raw_fd(), leaf.as_ptr(), flags) })?;
        // SAFETY: openat returned a new descriptor we own.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    fn lstat_at(dir: &File, leaf: &CStr) -> io::Result<Option<libc::stat>> {
        let mut buf = MaybeUninit::uninit();
        // SAFETY: fstatat initializes buf on success and does not follow a final link.
        let rc = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                leaf.as_ptr(),
                buf.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        match check(rc) {
            // SAFETY: fstatat succeeded.
            Ok(_) => Ok(Some(unsafe { buf.assume_init() })),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn readlink_at(dir: &File, leaf: &CStr) -> io::Result<PathBuf> {
        let mut bytes = vec![0u8; libc::PATH_MAX as usize + 1];
        // SAFETY: the buffer is writable for its full length; readlinkat appends no NUL.
        let len = unsafe {
            libc::readlinkat(
                dir.as_raw_fd(),
                leaf.as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
            )
        };
        if len < 0 {
            return Err(io::Error::last_os_error());
        }
        let len = len as usize;
        if len == bytes.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "link too long"));
        }
        Ok(PathBuf::from(OsStr::from_bytes(&bytes[..len])))
    }

    /// Entry names of an open directory, read through its handle.
    fn names_of(dir: &File) -> io::Result<Vec<OsString>> {
        // SAFETY: dup returns a new descriptor that fdopendir takes ownership of.
        let fd = check(unsafe { libc::dup(dir.as_raw_fd()) })?;
        // SAFETY: fd is a valid directory descriptor.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: fdopendir failed, so fd is still ours to close.
            unsafe { libc::close(fd) };
            return Err(e);
        }
        let mut names = Vec::new();
        loop {
            // SAFETY: stream is a live DIR*; readdir returns null at the end.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: d_name is a NUL-terminated array inside the live entry.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let name = OsStr::from_bytes(name.to_bytes());
            if name != "." && name != ".." {
                names.push(name.to_os_string());
            }
        }
        // SAFETY: closes the stream and its descriptor exactly once.
        unsafe { libc::closedir(stream) };
        Ok(names)
    }

    fn is_link(st: &libc::stat) -> bool {
        st.st_mode & libc::S_IFMT == libc::S_IFLNK
    }

    fn stat_of(st: &libc::stat, link: Option<PathBuf>) -> Result<Stat> {
        let kind = match st.st_mode & libc::S_IFMT {
            libc::S_IFREG => NodeKind::File,
            libc::S_IFDIR => NodeKind::Dir,
            libc::S_IFLNK => NodeKind::Symlink,
            _ => return Err(Code::InvalidParams.err("special files are not supported")),
        };
        let mode = if kind == NodeKind::Symlink {
            0
        } else {
            (st.st_mode as u32) & 0o7777
        };
        Ok(Stat {
            kind,
            len: if kind == NodeKind::File {
                st.st_size as u64
            } else {
                0
            },
            mode,
            executable: kind == NodeKind::File && mode & 0o111 != 0,
            link,
        })
    }

    struct Root {
        scope: PathScope,
        /// Canonical location of the root when the view was built; link targets resolve here.
        real: PathBuf,
        dir: Option<File>,
    }

    enum Node {
        /// The root directory of scope `index`.
        Root(usize),
        /// `leaf` inside the open directory `dir`, whose physical path is `real`.
        Entry {
            dir: File,
            leaf: CString,
            real: PathBuf,
        },
    }

    /// Reads only inside its scopes, from root directory handles fixed at construction.
    pub struct ScopedView {
        roots: Vec<Root>,
        fields: Vec<FieldRule>,
        /// Physical location of each field rule's file (through the root it lies under), so a
        /// rule applies however the file is reached.
        fields_real: Vec<PathBuf>,
        limit: u64,
    }

    impl ScopedView {
        pub const DEFAULT_LIMIT: u64 = 8 * 1024 * 1024;
        pub const MAX_ENTRIES: usize = 10_000;
        pub const MAX_LINKS: usize = 8;

        /// Validates the scopes and opens each root directory once. A missing root reads as empty.
        pub fn new(scopes: &[PathScope]) -> Result<Self> {
            let mut roots = Vec::with_capacity(scopes.len());
            for scope in scopes {
                scope.validate()?;
                let mut scope = scope.clone();
                scope.root = normal(&scope.root)?;
                let (dir, real) = match File::open(&scope.root) {
                    Ok(dir) => {
                        if !dir.metadata()?.is_dir() {
                            return Err(Code::OutOfScope.err("a scope root is not a directory"));
                        }
                        let real = fs::canonicalize(&scope.root)?;
                        (Some(dir), real)
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (None, scope.root.clone()),
                    Err(e) => return Err(e.into()),
                };
                roots.push(Root { scope, real, dir });
            }
            Ok(Self {
                roots,
                fields: Vec::new(),
                fields_real: Vec::new(),
                limit: Self::DEFAULT_LIMIT,
            })
        }

        /// Files with field rules are only served after host-side field filtering.
        pub fn with_fields(mut self, rules: &[FieldRule]) -> Self {
            self.fields = rules.to_vec();
            self.fields_real = rules
                .iter()
                .filter_map(|rule| {
                    let path = normal(&rule.path).ok()?;
                    self.roots.iter().find_map(|root| {
                        let rest = path.strip_prefix(&root.scope.root).ok()?;
                        Some(root.real.join(rest))
                    })
                })
                .collect();
            self
        }

        pub fn with_limit(mut self, bytes: u64) -> Self {
            self.limit = bytes;
            self
        }

        pub fn scopes(&self) -> impl Iterator<Item = &PathScope> {
            self.roots.iter().map(|r| &r.scope)
        }

        /// Scope index and root-relative components for `path` under the given root form.
        fn locate(&self, path: &Path, stat: bool) -> Result<(usize, Vec<String>)> {
            for (i, root) in self.roots.iter().enumerate() {
                for base in [&root.scope.root, &root.real] {
                    let Ok(rest) = path.strip_prefix(base) else {
                        continue;
                    };
                    let parts: Option<Vec<String>> = rest
                        .components()
                        .map(|c| c.as_os_str().to_str().map(str::to_owned))
                        .collect();
                    let Some(parts) = parts else {
                        return Err(out_of_scope());
                    };
                    let probe = root.scope.root.join(parts.join("/"));
                    let ok = if stat {
                        root.scope.reaches(&probe)
                    } else {
                        root.scope.allows(&probe)
                    };
                    if ok {
                        return Ok((i, parts));
                    }
                }
            }
            Err(out_of_scope())
        }

        /// Walk to the parent of `path` through the root handle. Intermediate links are followed
        /// only into allowed locations (counted in `hops`).
        fn node(&self, path: &Path, stat: bool, hops: &mut usize) -> Result<Option<Node>> {
            let path = normal(path)?;
            let (index, parts) = self.locate(&path, stat)?;
            let root = &self.roots[index];
            let Some(handle) = &root.dir else {
                return Ok(None);
            };
            let Some((leaf, dirs)) = parts.split_last() else {
                return Ok(Some(Node::Root(index)));
            };
            let mut dir = handle.try_clone()?;
            let mut real = root.real.clone();
            for (k, part) in dirs.iter().enumerate() {
                let name = cname(OsStr::new(part))?;
                match open_at(&dir, &name, libc::O_RDONLY | libc::O_DIRECTORY) {
                    Ok(next) => {
                        dir = next;
                        real.push(part);
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                        match lstat_at(&dir, &name)? {
                            Some(st) if is_link(&st) => {
                                let target = readlink_at(&dir, &name)?;
                                let mut next = link_target(&real, &target);
                                for rest in &dirs[k + 1..] {
                                    next.push(rest);
                                }
                                next.push(leaf);
                                *hops += 1;
                                if *hops > Self::MAX_LINKS {
                                    return Err(Code::OutOfScope.err("too many symbolic links"));
                                }
                                return self.node(&next, stat, hops);
                            }
                            // A file in the middle of the path: nothing exists below it.
                            _ => return Ok(None),
                        }
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            real.push(leaf);
            Ok(Some(Node::Entry {
                dir,
                leaf: cname(OsStr::new(leaf))?,
                real,
            }))
        }

        fn follow(
            &self,
            dir: &File,
            leaf: &CStr,
            real: &Path,
            hops: &mut usize,
        ) -> Result<PathBuf> {
            let target = readlink_at(dir, leaf)?;
            *hops += 1;
            if *hops > Self::MAX_LINKS {
                return Err(Code::OutOfScope.err("too many symbolic links"));
            }
            Ok(link_target(
                real.parent().unwrap_or(Path::new("/")),
                &target,
            ))
        }

        /// A file with field rules is never served before B3's host-side filtering, whether it is
        /// asked for by its own path, reached through a link, or found at its physical place.
        fn filtered(&self, path: &Path) -> Result<()> {
            if self.fields.iter().any(|f| f.path == path)
                || self.fields_real.iter().any(|f| f == path)
            {
                return Err(crate::v2::contract::not_implemented(
                    "host field filtering of structured native files",
                    "B3",
                ));
            }
            Ok(())
        }
    }

    impl ReadOnlyView for ScopedView {
        fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
            self.filtered(&normal(path)?)?;
            let mut hops = 0;
            let mut path = path.to_path_buf();
            loop {
                self.filtered(&normal(&path)?)?;
                let Some(node) = self.node(&path, false, &mut hops)? else {
                    return Ok(None);
                };
                let Node::Entry { dir, leaf, real } = node else {
                    return Err(Code::InvalidParams.err("not a regular file"));
                };
                self.filtered(&real)?;
                match open_at(&dir, &leaf, libc::O_RDONLY | libc::O_NONBLOCK) {
                    Ok(file) => {
                        let meta = file.metadata()?;
                        if !meta.is_file() {
                            return Err(Code::InvalidParams.err("not a regular file"));
                        }
                        let mut bytes = Vec::new();
                        file.take(self.limit + 1).read_to_end(&mut bytes)?;
                        if bytes.len() as u64 > self.limit {
                            return Err(Code::TooLarge.err("file exceeds the read limit"));
                        }
                        screen(&bytes)?;
                        return Ok(Some(bytes));
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                        path = self.follow(&dir, &leaf, &real, &mut hops)?;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }

        fn stat(&self, path: &Path) -> Result<Option<Stat>> {
            let mut hops = 0;
            match self.node(path, true, &mut hops)? {
                None => Ok(None),
                Some(Node::Root(i)) => {
                    let dir = self.roots[i].dir.as_ref().expect("node checked the handle");
                    let meta = dir.metadata()?;
                    Ok(Some(Stat {
                        kind: NodeKind::Dir,
                        len: 0,
                        mode: meta.mode() & 0o7777,
                        executable: false,
                        link: None,
                    }))
                }
                Some(Node::Entry { dir, leaf, .. }) => {
                    let Some(st) = lstat_at(&dir, &leaf)? else {
                        return Ok(None);
                    };
                    let link = if is_link(&st) {
                        Some(readlink_at(&dir, &leaf)?)
                    } else {
                        None
                    };
                    stat_of(&st, link).map(Some)
                }
            }
        }

        fn list(&self, dir: &Path) -> Result<Vec<String>> {
            let mut hops = 0;
            let mut path = dir.to_path_buf();
            let (handle, at) = loop {
                match self.node(&path, false, &mut hops)? {
                    None => return Ok(vec![]),
                    Some(Node::Root(i)) => {
                        let root = &self.roots[i];
                        let handle = root.dir.as_ref().expect("node checked the handle");
                        break (handle.try_clone()?, root.real.clone());
                    }
                    Some(Node::Entry { dir, leaf, real }) => {
                        match open_at(&dir, &leaf, libc::O_RDONLY | libc::O_DIRECTORY) {
                            Ok(handle) => break (handle, real),
                            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
                            // O_NOFOLLOW | O_DIRECTORY on a link is ELOOP on Linux and
                            // ENOTDIR on macOS: tell a link from a file by lstat.
                            Err(e)
                                if matches!(
                                    e.raw_os_error(),
                                    Some(libc::ELOOP | libc::ENOTDIR)
                                ) =>
                            {
                                match lstat_at(&dir, &leaf)? {
                                    Some(st) if is_link(&st) => {
                                        path = self.follow(&dir, &leaf, &real, &mut hops)?;
                                    }
                                    None => return Ok(vec![]),
                                    Some(_) => {
                                        return Err(Code::InvalidParams.err("not a directory"))
                                    }
                                }
                            }
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
            };
            let mut names = Vec::new();
            for name in names_of(&handle)? {
                if names.len() >= Self::MAX_ENTRIES {
                    return Err(Code::TooLarge.err("directory has too many entries"));
                }
                let Ok(name) = name.into_string() else {
                    return Err(Code::InvalidParams.err("non-UTF-8 file name"));
                };
                if self.locate(&at.join(&name), true).is_ok() {
                    names.push(name);
                }
            }
            names.sort();
            Ok(names)
        }
    }
}

#[cfg(not(unix))]
mod other {
    use super::*;

    fn unsupported<T>() -> Result<T> {
        Err(Code::Blocked.err("restricted native reads require Unix"))
    }

    /// Restricted reads need directory handles; other platforms are blocked in M1.
    pub struct ScopedView {
        scopes: Vec<PathScope>,
    }

    impl ScopedView {
        pub const DEFAULT_LIMIT: u64 = 8 * 1024 * 1024;
        pub const MAX_ENTRIES: usize = 10_000;
        pub const MAX_LINKS: usize = 8;

        pub fn new(scopes: &[PathScope]) -> Result<Self> {
            for scope in scopes {
                scope.validate()?;
            }
            Ok(Self {
                scopes: scopes.to_vec(),
            })
        }

        pub fn with_fields(self, _: &[FieldRule]) -> Self {
            self
        }

        pub fn with_limit(self, _: u64) -> Self {
            self
        }

        pub fn scopes(&self) -> impl Iterator<Item = &PathScope> {
            self.scopes.iter()
        }
    }

    impl ReadOnlyView for ScopedView {
        fn read(&self, _: &Path) -> Result<Option<Vec<u8>>> {
            unsupported()
        }
        fn stat(&self, _: &Path) -> Result<Option<Stat>> {
            unsupported()
        }
        fn list(&self, _: &Path) -> Result<Vec<String>> {
            unsupported()
        }
    }
}

#[derive(Debug, Clone)]
enum MemNode {
    File(Vec<u8>, u32),
    Dir,
    Link(PathBuf),
}

/// In-memory view for adapter contract tests. Parent directories are implied. Unlike
/// `ScopedView` it has no scopes and follows links anywhere inside the map.
#[derive(Debug, Clone, Default)]
pub struct MemoryView {
    nodes: BTreeMap<PathBuf, MemNode>,
}

impl MemoryView {
    pub fn new() -> Self {
        Self::default()
    }

    /// Regular file, mode 0644.
    pub fn file(self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) -> Self {
        self.file_mode(path, bytes, 0o644)
    }

    /// Regular file, mode 0755.
    pub fn executable(self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) -> Self {
        self.file_mode(path, bytes, 0o755)
    }

    pub fn file_mode(
        mut self,
        path: impl Into<PathBuf>,
        bytes: impl Into<Vec<u8>>,
        mode: u32,
    ) -> Self {
        self.nodes
            .insert(path.into(), MemNode::File(bytes.into(), mode & 0o7777));
        self
    }

    pub fn dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.nodes.insert(path.into(), MemNode::Dir);
        self
    }

    pub fn symlink(mut self, path: impl Into<PathBuf>, target: impl Into<PathBuf>) -> Self {
        self.nodes.insert(path.into(), MemNode::Link(target.into()));
        self
    }

    fn implied_dir(&self, path: &Path) -> bool {
        self.nodes.keys().any(|k| k != path && k.starts_with(path))
    }

    fn follow(&self, path: &Path) -> Result<Option<(PathBuf, &MemNode)>> {
        let mut path = normal(path)?;
        for _ in 0..8 {
            match self.nodes.get(&path) {
                Some(MemNode::Link(target)) => {
                    path = link_target(path.parent().unwrap_or(Path::new("/")), target);
                }
                Some(node) => return Ok(Some((path, node))),
                None => return Ok(None),
            }
        }
        Err(Code::OutOfScope.err("symlink loop"))
    }
}

fn dir_stat() -> Stat {
    Stat {
        kind: NodeKind::Dir,
        len: 0,
        mode: 0o755,
        executable: false,
        link: None,
    }
}

impl ReadOnlyView for MemoryView {
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        match self.follow(path)? {
            Some((_, MemNode::File(bytes, _))) => {
                screen(bytes)?;
                Ok(Some(bytes.clone()))
            }
            Some(_) => Err(Code::InvalidParams.err("not a regular file")),
            None => Ok(None),
        }
    }

    fn stat(&self, path: &Path) -> Result<Option<Stat>> {
        let path = normal(path)?;
        Ok(match self.nodes.get(&path) {
            Some(MemNode::File(bytes, mode)) => Some(Stat {
                kind: NodeKind::File,
                len: bytes.len() as u64,
                mode: *mode,
                executable: mode & 0o111 != 0,
                link: None,
            }),
            Some(MemNode::Link(target)) => Some(Stat {
                kind: NodeKind::Symlink,
                len: 0,
                mode: 0,
                executable: false,
                link: Some(target.clone()),
            }),
            Some(MemNode::Dir) => Some(dir_stat()),
            None if self.implied_dir(&path) => Some(dir_stat()),
            None => None,
        })
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>> {
        let dir = match self.follow(dir)? {
            Some((p, MemNode::Dir)) => p,
            Some(_) => return Err(Code::InvalidParams.err("not a directory")),
            None => normal(dir)?,
        };
        let mut names: Vec<String> = self
            .nodes
            .keys()
            .filter_map(|k| k.strip_prefix(&dir).ok())
            .filter_map(|rest| rest.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
}

//! B3 · host-filtered `ReadOnlyView` (`HostView`).
//!
//! Enforces `PathScope` boundaries (root-pinned `openat(O_NOFOLLOW)` on Unix, identical to
//! `ScopedView`) while applying `FieldRule` field filtering and secret handle substitution
//! BEFORE any byte reaches an adapter. Files without a `FieldRule` are screened by
//! `redact::suspect` and refused (`blocked`) if they look like credentials.
use super::filter::{self, SecretLedger};
use crate::{
    v2::contract::{error::Code, redact, FieldRule, NodeKind, PathScope, ReadOnlyView, Stat},
    Result,
};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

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

// A single directory entry in `files` permits listing it and inspecting the immediate
// children's metadata. Reading those children or descending into them still requires an
// explicit file/tree grant. This keeps profile discovery out of automatic memory.
fn can_stat(scope: &PathScope, path: &Path) -> bool {
    if scope.reaches(path) {
        return true;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    scope
        .relative(parent)
        .is_some_and(|rel| scope.files.contains(&rel))
        && scope.allows(parent)
        && !scope
            .exclude
            .iter()
            .any(|ex| path.starts_with(scope.root.join(ex)))
}

fn screen_plain(bytes: &[u8]) -> Result<()> {
    match redact::suspect(bytes) {
        Some(s) => Err(Code::Blocked
            .err("文件中疑似有密钥，请移除明文密钥或跳过这个文件。")
            .details(serde_json::json!({"rule": s.rule}))),
        None => Ok(()),
    }
}

/// Host-managed read-only view that filters structured files by `FieldRule` and substitutes
/// secrets with opaque handles before the adapter reads a single byte.
pub struct HostView {
    backend: Backend,
    rules: Vec<FieldRule>,
    /// Canonical/physical paths corresponding to each rule (same index as `rules`).
    rules_real: Vec<Option<PathBuf>>,
    /// Only batch intake classifies portable paths and asks about uncertain values.
    import_home: Option<PathBuf>,
    state: Mutex<HostViewState>,
}

#[derive(Default)]
struct HostViewState {
    ledger: SecretLedger,
    /// Stripped non-portable keys per file path -> parent JSON pointer -> key names.
    stripped: BTreeMap<PathBuf, BTreeMap<String, Vec<String>>>,
}

enum Backend {
    #[cfg(unix)]
    Disk(unix_raw::RawScopedFs),
    Memory(MemBackend),
}

struct MemBackend {
    scopes: Vec<PathScope>,
    nodes: BTreeMap<PathBuf, MemNode>,
    limit: u64,
}

#[derive(Debug, Clone)]
pub enum MemNode {
    File(Vec<u8>, u32),
    Dir,
    Link(PathBuf),
}

impl HostView {
    pub const DEFAULT_LIMIT: u64 = 8 * 1024 * 1024;

    /// Open a root-pinned disk view over `scopes` with host-side `rules`.
    #[cfg(unix)]
    pub fn open(scopes: &[PathScope], rules: &[FieldRule]) -> Result<Self> {
        let view = Self::open_each(scopes, rules)?;
        match &view.backend {
            Backend::Disk(fs) => fs.all_open()?,
            Backend::Memory(_) => {}
        }
        Ok(view)
    }

    /// [`Self::open`] for several landings at once: a root that cannot be opened only refuses
    /// what is below it.
    #[cfg(unix)]
    pub fn open_each(scopes: &[PathScope], rules: &[FieldRule]) -> Result<Self> {
        let fs = unix_raw::RawScopedFs::new(scopes, Self::DEFAULT_LIMIT)?;
        let rules_real = rules
            .iter()
            .map(|r| {
                std::fs::canonicalize(&r.path)
                    .ok()
                    .or_else(|| fs.resolve_rule_real(&r.path))
            })
            .collect();
        Ok(Self {
            backend: Backend::Disk(fs),
            rules: rules.to_vec(),
            rules_real,
            import_home: None,
            state: Mutex::new(HostViewState::default()),
        })
    }

    #[cfg(not(unix))]
    pub fn open(_scopes: &[PathScope], _rules: &[FieldRule]) -> Result<Self> {
        Err(Code::Blocked.err("restricted native reads require Unix"))
    }

    #[cfg(not(unix))]
    pub fn open_each(scopes: &[PathScope], rules: &[FieldRule]) -> Result<Self> {
        Self::open(scopes, rules)
    }

    /// Build an in-memory `HostView` enforcing `scopes`, `rules`, field filtering and secret
    /// substitution without touching disk (for pure adapter tests).
    pub fn from_memory(
        scopes: &[PathScope],
        rules: &[FieldRule],
        nodes: BTreeMap<PathBuf, MemNode>,
    ) -> Result<Self> {
        let mut normalized_scopes = Vec::with_capacity(scopes.len());
        for s in scopes {
            s.validate()?;
            let mut s = s.clone();
            s.root = normal(&s.root)?;
            normalized_scopes.push(s);
        }
        let rules_real = rules.iter().map(|r| normal(&r.path).ok()).collect();
        Ok(Self {
            backend: Backend::Memory(MemBackend {
                scopes: normalized_scopes,
                nodes,
                limit: Self::DEFAULT_LIMIT,
            }),
            rules: rules.to_vec(),
            rules_real,
            import_home: None,
            state: Mutex::new(HostViewState::default()),
        })
    }

    /// Enable capturing unrecognized headers, env vars, URL query parameters, and args as
    /// `uncertain` secret handles (used by import discovery).
    pub fn with_uncertain(mut self, home: &Path) -> Self {
        self.import_home = Some(home.to_owned());
        self
    }

    pub(super) fn batch_intake(&self) -> bool {
        self.import_home.is_some()
    }

    /// Snapshot of all secret handles issued so far by this view.
    pub fn ledger(&self) -> SecretLedger {
        self.state.lock().unwrap().ledger.clone()
    }

    /// Snapshot of non-portable keys stripped per file and parent JSON pointer.
    pub fn stripped_keys(&self) -> BTreeMap<PathBuf, BTreeMap<String, Vec<String>>> {
        self.state.lock().unwrap().stripped.clone()
    }

    /// The adapter sees handles for ambiguous settings and no field at all
    /// for a screened variable list. Neither is the host's recorded value.
    pub(crate) fn needs_private_comparison(&self, path: &Path, locator: Option<&str>) -> bool {
        let state = self.state.lock().unwrap();
        state.ledger.records().iter().any(|r| r.uncertain)
            || locator
                .and_then(|at| state.stripped.get(path)?.get(at))
                .is_some_and(|keys| keys.iter().any(|k| filter::variable_field(k)))
    }

    pub(super) fn find_rule(&self, requested: &Path, real: &Path) -> Option<&FieldRule> {
        let req_norm = normal(requested).ok();
        for (i, rule) in self.rules.iter().enumerate() {
            if req_norm.as_deref() == Some(rule.path.as_path()) || rule.path == real {
                return Some(rule);
            }
            if self.rules_real[i].as_deref() == Some(real) {
                return Some(rule);
            }
        }
        None
    }

    fn apply_rule(&self, rule: &FieldRule, raw: &[u8]) -> Result<Vec<u8>> {
        let mut guard = self.state.lock().unwrap();
        let filtered = if let Some(home) = &self.import_home {
            filter::filter_structured_file_with_uncertain(rule, raw, &mut guard.ledger, home)?
        } else {
            filter::filter_structured_file(rule, raw, &mut guard.ledger)?
        };
        if !filtered.stripped_keys.is_empty() {
            guard
                .stripped
                .insert(rule.path.clone(), filtered.stripped_keys);
        }
        Ok(filtered.bytes)
    }

    pub(super) fn read_raw(&self, path: &Path) -> Result<Option<(PathBuf, Vec<u8>)>> {
        match &self.backend {
            #[cfg(unix)]
            Backend::Disk(fs) => fs.read_raw(path),
            Backend::Memory(mem) => mem.read_raw(path),
        }
    }
}

impl ReadOnlyView for HostView {
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        let Some((real, raw)) = self.read_raw(path)? else {
            return Ok(None);
        };

        if let Some(rule) = self.find_rule(path, &real) {
            return Ok(Some(self.apply_rule(rule, &raw)?));
        }

        if let Err(e) = screen_plain(&raw) {
            if self.batch_intake() {
                use crate::v2::contract::{sha256_hex, EntryKind, SourceRef};
                let kind = if path.ends_with("SKILL.md") {
                    EntryKind::Skill
                } else {
                    EntryKind::Note
                };
                let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
                self.state.lock().unwrap().ledger.withhold(
                    kind,
                    id,
                    SourceRef {
                        path: path.to_owned(),
                        locator: None,
                        link: None,
                        sha256: sha256_hex(&raw),
                    },
                    None,
                );
            }
            return Err(e);
        }
        Ok(Some(raw))
    }

    fn stat(&self, path: &Path) -> Result<Option<Stat>> {
        match &self.backend {
            #[cfg(unix)]
            Backend::Disk(fs) => fs.stat(path),
            Backend::Memory(mem) => mem.stat(path),
        }
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>> {
        match &self.backend {
            #[cfg(unix)]
            Backend::Disk(fs) => fs.list(dir),
            Backend::Memory(mem) => mem.list(dir),
        }
    }
}

impl MemBackend {
    fn allowed(&self, path: &Path, stat: bool) -> bool {
        self.scopes.iter().any(|s| {
            if stat {
                can_stat(s, path)
            } else {
                s.allows(path)
            }
        })
    }

    fn implied_dir(&self, path: &Path) -> bool {
        self.nodes.keys().any(|k| k != path && k.starts_with(path))
    }

    fn read_raw(&self, path: &Path) -> Result<Option<(PathBuf, Vec<u8>)>> {
        let mut cur = normal(path)?;
        for _ in 0..8 {
            if !self.allowed(&cur, false) {
                return Err(Code::OutOfScope.err("path is outside the declared scope"));
            }
            match self.nodes.get(&cur) {
                Some(MemNode::File(bytes, _)) => {
                    if bytes.len() as u64 > self.limit {
                        return Err(Code::TooLarge.err("file exceeds the read limit"));
                    }
                    return Ok(Some((cur, bytes.clone())));
                }
                Some(MemNode::Link(target)) => {
                    cur = link_target(cur.parent().unwrap_or(Path::new("/")), target);
                }
                Some(MemNode::Dir) => {
                    return Err(Code::InvalidParams.err("not a regular file"));
                }
                None => return Ok(None),
            }
        }
        Err(Code::OutOfScope.err("too many symbolic links"))
    }

    fn stat(&self, path: &Path) -> Result<Option<Stat>> {
        let p = normal(path)?;
        if !self.allowed(&p, true) {
            return Err(Code::OutOfScope.err("path is outside the declared scope"));
        }
        Ok(match self.nodes.get(&p) {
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
            Some(MemNode::Dir) => Some(Stat {
                kind: NodeKind::Dir,
                len: 0,
                mode: 0o755,
                executable: false,
                link: None,
            }),
            None if self.implied_dir(&p) => Some(Stat {
                kind: NodeKind::Dir,
                len: 0,
                mode: 0o755,
                executable: false,
                link: None,
            }),
            None => None,
        })
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>> {
        let mut cur = normal(dir)?;
        for _ in 0..8 {
            if !self.allowed(&cur, false) {
                return Err(Code::OutOfScope.err("path is outside the declared scope"));
            }
            match self.nodes.get(&cur) {
                Some(MemNode::Link(target)) => {
                    cur = link_target(cur.parent().unwrap_or(Path::new("/")), target);
                }
                Some(MemNode::File(_, _)) => {
                    return Err(Code::InvalidParams.err("not a directory"));
                }
                _ => break,
            }
        }
        let mut names: Vec<String> = self
            .nodes
            .keys()
            .filter_map(|k| k.strip_prefix(&cur).ok())
            .filter_map(|rest| rest.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .filter(|n| !n.is_empty() && self.allowed(&cur.join(n), true))
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
}

#[cfg(unix)]
mod unix_raw {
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

    const MAX_LINKS: usize = 8;
    const MAX_ENTRIES: usize = 10_000;

    fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(rc)
        }
    }

    fn cname(s: &OsStr) -> Result<CString> {
        CString::new(s.as_bytes())
            .map_err(|_| Code::OutOfScope.err("path is outside the declared scope"))
    }

    fn open_at(dir: &File, leaf: &CStr, flags: libc::c_int) -> io::Result<File> {
        let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW;
        let fd = check(unsafe { libc::openat(dir.as_raw_fd(), leaf.as_ptr(), flags) })?;
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    fn lstat_at(dir: &File, leaf: &CStr) -> io::Result<Option<libc::stat>> {
        let mut buf = MaybeUninit::uninit();
        let rc = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                leaf.as_ptr(),
                buf.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        match check(rc) {
            Ok(_) => Ok(Some(unsafe { buf.assume_init() })),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn readlink_at(dir: &File, leaf: &CStr) -> io::Result<PathBuf> {
        let mut bytes = vec![0u8; libc::PATH_MAX as usize + 1];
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

    fn names_of(dir: &File) -> io::Result<Vec<OsString>> {
        let fd = check(unsafe { libc::dup(dir.as_raw_fd()) })?;
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let e = io::Error::last_os_error();
            unsafe { libc::close(fd) };
            return Err(e);
        }
        let mut names = Vec::new();
        loop {
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let name = OsStr::from_bytes(name.to_bytes());
            if name != "." && name != ".." {
                names.push(name.to_os_string());
            }
        }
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
        real: PathBuf,
        /// `None` when nothing is there; the reason when it cannot be opened.
        dir: Result<Option<File>>,
    }

    fn open_root(path: &Path) -> Result<Option<(File, PathBuf)>> {
        match File::open(path) {
            Ok(dir) => {
                if !dir.metadata()?.is_dir() {
                    return Err(Code::OutOfScope.err("a scope root is not a directory"));
                }
                Ok(Some((dir, fs::canonicalize(path)?)))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    enum Node {
        Root(usize),
        Entry {
            dir: File,
            leaf: CString,
            real: PathBuf,
        },
    }

    pub(super) struct RawScopedFs {
        roots: Vec<Root>,
        limit: u64,
    }

    impl RawScopedFs {
        pub(super) fn new(scopes: &[PathScope], limit: u64) -> Result<Self> {
            let mut roots = Vec::with_capacity(scopes.len());
            for scope in scopes {
                scope.validate()?;
                let mut scope = scope.clone();
                scope.root = normal(&scope.root)?;
                let (dir, real) = match open_root(&scope.root) {
                    Ok(Some((dir, real))) => (Ok(Some(dir)), real),
                    Ok(None) => (Ok(None), scope.root.clone()),
                    Err(e) => (Err(e), scope.root.clone()),
                };
                roots.push(Root { scope, real, dir });
            }
            Ok(Self { roots, limit })
        }

        /// The first root that could not be opened, as an error.
        pub(super) fn all_open(&self) -> Result<()> {
            let closed = self.roots.iter().find_map(|r| r.dir.as_ref().err());
            closed.map_or(Ok(()), |e| Err(e.clone()))
        }

        /// The open directory of root `i`; `None` when nothing is there.
        fn dir(&self, i: usize) -> Result<Option<&File>> {
            match &self.roots[i].dir {
                Ok(dir) => Ok(dir.as_ref()),
                Err(e) => Err(e.clone()),
            }
        }

        pub(super) fn resolve_rule_real(&self, rule_path: &Path) -> Option<PathBuf> {
            let path = normal(rule_path).ok()?;
            self.roots.iter().find_map(|root| {
                let rest = path.strip_prefix(&root.scope.root).ok()?;
                Some(root.real.join(rest))
            })
        }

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
                        return Err(Code::OutOfScope.err("path is outside the declared scope"));
                    };
                    let probe = root.scope.root.join(parts.join("/"));
                    let ok = if stat {
                        can_stat(&root.scope, &probe)
                    } else {
                        root.scope.allows(&probe)
                    };
                    if ok {
                        return Ok((i, parts));
                    }
                }
            }
            Err(Code::OutOfScope.err("path is outside the declared scope"))
        }

        fn node(&self, path: &Path, stat: bool, hops: &mut usize) -> Result<Option<Node>> {
            let path = normal(path)?;
            let (index, parts) = self.locate(&path, stat)?;
            let root = &self.roots[index];
            let Some(handle) = self.dir(index)? else {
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
                                if *hops > MAX_LINKS {
                                    return Err(Code::OutOfScope.err("too many symbolic links"));
                                }
                                return self.node(&next, stat, hops);
                            }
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
            if *hops > MAX_LINKS {
                return Err(Code::OutOfScope.err("too many symbolic links"));
            }
            Ok(link_target(
                real.parent().unwrap_or(Path::new("/")),
                &target,
            ))
        }

        pub(super) fn read_raw(&self, path: &Path) -> Result<Option<(PathBuf, Vec<u8>)>> {
            let mut hops = 0;
            let mut path = path.to_path_buf();
            loop {
                let Some(node) = self.node(&path, false, &mut hops)? else {
                    return Ok(None);
                };
                let Node::Entry { dir, leaf, real } = node else {
                    return Err(Code::InvalidParams.err("not a regular file"));
                };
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
                        return Ok(Some((real, bytes)));
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                    Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                        path = self.follow(&dir, &leaf, &real, &mut hops)?;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }

        pub(super) fn stat(&self, path: &Path) -> Result<Option<Stat>> {
            let mut hops = 0;
            match self.node(path, true, &mut hops)? {
                None => Ok(None),
                Some(Node::Root(i)) => {
                    let dir = self.dir(i)?.expect("node checked the handle");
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

        pub(super) fn list(&self, dir: &Path) -> Result<Vec<String>> {
            let mut hops = 0;
            let mut path = dir.to_path_buf();
            let (handle, at) = loop {
                match self.node(&path, false, &mut hops)? {
                    None => return Ok(vec![]),
                    Some(Node::Root(i)) => {
                        let handle = self.dir(i)?.expect("node checked the handle");
                        break (handle.try_clone()?, self.roots[i].real.clone());
                    }
                    Some(Node::Entry { dir, leaf, real }) => {
                        match open_at(&dir, &leaf, libc::O_RDONLY | libc::O_DIRECTORY) {
                            Ok(handle) => break (handle, real),
                            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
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
                if names.len() >= MAX_ENTRIES {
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

//! Restricted read view handed to adapters (core-model 6.3: "the core reads for the plugin, only
//! inside declared paths"). Read-only by construction: the trait has no write methods.
//!
//! `ScopedView` reads the real file system inside fixed roots: paths must be absolute and free of
//! `..`; symlinks are reported by `stat` without following, and `read`/`list` refuse anything
//! whose resolved location leaves the roots. `MemoryView` is the in-memory equivalent for pure
//! adapter contract tests.
use super::error::Code;
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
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
    pub executable: bool,
    /// Link target as stored, for symlinks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PathBuf>,
}

pub trait ReadOnlyView {
    /// File bytes, following symlinks that stay inside the roots. `Ok(None)` when missing.
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>>;
    /// Node metadata without following a final symlink. `Ok(None)` when missing.
    fn stat(&self, path: &Path) -> Result<Option<Stat>>;
    /// Sorted entry names of a directory. `Ok(vec![])` when missing.
    fn list(&self, dir: &Path) -> Result<Vec<String>>;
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

fn canonical(path: &Path) -> Result<Option<PathBuf>> {
    match fs::canonicalize(path) {
        Ok(p) => Ok(Some(p)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn out_of_scope() -> crate::Error {
    Code::OutOfScope.err("path is outside the declared roots")
}

pub struct ScopedView {
    roots: Vec<PathBuf>,
    limit: u64,
    max_entries: usize,
}

impl ScopedView {
    pub const DEFAULT_LIMIT: u64 = 8 * 1024 * 1024;
    pub const MAX_ENTRIES: usize = 10_000;

    pub fn new(roots: &[PathBuf]) -> Result<Self> {
        let roots = roots
            .iter()
            .map(|r| normal(r))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            roots,
            limit: Self::DEFAULT_LIMIT,
            max_entries: Self::MAX_ENTRIES,
        })
    }

    pub fn with_limit(mut self, bytes: u64) -> Self {
        self.limit = bytes;
        self
    }

    pub fn roots(&self) -> impl Iterator<Item = &Path> {
        self.roots.iter().map(PathBuf::as_path)
    }

    /// Normalized path plus the canonical form of the root lexically containing it.
    /// `None` root means the root does not exist (yet), so nothing below it exists either.
    fn root_of(&self, path: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
        let path = normal(path)?;
        let root = self
            .roots
            .iter()
            .find(|root| path.starts_with(root))
            .ok_or_else(out_of_scope)?;
        Ok((path, canonical(root)?))
    }

    /// Canonical location of an existing path, required to stay inside its root.
    fn resolve(&self, path: &Path) -> Result<Option<PathBuf>> {
        let (path, root) = self.root_of(path)?;
        let (Some(root), Some(resolved)) = (root, canonical(&path)?) else {
            return Ok(None);
        };
        if resolved.starts_with(root) {
            Ok(Some(resolved))
        } else {
            Err(out_of_scope())
        }
    }
}

impl ReadOnlyView for ScopedView {
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        let Some(resolved) = self.resolve(path)? else {
            return Ok(None);
        };
        let file = fs::File::open(&resolved)?;
        if !file.metadata()?.is_file() {
            return Err(Code::InvalidParams.err("not a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(self.limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > self.limit {
            return Err(Code::TooLarge.err("file exceeds the read limit"));
        }
        Ok(Some(bytes))
    }

    fn stat(&self, path: &Path) -> Result<Option<Stat>> {
        let (path, root) = self.root_of(path)?;
        // The parent must resolve inside the root; the final component is not followed.
        let parent = match path.parent() {
            Some(parent) if path != parent => parent,
            _ => return Err(out_of_scope()),
        };
        let Some(name) = path.file_name() else {
            return Err(out_of_scope());
        };
        let (Some(root), Some(parent)) = (root, canonical(parent)?) else {
            return Ok(None);
        };
        let node = parent.join(name);
        if !node.starts_with(root) {
            return Err(out_of_scope());
        }
        let meta = match fs::symlink_metadata(&node) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let kind = if meta.file_type().is_symlink() {
            NodeKind::Symlink
        } else if meta.is_dir() {
            NodeKind::Dir
        } else if meta.is_file() {
            NodeKind::File
        } else {
            return Err(Code::InvalidParams.err("special files are not supported"));
        };
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            kind == NodeKind::File && meta.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        Ok(Some(Stat {
            kind,
            len: if kind == NodeKind::File {
                meta.len()
            } else {
                0
            },
            executable,
            link: if kind == NodeKind::Symlink {
                Some(fs::read_link(&node)?)
            } else {
                None
            },
        }))
    }

    fn list(&self, dir: &Path) -> Result<Vec<String>> {
        let Some(resolved) = self.resolve(dir)? else {
            return Ok(vec![]);
        };
        let mut names = Vec::new();
        for entry in fs::read_dir(resolved)? {
            if names.len() >= self.max_entries {
                return Err(Code::TooLarge.err("directory has too many entries"));
            }
            match entry?.file_name().into_string() {
                Ok(name) => names.push(name),
                Err(_) => return Err(Code::InvalidParams.err("non-UTF-8 file name")),
            }
        }
        names.sort();
        Ok(names)
    }
}

#[derive(Debug, Clone)]
enum MemNode {
    File(Vec<u8>, bool),
    Dir,
    Link(PathBuf),
}

/// In-memory view for adapter contract tests. Parent directories are implied.
#[derive(Debug, Clone, Default)]
pub struct MemoryView {
    nodes: BTreeMap<PathBuf, MemNode>,
}

impl MemoryView {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file(mut self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) -> Self {
        self.nodes
            .insert(path.into(), MemNode::File(bytes.into(), false));
        self
    }

    pub fn executable(mut self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) -> Self {
        self.nodes
            .insert(path.into(), MemNode::File(bytes.into(), true));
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
                    let next = path.parent().unwrap_or(Path::new("/")).join(target);
                    path = normal(&next)?;
                }
                Some(node) => return Ok(Some((path, node))),
                None => return Ok(None),
            }
        }
        Err(Code::OutOfScope.err("symlink loop"))
    }
}

impl ReadOnlyView for MemoryView {
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        match self.follow(path)? {
            Some((_, MemNode::File(bytes, _))) => Ok(Some(bytes.clone())),
            Some(_) => Err(Code::InvalidParams.err("not a regular file")),
            None => Ok(None),
        }
    }

    fn stat(&self, path: &Path) -> Result<Option<Stat>> {
        let path = normal(path)?;
        Ok(match self.nodes.get(&path) {
            Some(MemNode::File(bytes, executable)) => Some(Stat {
                kind: NodeKind::File,
                len: bytes.len() as u64,
                executable: *executable,
                link: None,
            }),
            Some(MemNode::Link(target)) => Some(Stat {
                kind: NodeKind::Symlink,
                len: 0,
                executable: false,
                link: Some(target.clone()),
            }),
            Some(MemNode::Dir) => Some(Stat {
                kind: NodeKind::Dir,
                len: 0,
                executable: false,
                link: None,
            }),
            None if self.implied_dir(&path) => Some(Stat {
                kind: NodeKind::Dir,
                len: 0,
                executable: false,
                link: None,
            }),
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

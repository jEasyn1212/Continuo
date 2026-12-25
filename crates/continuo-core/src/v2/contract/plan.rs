//! `Plan` and `FileOp` (core-model 6.2): what an adapter wants written, at intent level.
//! The core turns a plan into a byte-level `Changeset` (`adapter::transforms::changeset`), and
//! only the writer (A3) touches disk. Native paths here are absolute local paths; they stay on
//! this machine and never enter the data repository.
//!
//! One physical file is written at most once per change set, but it may carry several
//! `Fragment`s (marked blocks, structured keys), each with its own sources, readers and digest.
use super::{b64, digest_json, effects::Effects, import::EntryKind, sha256_hex, target::Layer};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Expanded target ID this plan renders (`ResolvedTarget::id`).
    pub target: String,
    pub agent: String,
    pub ops: Vec<PlanOp>,
    /// Complete effect report of the rendered result. Required: a plan without it does not
    /// decode. The host adds the effects it derives from the final byte diff
    /// (`adapter::transforms::derive_effects`).
    pub effects: Effects,
    #[serde(default)]
    pub degradations: Vec<Degradation>,
    #[serde(default)]
    pub budget: Budget,
    /// Things the person has to do by hand, e.g. "reload the agent".
    #[serde(default)]
    pub manual_steps: Vec<String>,
}

impl Plan {
    /// True when any degradation is `Blocked`; such a plan must not be written.
    pub fn blocked(&self) -> bool {
        self.degradations
            .iter()
            .any(|d| d.support == Support::Blocked)
    }
}

/// One write intent and the library entries it renders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanOp {
    pub op: FileOp,
    /// Library entries rendered by this op, in render order. Empty for pure structure
    /// (directories, links the adapter needs for itself).
    #[serde(default)]
    pub sources: Vec<FragmentSource>,
}

impl PlanOp {
    pub fn new(op: FileOp, sources: Vec<FragmentSource>) -> Self {
        Self { op, sources }
    }
}

impl From<FileOp> for PlanOp {
    fn from(op: FileOp) -> Self {
        Self {
            op,
            sources: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FileOp {
    /// Whole file owned by Continuo. A new file gets 0644 (0755 when executable); an existing
    /// file keeps its mode with the execute bits set or cleared. `private` removes group and
    /// other bits (0600 / 0700), e.g. for files that must carry a plaintext credential.
    WholeFile {
        path: PathBuf,
        #[serde(with = "b64")]
        content: Vec<u8>,
        #[serde(default)]
        executable: bool,
        #[serde(default)]
        private: bool,
    },
    /// Directory owned by Continuo.
    Dir { path: PathBuf },
    /// Symlink owned by Continuo (`target` is written as given, UTF-8 only).
    Symlink { path: PathBuf, target: PathBuf },
    /// Managed region between two marker lines; bytes outside stay unchanged.
    /// `body: None` removes the block and its markers. The file keeps its mode.
    MarkedBlock {
        path: PathBuf,
        start: String,
        end: String,
        body: Option<String>,
    },
    /// One key inside a structured file (JSON pointer syntax for all formats);
    /// `value: None` removes the key. Unknown keys stay where they are.
    StructKey {
        path: PathBuf,
        format: StructFormat,
        pointer: String,
        value: Option<Value>,
    },
    /// A whole plugin directory replaced atomically (Antigravity style, M3).
    PluginBundle {
        path: PathBuf,
        files: Vec<BundleFile>,
    },
    /// Remove a file, link or empty directory Continuo owns.
    Remove { path: PathBuf },
}

impl FileOp {
    pub fn path(&self) -> &Path {
        match self {
            FileOp::WholeFile { path, .. }
            | FileOp::Dir { path }
            | FileOp::Symlink { path, .. }
            | FileOp::MarkedBlock { path, .. }
            | FileOp::StructKey { path, .. }
            | FileOp::PluginBundle { path, .. }
            | FileOp::Remove { path } => path,
        }
    }

    /// Region inside the file for fragment ops (block start marker or key pointer); `None`
    /// means the op owns the whole node and must be the only op on its path.
    pub fn locator(&self) -> Option<String> {
        match self {
            FileOp::MarkedBlock { start, .. } => Some(start.clone()),
            FileOp::StructKey { pointer, .. } => Some(pointer.clone()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructFormat {
    Json,
    Toml,
    Yaml,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleFile {
    /// Path relative to the bundle directory, `/`-separated, no `..`.
    pub path: String,
    #[serde(with = "b64")]
    pub content: Vec<u8>,
    #[serde(default)]
    pub executable: bool,
}

/// Degradation ladder (core-model 6.5): ✔ native / ≈ simulated / ✗ skipped / ⛔ blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Native,
    Simulated,
    Skipped,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Degradation {
    /// Entry ID or concept the degradation applies to.
    pub item: String,
    pub support: Support,
    pub reason: String,
}

/// Resident and index budget (core-model 6.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub resident_chars: u64,
    pub index_chars: u64,
    pub estimated_tokens: u64,
}

/// One node on disk as the writer sees it. Equality compares link targets by their raw bytes
/// (`demo` and `demo/` differ), so a change of spelling is never mistaken for a no-op.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeState {
    File {
        #[serde(with = "b64")]
        content: Vec<u8>,
        /// Permission bits (`mode & 0o7777`), written and read back exactly.
        mode: u32,
    },
    Symlink {
        target: PathBuf,
    },
    /// A directory whatever its permissions; a new one gets 0700.
    Dir,
    /// A directory with its exact permission bits. Change sets use it where a directory goes
    /// away and has to be able to come back as it was, and on both sides of a checked swap
    /// between a directory and a link (`adapter::transforms::swap`).
    DirMode {
        mode: u32,
    },
}

/// Permissions of a new directory.
pub const NEW_DIR_MODE: u32 = 0o700;

/// `Dir` equals a directory with any permissions, so this is a match and not transitive.
impl PartialEq for NodeState {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                NodeState::File {
                    content: a,
                    mode: m,
                },
                NodeState::File {
                    content: b,
                    mode: n,
                },
            ) => m == n && a == b,
            (NodeState::Symlink { target: a }, NodeState::Symlink { target: b }) => {
                a.as_os_str().as_encoded_bytes() == b.as_os_str().as_encoded_bytes()
            }
            (NodeState::DirMode { mode: a }, NodeState::DirMode { mode: b }) => a == b,
            (a, b) => a.is_dir() && b.is_dir(),
        }
    }
}

impl Eq for NodeState {}

impl NodeState {
    /// Regular file with mode 0644.
    pub fn file(content: impl Into<Vec<u8>>) -> Self {
        Self::file_mode(content, 0o644)
    }

    pub fn file_mode(content: impl Into<Vec<u8>>, mode: u32) -> Self {
        NodeState::File {
            content: content.into(),
            mode: mode & 0o7777,
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self, NodeState::Dir | NodeState::DirMode { .. })
    }

    /// Permission bits of a file; `None` for links and directories.
    pub fn mode(&self) -> Option<u32> {
        match self {
            NodeState::File { mode, .. } => Some(*mode),
            _ => None,
        }
    }

    /// Permission bits of a directory, when they are known.
    pub fn dir_mode(&self) -> Option<u32> {
        match self {
            NodeState::DirMode { mode } => Some(*mode),
            _ => None,
        }
    }

    /// Any execute bit set on a file.
    pub fn executable(&self) -> bool {
        self.mode().is_some_and(|m| m & 0o111 != 0)
    }

    /// Digest covering kind, mode and raw bytes:
    /// file `SHA256("F" || mode as 4 big-endian bytes || bytes)`,
    /// symlink `SHA256("L" || raw target bytes)`, dir `SHA256("D")` whatever its permissions.
    pub fn sha256(&self) -> String {
        match self {
            NodeState::File { content, mode } => {
                let mut bytes = Vec::with_capacity(content.len() + 5);
                bytes.push(b'F');
                bytes.extend_from_slice(&mode.to_be_bytes());
                bytes.extend_from_slice(content);
                sha256_hex(&bytes)
            }
            NodeState::Symlink { target } => {
                let mut bytes = vec![b'L'];
                bytes.extend_from_slice(target.as_os_str().as_encoded_bytes());
                sha256_hex(&bytes)
            }
            NodeState::Dir | NodeState::DirMode { .. } => sha256_hex(b"D"),
        }
    }
}

/// `NodeState::sha256()` of the file at `path` with `mode`, without holding it in memory.
pub(crate) fn file_sha256(path: &std::path::Path, mode: u32) -> crate::Result<String> {
    let mut digest = Sha256::new();
    digest.update(b"F");
    digest.update(mode.to_be_bytes());
    std::io::copy(&mut std::fs::File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

/// `NodeState::sha256()` of an optional node; absent stays `None`.
pub fn node_sha256(node: &Option<NodeState>) -> Option<String> {
    node.as_ref().map(NodeState::sha256)
}

/// A library entry rendered into a fragment, with the layer that pulled it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragmentSource {
    pub kind: EntryKind,
    pub id: String,
    pub layer: Layer,
    /// `sha256_hex` of the entry as rendered (the `sha256` of the resolved item).
    pub sha256: String,
}

/// A directory whose permissions are not the recorded ones. A record without them (written
/// before they were kept) accepts any, and so does a node that is no directory.
pub fn dir_mode_changed(node: Option<&NodeState>, recorded: Option<u32>) -> bool {
    match (node.and_then(NodeState::dir_mode), recorded) {
        // A new directory may inherit setgid from the one it is made in.
        (Some(now), Some(then)) => (now ^ then) & 0o777 != 0,
        _ => false,
    }
}

/// One managed region of a native node: the ownership record B8 and C4 reclaim, freeze and
/// revert by.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fragment {
    /// Block start marker or key pointer; `None` = the whole node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    #[serde(default)]
    pub sources: Vec<FragmentSource>,
    /// Expanded target IDs that read this fragment.
    #[serde(default)]
    pub readers: Vec<String>,
    /// Digest of the fragment after the change; `None` when the fragment is removed.
    /// Marked block: `sha256_hex` of the body as `marked::extract` returns it. Whole node:
    /// `NodeState::sha256()`. Structured key: `sha256_hex` of the canonical JSON value (B3).
    pub sha256: Option<String>,
    /// Permissions the directory at this path was left with, filled in by `Writer::ownership`:
    /// its digest does not cover them. A change set does not set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
}

/// Who has what there. The permissions of a directory are not part of it: a render does not know
/// them, and they alone are no change of ownership.
impl PartialEq for Fragment {
    fn eq(&self, other: &Self) -> bool {
        let Fragment {
            locator,
            sources,
            readers,
            sha256,
            mode: _,
        } = self;
        (locator, sources, readers, sha256)
            == (
                &other.locator,
                &other.sources,
                &other.readers,
                &other.sha256,
            )
    }
}

impl Eq for Fragment {}

/// Current ownership as recorded by the writer: fragments per native path.
pub type Ownership = BTreeMap<PathBuf, Vec<Fragment>>;

/// One node to bring from `before` to `after`. `None` means absent.
/// `before` is what the plan was computed against; the writer re-verifies it under lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: PathBuf,
    pub before: Option<NodeState>,
    pub after: Option<NodeState>,
    /// Ownership after the change, one entry per managed region of this node.
    #[serde(default)]
    pub fragments: Vec<Fragment>,
}

impl FileChange {
    /// Unchanged bytes, mode and link target: the native node is never written.
    pub fn is_noop(&self) -> bool {
        self.before == self.after
    }

    /// Permissions this leaves a directory with. A new one on the way to a file belongs to
    /// nobody, so nothing is said about it.
    pub fn dir_mode(&self) -> Option<u32> {
        match (&self.before, &self.after) {
            (_, Some(NodeState::DirMode { mode })) => Some(*mode),
            (Some(before), Some(NodeState::Dir)) => before.dir_mode(),
            (None, Some(NodeState::Dir)) if !self.fragments.is_empty() => Some(NEW_DIR_MODE),
            _ => None,
        }
    }

    /// Something is there before and after, and only one of them is a directory. The two never
    /// replace each other in one step: in between, nothing is at the path.
    pub fn swaps_kind(&self) -> bool {
        match (&self.before, &self.after) {
            (Some(before), Some(after)) => before.is_dir() != after.is_dir(),
            _ => false,
        }
    }

    /// A swap between a directory and a link that was checked against what this machine owns:
    /// the directory side carries its permissions.
    pub fn checked_swap(&self) -> bool {
        matches!(
            (&self.before, &self.after),
            (
                Some(NodeState::DirMode { .. }),
                Some(NodeState::Symlink { .. })
            ) | (
                Some(NodeState::Symlink { .. }),
                Some(NodeState::DirMode { .. })
            )
        )
    }
}

/// Byte-level input of the writer. One entry per path, in plan order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changeset {
    pub changes: Vec<FileChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<super::DirLink>,
    /// Set by `Writer::rollback_plan`: the receipt this change set reverts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverts: Option<String>,
}

impl Changeset {
    /// Fails (instead of panicking) when a path cannot be encoded.
    pub fn digest(&self) -> Result<String> {
        digest_json(self)
    }

    /// `path` lies below a node of this change set that is a link now. Nothing is at `path`, and
    /// it is never looked up through the link.
    pub fn below_link(&self, path: &Path) -> bool {
        self.changes.iter().any(|c| {
            matches!(c.before, Some(NodeState::Symlink { .. }))
                && path != c.path
                && path.starts_with(&c.path)
        })
    }

    /// Changes that write native bytes.
    pub fn effective(&self) -> impl Iterator<Item = &FileChange> {
        self.changes.iter().filter(|c| !c.is_noop())
    }

    /// No native byte changes. Ownership may still differ (`ownership_changed`).
    pub fn is_noop(&self) -> bool {
        self.effective().next().is_none()
    }

    /// Recorded fragments differ from `current` for some path of this change set: the writer
    /// persists an ownership-only receipt without touching native files.
    pub fn ownership_changed(&self, current: &Ownership) -> bool {
        self.changes.iter().any(|c| {
            let recorded = current.get(&c.path).map(Vec::as_slice).unwrap_or(&[]);
            recorded != c.fragments.as_slice()
        })
    }
}

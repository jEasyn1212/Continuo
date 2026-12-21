//! `Plan` and `FileOp` (core-model 6.2): what an adapter wants written, at intent level.
//! The core turns a plan into a byte-level `Changeset` (`adapter::transforms::changeset`), and
//! only the writer (A3) touches disk. Native paths here are absolute local paths; they stay on
//! this machine and never enter the data repository.
use super::{b64, digest_json, effects::Effects, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Expanded target ID this plan renders (`ResolvedTarget::id`).
    pub target: String,
    pub agent: String,
    pub ops: Vec<FileOp>,
    /// Effects of the rendered result; decides the apply tier.
    #[serde(default)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FileOp {
    /// Whole file owned by Continuo.
    WholeFile {
        path: PathBuf,
        #[serde(with = "b64")]
        content: Vec<u8>,
        #[serde(default)]
        executable: bool,
    },
    /// Directory owned by Continuo.
    Dir { path: PathBuf },
    /// Symlink owned by Continuo (`target` is written as given).
    Symlink { path: PathBuf, target: PathBuf },
    /// Managed region between two marker lines; bytes outside stay unchanged.
    /// `body: None` removes the block and its markers.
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

    /// Managed region inside the file, used for ownership: block start marker or key pointer.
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

/// One node on disk as the writer sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeState {
    File {
        #[serde(with = "b64")]
        content: Vec<u8>,
        #[serde(default)]
        executable: bool,
    },
    Symlink {
        target: PathBuf,
    },
    Dir,
}

impl NodeState {
    pub fn file(content: impl Into<Vec<u8>>) -> Self {
        NodeState::File {
            content: content.into(),
            executable: false,
        }
    }

    /// Digest covering kind, executable bit and bytes:
    /// file `SHA256("F" || 00|01 || bytes)`, symlink `SHA256("L" || target)`, dir `SHA256("D")`.
    pub fn sha256(&self) -> String {
        match self {
            NodeState::File {
                content,
                executable,
            } => {
                let mut bytes = Vec::with_capacity(content.len() + 2);
                bytes.push(b'F');
                bytes.push(u8::from(*executable));
                bytes.extend_from_slice(content);
                sha256_hex(&bytes)
            }
            NodeState::Symlink { target } => {
                let mut bytes = vec![b'L'];
                bytes.extend_from_slice(target.as_os_str().as_encoded_bytes());
                sha256_hex(&bytes)
            }
            NodeState::Dir => sha256_hex(b"D"),
        }
    }
}

/// `NodeState::sha256()` of an optional node; absent stays `None`.
pub fn node_sha256(node: &Option<NodeState>) -> Option<String> {
    node.as_ref().map(NodeState::sha256)
}

/// One node to bring from `before` to `after`. `None` means absent.
/// `before` is what the plan was computed against; the writer re-verifies it under lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: PathBuf,
    /// Managed region inside the node (block start marker or key pointer); `None` = whole node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// Expanded target IDs that read this resource (ownership record).
    #[serde(default)]
    pub readers: Vec<String>,
    pub before: Option<NodeState>,
    pub after: Option<NodeState>,
}

impl FileChange {
    /// Unchanged nodes are never written (re-applying the same plan writes nothing).
    pub fn is_noop(&self) -> bool {
        self.before == self.after
    }
}

/// Byte-level input of the writer. One entry per path, in plan order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changeset {
    pub changes: Vec<FileChange>,
}

impl Changeset {
    pub fn digest(&self) -> String {
        digest_json(self)
    }

    /// Changes that actually write something.
    pub fn effective(&self) -> impl Iterator<Item = &FileChange> {
        self.changes.iter().filter(|c| !c.is_noop())
    }

    pub fn is_noop(&self) -> bool {
        self.effective().next().is_none()
    }
}

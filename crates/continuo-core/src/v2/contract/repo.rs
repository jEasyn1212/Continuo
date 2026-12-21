//! Repository change set: the only thing import, library edits and init hand to Git (A5).
//! Paths are repository-relative, `/`-separated. Bytes are exactly what the person confirmed;
//! A5 stages these bytes and nothing else, on top of exactly `parent`.
use super::{b64, digest_json, sha256_hex};
use crate::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoChangeset {
    /// Commit message with a machine-readable prefix, e.g. `import: claude-code (1 note)`.
    pub message: String,
    /// `main` the change set was previewed against; `None` only for the first commit.
    /// A5 builds the index from this commit's tree and moves `main` only from this value.
    #[serde(default)]
    pub parent: Option<String>,
    pub changes: Vec<RepoFileChange>,
}

impl RepoChangeset {
    pub fn digest(&self) -> Result<String> {
        digest_json(self)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.changes.iter().map(|c| c.path.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoFileChange {
    /// Repository-relative path, e.g. `notes/guardrails.md`.
    pub path: String,
    /// Bytes and mode the file had in `parent`; `None` when the file is new.
    pub before: Option<RepoEntry>,
    /// New content; `None` deletes the file.
    pub after: Option<RepoBlob>,
}

/// Digest and mode of a tracked file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoEntry {
    /// `sha256_hex` of the file bytes.
    pub sha256: String,
    /// Mode 100755 rather than 100644.
    #[serde(default)]
    pub executable: bool,
}

impl RepoEntry {
    pub fn of(content: &[u8], executable: bool) -> Self {
        Self {
            sha256: sha256_hex(content),
            executable,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoBlob {
    #[serde(with = "b64")]
    pub content: Vec<u8>,
    /// Only skill package files may be executable (mode 100755).
    #[serde(default)]
    pub executable: bool,
}

impl RepoBlob {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: text.into().into_bytes(),
            executable: false,
        }
    }

    /// The `before` this blob becomes once committed.
    pub fn entry(&self) -> RepoEntry {
        RepoEntry::of(&self.content, self.executable)
    }
}

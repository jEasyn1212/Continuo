//! Repository change set: the only thing import, library edits and init hand to Git (A5).
//! Paths are repository-relative, `/`-separated. Bytes are exactly what the person confirmed;
//! A5 stages these bytes and nothing else.
use super::{b64, digest_json};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoChangeset {
    /// Commit message with a machine-readable prefix, e.g. `import: claude-code (1 note)`.
    pub message: String,
    pub changes: Vec<RepoFileChange>,
}

impl RepoChangeset {
    pub fn digest(&self) -> String {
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
    /// `sha256_hex` of the current file bytes; `None` when the file is new.
    pub before: Option<String>,
    /// New content; `None` deletes the file.
    pub after: Option<RepoBlob>,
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
}

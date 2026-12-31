//! `ImportSet` (core-model 6.2, 6.6): native configuration translated to library candidates.
//! Adapters produce it from a `ReadOnlyView`; the host has already filtered fields and replaced
//! suspected secrets with handles. Importing never writes native files.
use super::effects::Effects;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportSet {
    pub agent: String,
    /// Configuration root the import read from.
    pub home: PathBuf,
    pub items: Vec<ImportItem>,
    /// Things seen but not imported, with the reason.
    #[serde(default)]
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Note,
    Skill,
    Mcp,
    Set,
    Layout,
}

impl EntryKind {
    /// Repository directory for the kind.
    pub fn dir(self) -> &'static str {
        match self {
            EntryKind::Note => "notes",
            EntryKind::Skill => "skills",
            EntryKind::Mcp => "mcp",
            EntryKind::Set => "sets",
            EntryKind::Layout => "layouts",
        }
    }

    /// What people call the kind.
    pub fn label(self) -> &'static str {
        match self {
            EntryKind::Note => "文字",
            EntryKind::Skill => "技能",
            EntryKind::Mcp => "MCP 连接",
            EntryKind::Set => "分组",
            EntryKind::Layout => "配置方案",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportItem {
    pub kind: EntryKind,
    /// Proposed library ID (format-1 ID rule).
    pub id: String,
    pub source: SourceRef,
    pub class: ImportClass,
    /// Suggested load mode for notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<LoadMode>,
    /// Suggested trigger for `on_demand`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Review column (four columns of the import page).
    pub column: Column,
    pub content: ImportContent,
    /// Complete effect report of the imported content (dynamic commands, external references,
    /// executable content…). Required: import never passes through `render`, so this is the
    /// only place the host learns what the content does. Batch 1 does not import items with
    /// any effect.
    pub effects: Effects,
    /// Handles that replaced suspected secret values in `content`.
    #[serde(default)]
    pub secrets: Vec<SecretHandle>,
    /// Native field names left in place because they are not declared portable.
    #[serde(default)]
    pub untranslatable: Vec<String>,
}

/// Where an item came from. `sha256` covers the exact source bytes read, so a commit can
/// refuse when the native file changed after the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    pub path: PathBuf,
    /// Region inside the file: block marker or JSON pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// Final target when `path` is a symlink.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PathBuf>,
    pub sha256: String,
}

/// Classification of a found thing (core-model 6.6). Things that must not be read
/// (accounts, sessions, memories, caches) never become items; they appear in `skipped`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportClass {
    /// Written by Continuo (inside its own markers or ownership record).
    Managed,
    /// The person's own content, importable.
    External,
    /// Managed by another tool (my-hub, my-skills, Orca, built-ins): read only, not imported
    /// unless the person explicitly takes it over.
    OtherTool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoadMode {
    Always,
    OnDemand,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "column", rename_all = "snake_case")]
pub enum Column {
    /// Suggested for the common set.
    Common,
    /// Only for one persona.
    Persona { set: String },
    /// Keep on this machine only.
    Local,
    /// Needs a decision (duplicate with different content, suspected secret, unknown field).
    Attention { reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImportContent {
    /// Full Markdown as it will be stored (`notes/<id>.md`).
    Note { markdown: String },
    /// A skill package directory on this machine (resolved, inside the view).
    Skill { root: PathBuf },
    /// Portable MCP fields with secrets replaced by handles.
    Mcp { fields: Value },
}

/// Opaque placeholder the host substitutes for a secret value. Adapters and previews only see
/// this; the value itself stays in the host or the keychain.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretHandle(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: SkipReason,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// Managed by another tool.
    OtherTool,
    /// Account, session, memory, cache or auth data: never read.
    NotRead,
    /// Outside the selected roots.
    OutOfScope,
    /// Recognized but not supported in this milestone.
    Unsupported,
    TooLarge,
    /// Already a managed fragment or copy of this library (a Continuo block, an owned path).
    Managed,
    /// The library already holds the same content (same logical entry and digest).
    Existing,
}

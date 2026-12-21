//! `ResolvedTarget` (core-model 6.2): one expanded layout target with its common set, persona set
//! and optional project supplement already resolved, in render order. Produced by the layout
//! module (A1 `layout::single` in batch 1, B2 later) and consumed by `Adapter::render` and import.
//! Secret values never appear here; MCP fields carry `SecretHandle`s only. Host-resolved local
//! paths (`ResolvedOnDemand::path`, `ResolvedSkill::source`) give a pure `render` everything it
//! needs without reading.
use super::digest_json;
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTarget {
    pub layout: String,
    /// Expanded target ID: the binding ID, or `<binding>/<profile>` for `native_profiles`.
    pub id: String,
    pub agent: String,
    /// Expanded absolute configuration root on this machine.
    pub home: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_profile: Option<String>,
    /// Persona set ID; `None` means common only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
    /// Resolved default skill install mode for this target.
    pub install: SkillInstall,
    /// Resident notes, common first, then persona, then project; each in set order.
    #[serde(default)]
    pub always: Vec<ResolvedNote>,
    #[serde(default)]
    pub on_demand: Vec<ResolvedOnDemand>,
    /// Manual notes: never rendered, listed for copy in App or CLI.
    #[serde(default)]
    pub manual: Vec<String>,
    #[serde(default)]
    pub skills: Vec<ResolvedSkill>,
    #[serde(default)]
    pub mcp: Vec<ResolvedMcp>,
    /// `targets.x.<agent>` table, already validated against the trusted manifest (B3).
    #[serde(default)]
    pub extension: serde_json::Map<String, Value>,
}

impl ResolvedTarget {
    /// Digest of every resolved input. Used as the `target_version` of a confirmation binding
    /// and to detect that a preview went stale.
    pub fn digest(&self) -> Result<String> {
        digest_json(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillInstall {
    Symlink,
    Copy,
}

/// Which composition layer contributed an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Common,
    Persona,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedNote {
    pub id: String,
    pub layer: Layer,
    /// Display title: frontmatter `title`, or the ID.
    pub title: String,
    /// Markdown body after the optional frontmatter, byte for byte.
    pub body: String,
    /// `sha256_hex` of the whole note file as stored in the repository.
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedOnDemand {
    pub id: String,
    pub layer: Layer,
    /// Absolute path of the note file the host resolved on this machine: the active worktree
    /// copy, or the approved held copy while the entry is frozen. Rendered indexes point here.
    pub path: PathBuf,
    /// Effective trigger: the reference's `when`, or the note's `description`.
    pub when: String,
    pub title: String,
    pub body: String,
    pub sha256: String,
    /// Project globs from the note's `paths` (format 1). Empty means everywhere. An adapter
    /// without native path scoping degrades to an on-demand hint (B1, §10).
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSkill {
    pub id: String,
    pub layer: Layer,
    /// Repository-relative install root holding `SKILL.md`:
    /// `skills/<id>` or `skills/<id>/<variant dir>` or `vendor/<id>/<variant>`.
    pub root: String,
    pub install: SkillInstall,
    /// Logical entry digest (format v1 section 7 `previous` encoding).
    pub sha256: String,
    /// Absolute directory the host resolved for this machine: the active worktree copy, or the
    /// approved held copy while frozen. Symlink installs point here; copy installs are copied
    /// from here by the core (B3), never from bytes the adapter carries.
    pub source: PathBuf,
    /// The package's files as the host read them under `source`: no contents, only what an
    /// adapter needs to plan and to report effects (scripts, executable bits).
    #[serde(default)]
    pub files: Vec<SkillFile>,
}

/// One file of a resolved skill package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    /// Path relative to `ResolvedSkill::source`, `/`-separated.
    pub path: String,
    pub sha256: String,
    pub executable: bool,
    pub len: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedMcp {
    pub id: String,
    pub layer: Layer,
    /// `http` or `stdio`.
    pub transport: String,
    /// Portable fields after variable expansion; secret values replaced by handles (B3, C3).
    pub fields: Value,
    pub sha256: String,
}

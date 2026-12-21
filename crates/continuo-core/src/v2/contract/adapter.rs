//! The `Adapter` trait (core-model 6.2). Adapters are pure translators: they never write files,
//! use the network, run programs or see secret values. All reads go through the
//! `ReadOnlyView` the host builds from `read_scope`; all writes are returned as a `Plan`.
//! No agent-specific branches belong anywhere else in v2.
use super::{
    import::ImportSet, plan::Plan, receipt::OwnedState, receipt::Receipt, target::ResolvedTarget,
    view::ReadOnlyView,
};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Outer identity of an adapter manifest (format v1 section 7 checks the same three fields).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterInfo {
    /// Agent ID, e.g. `claude-code`.
    pub id: String,
    pub name: String,
    /// Adapter API version (independent of `format = 1`).
    pub api: u32,
}

/// What the host tells an adapter about this machine. Adapters must not read the process
/// environment or run `--version`; the host supplies allow-listed values here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEnv {
    /// User home directory.
    pub home: PathBuf,
    /// Allow-listed environment variables (e.g. `CLAUDE_CONFIG_DIR`), already read by the host.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Candidate configuration roots chosen by the person. Empty means manifest defaults.
    #[serde(default)]
    pub roots: Vec<PathBuf>,
}

/// One detected agent installation or configuration root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub agent: String,
    /// Absolute configuration root.
    pub home: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_profile: Option<String>,
    /// Version as reported by the host, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Unknown version or missing capability: import allowed, writes refused.
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    /// Resident instructions (e.g. `CLAUDE.md`).
    Instructions,
    /// Persona-only instructions (e.g. Codex `developer_instructions`).
    Persona,
    Skills,
    Mcp,
}

/// Capability per scope × resource × read/write/reclaim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    /// Native scope, e.g. `user` or `profile`.
    pub scope: String,
    pub resource: Resource,
    pub read: bool,
    pub write: bool,
    /// Can map native edits back to a unique library source.
    pub reclaim: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities(pub Vec<Capability>);

impl Capabilities {
    pub fn get(&self, resource: Resource) -> Option<&Capability> {
        self.0.iter().find(|c| c.resource == resource)
    }
}

pub trait Adapter: Send + Sync {
    fn info(&self) -> &AdapterInfo;

    /// Absolute paths the host may expose to this adapter for `instance`, declared by the
    /// manifest relative to the detected root. The host builds the `ReadOnlyView` from these.
    fn read_scope(&self, instance: &Instance) -> Vec<PathBuf>;

    /// Find instances, native profiles and versions inside the allowed roots.
    fn detect(&self, host: &HostEnv, view: &dyn ReadOnlyView) -> Result<Vec<Instance>>;

    fn capabilities(&self, instance: &Instance) -> Capabilities;

    /// Native → library candidates. Reads only through `view`.
    fn import(&self, instance: &Instance, view: &dyn ReadOnlyView) -> Result<ImportSet>;

    /// Resolved target → write intents, effects, degradations, budget and manual steps.
    /// Pure: no reads at all; the core materializes ops against current bytes.
    fn render(&self, instance: &Instance, target: &ResolvedTarget) -> Result<Plan>;

    /// Read back the regions this adapter manages, as recorded in `receipt`.
    fn read_owned(
        &self,
        instance: &Instance,
        view: &dyn ReadOnlyView,
        receipt: &Receipt,
    ) -> Result<OwnedState>;
}

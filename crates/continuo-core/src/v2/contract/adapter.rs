//! The `Adapter` trait (core-model 6.2). Adapters are pure translators: they never write files,
//! use the network, run programs or see secret values. All reads go through a `ReadOnlyView`
//! the host builds from the scopes the adapter declares; all writes are returned as a `Plan`
//! and must fall inside the declared write scope. No agent-specific branches belong anywhere
//! else in v2.
use super::{
    import::ImportSet,
    plan::Plan,
    receipt::{OwnedState, Receipt},
    target::ResolvedTarget,
    view::{FieldRule, PathScope, ReadOnlyView},
};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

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
    /// The other configuration root this one has its skills in: its own skills directory is a
    /// link there. Skills are read and written at that root, never through the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_home: Option<PathBuf>,
    /// The other configuration roots that read the same skills directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills_with: Vec<PathBuf>,
}

impl Instance {
    /// The configuration root its skills are in.
    pub fn skills_root(&self) -> &Path {
        self.skills_home.as_deref().unwrap_or(&self.home)
    }
}

/// Everything the host may expose for one instance. Scopes may span several roots, e.g. Claude
/// Code's `~/.claude/` plus the separate `~/.claude.json`, Codex's shared skill root, or Hermes
/// with excluded session and auth paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceScope {
    /// What `import` and `read_owned` may read.
    pub read: Vec<PathScope>,
    /// Where a `Plan` may write; every op path must be allowed here (`out_of_scope` otherwise).
    /// The materializer reads current bytes through these scopes too.
    pub write: Vec<PathScope>,
    /// Structured files whose fields the host filters before the adapter sees them.
    #[serde(default)]
    pub fields: Vec<FieldRule>,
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

/// Capability per scope × resource; read, write and reclaim are independent.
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
    /// The capability for one native scope and resource.
    pub fn get(&self, scope: &str, resource: Resource) -> Option<&Capability> {
        self.0
            .iter()
            .find(|c| c.scope == scope && c.resource == resource)
    }

    /// Every scope that declares `resource`.
    pub fn of(&self, resource: Resource) -> impl Iterator<Item = &Capability> {
        self.0.iter().filter(move |c| c.resource == resource)
    }
}

pub trait Adapter: Send + Sync {
    fn info(&self) -> &AdapterInfo;

    /// Where `detect` may look: the person's roots (`host.roots`) or the manifest's default
    /// roots under `host.home`, each with the marker files detection needs. The host builds the
    /// detection view from exactly these scopes.
    fn detect_scope(&self, host: &HostEnv) -> Result<Vec<PathScope>>;

    /// Find instances, native profiles and versions inside the detection scopes.
    fn detect(&self, host: &HostEnv, view: &dyn ReadOnlyView) -> Result<Vec<Instance>>;

    /// Read and write scopes and field rules of one instance, from the manifest.
    fn scope(&self, instance: &Instance) -> Result<InstanceScope>;

    fn capabilities(&self, instance: &Instance) -> Capabilities;

    /// Native → library candidates, each with its effects. Reads only through `view`.
    fn import(&self, instance: &Instance, view: &dyn ReadOnlyView) -> Result<ImportSet>;

    /// Resolved target → write intents with their sources, a complete effect report,
    /// degradations, budget and manual steps. Pure: no reads at all; the core materializes ops
    /// against current bytes inside the write scope.
    fn render(&self, instance: &Instance, target: &ResolvedTarget) -> Result<Plan>;

    /// Read back the fragments this adapter manages, as recorded in `receipt`.
    fn read_owned(
        &self,
        instance: &Instance,
        view: &dyn ReadOnlyView,
        receipt: &Receipt,
    ) -> Result<OwnedState>;
}

//! Adapter framework. Batch 1 (A2): `manifest/` (declarative manifest loader implementing
//! `contract::Adapter`), `transforms/marked.rs` and the Claude Code manifest under
//! `first_party/claude-code/`. B3 later adds `host/` and `planner/` and owns `manifest/` and
//! `transforms/`. Agent-specific behaviour lives only in manifests, never in this file.
pub mod first_party;
pub mod host;
pub mod manifest;
pub mod onlookers;
pub mod planner;
pub mod transforms;

use crate::{
    v2::contract::{error::Code, Adapter},
    Result,
};

/// A built-in adapter by agent ID, loaded from its bundled manifest.
pub fn builtin(agent: &str) -> Result<Box<dyn Adapter>> {
    let text = first_party::manifest(agent)
        .ok_or_else(|| Code::NotFound.err(format!("no built-in adapter for {agent}")))?;
    Ok(Box::new(manifest::load(text)?))
}

/// Name, API and version support of a built-in adapter, from its manifest.
pub fn builtin_manifest(agent: &str) -> Result<manifest::ManifestSummary> {
    let text = first_party::manifest(agent)
        .ok_or_else(|| Code::NotFound.err(format!("no built-in adapter for {agent}")))?;
    manifest::validate(text)
}

/// IDs of the built-in adapters, in a stable order.
pub fn builtin_ids() -> impl Iterator<Item = &'static str> {
    first_party::BUILTIN.iter().map(|(id, _)| *id)
}

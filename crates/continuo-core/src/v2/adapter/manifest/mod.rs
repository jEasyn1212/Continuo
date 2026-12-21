//! A2 · declarative manifest (`docs/m1-interfaces.md` § A2).
//!
//! `load` parses and validates one manifest TOML (adapter API 1) and returns an adapter that
//! implements `contract::Adapter` purely from it: declared read paths become `read_scope`,
//! named built-in transforms do import and render. Unknown keys, transforms or behaviours are
//! rejected, never ignored. No file, network or process access anywhere in this module.
//! Stub: `load` returns `not_implemented`.
use crate::{
    v2::contract::{
        not_implemented, Adapter, AdapterInfo, Capabilities, HostEnv, ImportSet, Instance,
        OwnedState, Plan, ReadOnlyView, Receipt, ResolvedTarget,
    },
    Result,
};
use std::path::PathBuf;

const OWNER: &str = "A2";

/// An adapter defined entirely by a manifest. Private fields are A2's to change.
#[derive(Debug, Clone)]
pub struct DeclarativeAdapter {
    info: AdapterInfo,
}

/// Parse and validate a manifest.
pub fn load(text: &str) -> Result<DeclarativeAdapter> {
    let _ = text;
    Err(not_implemented("adapter::manifest::load", OWNER))
}

impl Adapter for DeclarativeAdapter {
    fn info(&self) -> &AdapterInfo {
        &self.info
    }

    fn read_scope(&self, instance: &Instance) -> Vec<PathBuf> {
        let _ = instance;
        Vec::new()
    }

    fn detect(&self, host: &HostEnv, view: &dyn ReadOnlyView) -> Result<Vec<Instance>> {
        let _ = (host, view);
        Err(not_implemented("adapter::manifest::detect", OWNER))
    }

    fn capabilities(&self, instance: &Instance) -> Capabilities {
        let _ = instance;
        Capabilities::default()
    }

    fn import(&self, instance: &Instance, view: &dyn ReadOnlyView) -> Result<ImportSet> {
        let _ = (instance, view);
        Err(not_implemented("adapter::manifest::import", OWNER))
    }

    fn render(&self, instance: &Instance, target: &ResolvedTarget) -> Result<Plan> {
        let _ = (instance, target);
        Err(not_implemented("adapter::manifest::render", OWNER))
    }

    fn read_owned(
        &self,
        instance: &Instance,
        view: &dyn ReadOnlyView,
        receipt: &Receipt,
    ) -> Result<OwnedState> {
        let _ = (instance, view, receipt);
        Err(not_implemented("adapter::manifest::read_owned", OWNER))
    }
}

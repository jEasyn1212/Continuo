//! B3 · adapter host: manifest registry, hash-pinned trust, missing-plugin / unknown-version
//! read-only enforcement, and pre-adapter field filtering + secret handle substitution for both
//! `import` and `render`.
mod asks;
pub mod filter;
pub mod filter_view;
mod materialize;
pub mod probes;
mod reach;
mod shared;
mod stopped;
mod usage;
mod version_probe;

pub use filter::{SecretBytes, SecretLedger, SecretRecord};
pub use filter_view::{HostView, MemNode};
pub use materialize::MaterializeView;
pub use probes::Probes;
pub(in crate::v2) use reach::{away, read_by, readers, stuck, twice, Obstacle, Readers, TWICE};
pub use stopped::{Newer, Stopped};
pub use version_probe::Answer;

pub use crate::v2::programs::{Program, Programs};

use crate::{
    v2::{
        adapter::{
            first_party,
            manifest::{self, DeclarativeAdapter},
        },
        contract::{
            error::Code, redact, sha256_hex, view, Adapter, Degradation, EffectKind, Effects,
            HostEnv, ImportSet, Instance, InstanceScope, PathGuard, Plan, ResolvedMcp,
            ResolvedTarget, SkillInstall, Support,
        },
        programs::absent,
    },
    Result,
};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

/// Result of resolving an adapter for an agent ID.
#[derive(Debug, Clone)]
pub enum AdapterStatus {
    Available(DeclarativeAdapter),
    Missing { agent: String, reason: String },
}

/// Output of `AdapterHost::import`: the adapter's `ImportSet` enriched with host-recorded
/// stripped keys and handles, plus the host's `SecretLedger` (never passed to the adapter).
#[derive(Debug, Clone)]
pub struct HostImportResult {
    pub import: ImportSet,
    pub secrets: SecretLedger,
}

/// Output of `AdapterHost::render`: the validated `Plan`, effective `InstanceScope`, and any
/// handles substituted by the host before calling the adapter.
#[derive(Debug, Clone)]
pub struct HostRenderResult {
    pub plan: Plan,
    pub scope: InstanceScope,
    pub instance: Instance,
    pub secrets: SecretLedger,
}

/// Adapter host holding built-in first-party adapters and locally trusted manifests pinned by
/// SHA-256 hash. Synced repository `adapters/` copies are never trusted automatically.
#[derive(Debug, Clone)]
pub struct AdapterHost {
    user_home: PathBuf,
    /// Locally registered (built-in override or third-party) trusted declarative adapters.
    trusted: BTreeMap<String, DeclarativeAdapter>,
    probes: Probes,
}

impl AdapterHost {
    /// Create a host with only the compiled-in first-party manifests enabled.
    pub fn new(user_home: impl Into<PathBuf>) -> Self {
        Self {
            user_home: user_home.into(),
            trusted: BTreeMap::new(),
            probes: Probes::default(),
        }
    }

    /// The same host inside one operation, which asks every agent for its version only once.
    pub fn with_probes(mut self, probes: Probes) -> Self {
        self.probes = probes;
        self
    }

    /// Whether the version of `instance` is missing only because its agent did not answer in
    /// this operation. That says nothing about the version: what is planned for such an
    /// instance waits, and nothing about it is recorded.
    pub fn silent(&self, instance: &Instance) -> bool {
        instance.version.is_none() && self.probes.silent(&instance.agent)
    }

    /// The same, but the answer is still to come.
    pub fn asking(&self, instance: &Instance) -> bool {
        instance.version.is_none() && self.probes.asking().contains(&instance.agent)
    }

    /// Whether nothing of `agent` itself is on this machine: no program where Continuo looks for
    /// programs, and no package of an installation below HOME. Not known for an agent nobody
    /// knows the program of. Something that is there but may not be run, does not answer or
    /// says no version is still there.
    pub fn not_here(&self, agent: &str) -> bool {
        version_probe::installs(agent)
            .is_some_and(|_| self.program(agent) == Some(Program::Missing) && !self.packaged(agent))
    }

    /// The program of `agent`; `None` when nobody knows what it is called.
    pub fn program(&self, agent: &str) -> Option<Program> {
        let (name, _) = version_probe::installs(agent)?;
        Some(self.probes.programs(&self.user_home).find(name))
    }

    /// Whether an installation below HOME keeps the package of `agent`.
    pub fn packaged(&self, agent: &str) -> bool {
        let packages = version_probe::installs(agent).map_or(&[][..], |(_, packages)| packages);
        let none = |package: &&str| match self.user_home.join(package).symlink_metadata() {
            Ok(_) => false,
            Err(e) => absent(&e),
        };
        !packages.iter().all(none)
    }

    /// Files and directories that show, below a configuration directory of `agent`, that it has
    /// run there. They are never read.
    pub fn traces(&self, agent: &str) -> &'static [&'static str] {
        version_probe::traces(agent)
    }

    pub fn user_home(&self) -> &PathBuf {
        &self.user_home
    }

    /// Register a locally-confirmed manifest after verifying its SHA-256 digest matches
    /// `expected_pin` (`"sha256:<64-hex>"` as recorded in `local.toml`'s `[trusted_adapters]`).
    /// Never accepts an unpinned or hash-mismatched manifest.
    pub fn register_trusted(&mut self, manifest_text: &str, expected_pin: &str) -> Result<String> {
        let expected_hex = expected_pin.strip_prefix("sha256:").ok_or_else(|| {
            Code::Blocked.err("trusted adapter pin must be formatted as `sha256:<hex>`")
        })?;
        let actual_hex = sha256_hex(manifest_text.as_bytes());
        if actual_hex != expected_hex {
            return Err(Code::Blocked.err(
                "adapter manifest hash does not match the locally trusted pin; re-confirm to use",
            ));
        }
        let adapter = manifest::load(manifest_text)?.with_user_home(self.user_home.clone());
        let id = adapter.info().id.clone();
        self.trusted.insert(id.clone(), adapter);
        Ok(id)
    }

    /// Register an in-memory manifest directly (convenience for first-party tests / custom
    /// registries where trust has already been established).
    pub fn register_verified(&mut self, manifest_text: &str) -> Result<String> {
        let pin = format!("sha256:{}", sha256_hex(manifest_text.as_bytes()));
        self.register_trusted(manifest_text, &pin)
    }

    /// Resolve an adapter by agent ID: locally trusted overrides first, then compiled-in
    /// first-party manifests, otherwise `AdapterStatus::Missing`.
    pub fn resolve(&self, agent: &str) -> AdapterStatus {
        if let Some(adapter) = self.trusted.get(agent) {
            return AdapterStatus::Available(adapter.clone());
        }
        if let Some(text) = first_party::manifest(agent) {
            match manifest::load(text) {
                Ok(adapter) => {
                    return AdapterStatus::Available(
                        adapter.with_user_home(self.user_home.clone()),
                    );
                }
                Err(e) => {
                    return AdapterStatus::Missing {
                        agent: agent.to_string(),
                        reason: format!("built-in manifest failed validation: {}", e.message),
                    };
                }
            }
        }
        AdapterStatus::Missing {
            agent: agent.to_string(),
            reason: format!("no trusted adapter plugin installed for `{agent}`"),
        }
    }

    /// Validate `targets.x.<agent>` against the trusted manifest for `agent`.
    /// Missing plugin → `Code::Blocked`.
    pub fn validate_target_extension(
        &self,
        agent: &str,
        raw: &Map<String, Value>,
    ) -> Result<Map<String, Value>> {
        match self.resolve(agent) {
            AdapterStatus::Available(adapter) => adapter.validate_target_extension(raw),
            AdapterStatus::Missing { reason, .. } => Err(Code::Blocked.err(reason)),
        }
    }

    /// Validate `mcp.x.<agent>` against the trusted manifest for `agent`.
    /// Missing plugin → `Code::Blocked`.
    pub fn validate_mcp_extension(
        &self,
        agent: &str,
        raw: &Map<String, Value>,
    ) -> Result<Map<String, Value>> {
        match self.resolve(agent) {
            AdapterStatus::Available(adapter) => adapter.validate_mcp_extension(raw),
            AdapterStatus::Missing { reason, .. } => Err(Code::Blocked.err(reason)),
        }
    }

    /// Complete pure detection with device-local version evidence. All the profiles
    /// share one installation, so probe only once per scan.
    pub fn detect(
        &self,
        adapter: &dyn Adapter,
        env: &HostEnv,
        view: &HostView,
        guard: &PathGuard,
    ) -> Result<Vec<Instance>> {
        let mut found = adapter.detect(env, view)?;
        if found.is_empty() {
            return Ok(found);
        }
        let id = &adapter.info().id;
        let version = match self.probes.ask(id, guard) {
            None => None,
            Some(Answer::Version(version)) => Some(Some(version)),
            Some(Answer::Unknown | Answer::Silent(_)) => Some(None),
        };
        for instance in &mut found {
            if let Some(version) = &version {
                instance.version.clone_from(version);
                *instance = self.prepare_instance(instance);
            }
            if let AdapterStatus::Available(adapter) = self.resolve(id) {
                self.share(&adapter, instance, guard)?;
            }
        }
        Ok(found)
    }

    /// Prepare an instance according to plugin availability and version support: missing plugin
    /// or unknown/unsupported version forces `read_only = true`.
    pub fn prepare_instance(&self, instance: &Instance) -> Instance {
        let mut prepared = instance.clone();
        match self.resolve(&instance.agent) {
            AdapterStatus::Available(adapter) => {
                if adapter.is_version_read_only(instance.version.as_deref()) {
                    prepared.read_only = true;
                }
            }
            AdapterStatus::Missing { .. } => {
                prepared.read_only = true;
            }
        }
        prepared
    }

    /// Files that would make the agent ignore the instruction file Continuo writes
    /// (`instructions.shadowed_by`, e.g. a non-empty Codex `AGENTS.override.md`). Only paths
    /// that exist and are non-empty are returned; the service pauses such a target.
    pub fn shadowed(&self, instance: &Instance) -> Result<Vec<PathBuf>> {
        let AdapterStatus::Available(adapter) = self.resolve(&instance.agent) else {
            return Ok(Vec::new());
        };
        Ok(adapter
            .shadowing_files(instance)?
            .into_iter()
            .filter(|p| {
                std::fs::symlink_metadata(p)
                    .map(|m| !m.is_file() || m.len() > 0)
                    .unwrap_or(false)
            })
            .collect())
    }

    /// D1 layout expansion calls this before install modes become mandatory on
    /// ResolvedTarget and ResolvedSkill. None means no explicit layout choice.
    pub fn skill_install(
        &self,
        instance: &Instance,
        requested: Option<SkillInstall>,
    ) -> Result<SkillInstall> {
        match self.resolve(&instance.agent) {
            AdapterStatus::Available(adapter) => {
                adapter.skill_install(instance.version.as_deref(), requested)
            }
            AdapterStatus::Missing { reason, .. } => Err(Code::Blocked.err(reason)),
        }
    }

    /// Compute the effective `InstanceScope` for `instance` (empty write scope when plugin is
    /// missing or version is unknown/unsupported).
    pub fn scope(&self, instance: &Instance) -> Result<InstanceScope> {
        let prepared = self.prepare_instance(instance);
        match self.resolve(&prepared.agent) {
            AdapterStatus::Available(adapter) => adapter.scope(&prepared),
            AdapterStatus::Missing { .. } => Ok(InstanceScope::default()),
        }
    }

    /// Open a host-filtered `HostView` on disk for `instance`'s read scope and field rules.
    #[cfg(unix)]
    pub fn open_read_view(&self, instance: &Instance) -> Result<HostView> {
        let scope = self.scope(instance)?;
        HostView::open(&scope.read, &scope.fields)
    }

    /// Run `adapter.import` through a host-filtered `HostView`, attaching stripped unportable
    /// field names and asserting that no captured raw secret leaked into the resulting
    /// `ImportSet`.
    pub fn import(&self, instance: &Instance, view: &HostView) -> Result<HostImportResult> {
        let adapter = match self.resolve(&instance.agent) {
            AdapterStatus::Available(a) => a,
            AdapterStatus::Missing { reason, .. } => return Err(Code::Blocked.err(reason)),
        };
        let prepared = self.prepare_instance(instance);
        let mut import_set = adapter.import(&prepared, view)?;
        let mut ledger = view.ledger();
        let stripped = view.stripped_keys();

        // Attach host-stripped non-portable keys onto matching ImportItems.
        for item in &mut import_set.items {
            if let Some(by_ptr) = stripped.get(&item.source.path) {
                if let Some(locator) = &item.source.locator {
                    if let Some(keys) = by_ptr.get(locator) {
                        for k in keys {
                            if !item.untranslatable.contains(k) {
                                item.untranslatable.push(k.clone());
                            }
                        }
                    }
                }
            }
        }

        for item in &mut import_set.items {
            crate::v2::secrets::sealed::unquoted(&mut item.effects);
        }

        // Defense-in-depth: guarantee no captured secret value leaked into the ImportSet.
        if view.batch_intake() {
            use crate::v2::contract::ImportContent;
            import_set.items.retain(|item| {
                let owner = match &item.content {
                    ImportContent::Note { markdown } => ledger.note_overlap(markdown.as_bytes()),
                    _ => None,
                };
                if owner.is_none()
                    && !item.untranslatable.iter().any(|k| ledger.leaked_text(k.as_bytes()).is_some())
                    && !matches!(&item.content, ImportContent::Mcp { fields } if ledger.in_values(fields)) {
                    return true;
                }
                let owner = owner.and_then(|r| r.pointer.split('/').nth(2)).map(str::to_owned);
                ledger.withhold(item.kind, &item.id, item.source.clone(), owner);
                false
            });
        } else {
            let encoded = serde_json::to_vec(&import_set).map_err(|_| {
                Code::Internal.err("failed to serialize import result for screening")
            })?;
            if ledger.leaks_into(&encoded) {
                return Err(Code::Blocked
                    .err("要收进来的内容里有受保护的值，没法确定它在哪里。请先移除重复的明文或跳过这个来源。"));
            }
        }

        Ok(HostImportResult {
            import: import_set,
            secrets: ledger,
        })
    }

    /// Filter fields and substitute raw secret values with handles on a `ResolvedTarget` BEFORE
    /// passing it to `adapter.render`.
    pub fn sanitize_target(
        &self,
        adapter: &DeclarativeAdapter,
        target: &ResolvedTarget,
    ) -> Result<(ResolvedTarget, SecretLedger)> {
        let mut sanitized = target.clone();
        // 1. Validate & normalize `targets.x.<agent>` against manifest schema.
        sanitized.extension = adapter.validate_target_extension(&target.extension)?;

        // 2. Plaintext notes must never carry raw credentials.
        for note in &sanitized.always {
            if redact::suspect(note.body.as_bytes()).is_some() {
                return Err(Code::Blocked.err(
                    "a resident note looks like it contains a raw credential; refused before rendering",
                ));
            }
        }
        for od in &sanitized.on_demand {
            if redact::suspect(od.body.as_bytes()).is_some()
                || redact::suspect(od.when.as_bytes()).is_some()
            {
                return Err(Code::Blocked.err(
                    "an on-demand note looks like it contains a raw credential; refused before rendering",
                ));
            }
        }

        // 3. Filter MCP fields by manifest schema and replace any raw secrets with handles.
        let allowed_x: BTreeSet<String> = adapter
            .mcp_extension_schema()
            .field_names()
            .into_iter()
            .collect();
        let mut ledger = SecretLedger::new();
        let mut clean_mcp: Vec<ResolvedMcp> = Vec::with_capacity(sanitized.mcp.len());
        for mcp in &sanitized.mcp {
            let fields =
                filter::sanitize_mcp_fields(&mcp.id, &mcp.fields, &allowed_x, &mut ledger)?;
            clean_mcp.push(ResolvedMcp {
                fields,
                ..mcp.clone()
            });
        }
        sanitized.mcp = clean_mcp;

        // Defense-in-depth: verify no captured raw secret survives in the sanitized target.
        let encoded = serde_json::to_vec(&sanitized)
            .map_err(|_| Code::Internal.err("failed to serialize sanitized target"))?;
        if ledger.leaks_into(&encoded) || redact::suspect(&encoded).is_some() {
            return Err(Code::Blocked
                .err("target still matches a credential rule after host sanitization; refused"));
        }

        Ok((sanitized, ledger))
    }

    /// Run `adapter.render` safely through the host:
    /// - Missing plugin → blocked read-only `Plan` with `EffectKind::Unknown` (zero writes)
    /// - Unknown/unsupported version → read-only instance, empty write scope, blocked `Plan`
    /// - Filters fields and replaces secrets with handles BEFORE calling `adapter.render`
    /// - Checks every returned `PlanOp` falls inside `scope.write` (when not blocked)
    /// - Verifies no raw secret leaked into the returned `Plan`.
    pub fn render(&self, instance: &Instance, target: &ResolvedTarget) -> Result<HostRenderResult> {
        let prepared = self.prepare_instance(instance);
        let adapter = match self.resolve(&target.agent) {
            AdapterStatus::Available(a) => a,
            AdapterStatus::Missing { reason, .. } => {
                let mut effects = Effects::none();
                effects.push(EffectKind::Unknown, None, reason.clone());
                return Ok(HostRenderResult {
                    plan: Plan {
                        target: target.id.clone(),
                        agent: target.agent.clone(),
                        ops: Vec::new(),
                        effects,
                        degradations: vec![Degradation {
                            item: target.id.clone(),
                            support: Support::Blocked,
                            reason,
                        }],
                        budget: Default::default(),
                        manual_steps: Vec::new(),
                    },
                    scope: InstanceScope::default(),
                    instance: prepared,
                    secrets: SecretLedger::new(),
                });
            }
        };

        let (sanitized, ledger) = self.sanitize_target(&adapter, target)?;
        let scope = adapter.scope(&prepared)?;
        let plan = adapter.render(&prepared, &sanitized)?;

        if !plan.blocked() {
            for op in &plan.ops {
                if !view::allowed(&scope.write, op.op.path()) {
                    return Err(Code::OutOfScope
                        .err("adapter produced an operation outside its declared write scope"));
                }
            }
        }

        let encoded = serde_json::to_vec(&plan)
            .map_err(|_| Code::Internal.err("failed to serialize rendered plan"))?;
        if ledger.leaks_into(&encoded) {
            return Err(
                Code::Blocked.err("host safety check caught a secret value in rendered plan")
            );
        }

        Ok(HostRenderResult {
            plan,
            scope,
            instance: prepared,
            secrets: ledger,
        })
    }
}

#[cfg(all(test, unix))]
mod tests;
